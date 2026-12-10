//! Nonblocking submissions and poll-driven scheduling. The caller supplies monotonic
//! milliseconds; the existing supervisor does all child-process work off thread.

use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    Failure, Manifest, StartError, Status, Supervisor,
    discovery::ContentHash,
    state::{Entry, Invalid, SavedStatus, Snapshot},
};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_jobs: usize,
    pub max_attempts: u32,
    pub initial_backoff_ms: u64,
    pub max_backoff_ms: u64,
    /// Total child starts allowed in a batch. Per-child runtime is bounded by the supervisor.
    pub batch_attempt_budget: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum QueueStatus {
    Waiting { attempts: u32, ready_at: u64 },
    Running { attempts: u32 },
    Succeeded(Arc<Manifest>),
    Quarantined { attempts: u32, reason: Failure },
    Cancelled,
    Changed,
    StartFailed(StartError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submit {
    Accepted,
    AlreadyKnown,
    Quarantined,
    Busy,
    Full,
    InvalidPath,
}

#[derive(Debug, Clone)]
struct Job {
    hash: ContentHash,
    status: QueueStatus,
}

#[derive(Debug)]
pub struct ScanQueue {
    supervisor: Supervisor,
    limits: Limits,
    inspection: crate::discovery::Limits,
    jobs: BTreeMap<PathBuf, Job>,
    waiting: VecDeque<PathBuf>,
    running: Option<PathBuf>,
    starts: u32,
    charge_running: bool,
    now: u64,
}

impl ScanQueue {
    pub fn new(supervisor: Supervisor, limits: Limits) -> Self {
        Self {
            supervisor,
            limits,
            inspection: crate::discovery::Limits::default(),
            jobs: BTreeMap::new(),
            waiting: VecDeque::new(),
            running: None,
            starts: 0,
            charge_running: false,
            now: 0,
        }
    }

    /// O(1). Set the limits shared with the caller's discovery pass.
    pub fn with_inspection_limits(mut self, limits: crate::discovery::Limits) -> Self {
        self.inspection = limits;
        self
    }

    /// O(log jobs) and memory-only. A different hash discards the old attempt state.
    pub fn submit(&mut self, path: PathBuf, hash: ContentHash) -> Submit {
        if !crate::valid_path(&path) {
            return Submit::InvalidPath;
        }
        if self.running.as_ref() == Some(&path) {
            return Submit::Busy;
        }
        if let Some(job) = self.jobs.get(&path) {
            if job.hash == hash && !matches!(job.status, QueueStatus::Changed) {
                return if matches!(job.status, QueueStatus::Quarantined { .. }) {
                    Submit::Quarantined
                } else {
                    Submit::AlreadyKnown
                };
            }
        } else if self.jobs.len() >= self.limits.max_jobs {
            return Submit::Full;
        }
        let replace_waiting = self
            .jobs
            .get(&path)
            .is_some_and(|job| matches!(job.status, QueueStatus::Waiting { .. }));
        self.jobs.insert(
            path.clone(),
            Job {
                hash,
                status: QueueStatus::Waiting {
                    attempts: 0,
                    ready_at: self.now,
                },
            },
        );
        if !replace_waiting {
            self.waiting.push_back(path);
        }
        Submit::Accepted
    }

    /// O(log jobs). No child I/O on the caller.
    pub fn status(&self, path: &Path) -> Option<&QueueStatus> {
        self.jobs.get(path).map(|job| &job.status)
    }

    /// O(log jobs). Most recent actual scan completion. Restored cached entries have no live report.
    pub fn scan_result(&self, path: &Path) -> Option<crate::Completion> {
        self.supervisor.result(path)
    }

    /// O(path length). Current child identity for an active job.
    pub fn child_pid(&self, path: &Path) -> Option<u32> {
        self.supervisor.child_pid(path)
    }

    pub fn budget_exhausted(&self) -> bool {
        self.starts
            .saturating_add(u32::from(self.running_launched()))
            >= self.limits.batch_attempt_budget
    }

    fn running_launched(&self) -> bool {
        self.charge_running
            && self
                .running
                .as_ref()
                .is_some_and(|path| self.supervisor.launched(path))
    }

    /// Renew a spent budget once the last child has been reaped.
    pub fn begin_batch_if_exhausted(&mut self) -> bool {
        if self.running.is_some() || !self.budget_exhausted() {
            return false;
        }
        self.begin_batch();
        true
    }

    /// Reset only the batch budget. Quarantine and ready times are retained.
    pub fn begin_batch(&mut self) {
        self.charge_running &= !self.running_launched();
        self.starts = 0;
    }

    /// O(waiting jobs × log jobs). Harvest one result and dispatch at most one start.
    pub fn poll(&mut self, now_ms: u64) {
        self.now = self.now.max(now_ms);
        if let Some(path) = self.running.as_ref() {
            if !matches!(
                self.supervisor.status(path),
                Some(Status::Running | Status::Cancelling) | None
            ) {
                self.starts += u32::from(self.running_launched());
                let path = self.running.take().unwrap();
                self.complete(path);
            } else {
                return;
            }
        }
        if self.budget_exhausted() || self.limits.max_attempts == 0 {
            return;
        }
        for _ in 0..self.waiting.len() {
            let path = self.waiting.pop_front().expect("bounded iteration");
            let job = self.jobs.get_mut(&path).expect("queued job");
            let QueueStatus::Waiting { attempts, ready_at } = job.status else {
                unreachable!("queued status");
            };
            if ready_at > self.now {
                self.waiting.push_back(path);
                continue;
            }
            match self
                .supervisor
                .retry_verified_with_limits(&path, job.hash, self.inspection)
            {
                Ok(()) => {
                    job.status = QueueStatus::Running {
                        attempts: attempts + 1,
                    };
                    self.running = Some(path);
                    self.charge_running = true;
                }
                Err(error) => job.status = QueueStatus::StartFailed(error),
            }
            break;
        }
    }

    /// Snapshot persisted job state in O(jobs + manifest bytes). Store remaining
    /// delay so a different process can restore against its own monotonic clock.
    pub fn snapshot(&self) -> Snapshot {
        let mut entries = Vec::new();
        let mut finished_running = None;
        if let Some(path) = &self.running {
            let job = &self.jobs[path];
            let QueueStatus::Running { attempts } = job.status else {
                unreachable!()
            };
            match self.supervisor.status(path) {
                Some(Status::Running | Status::Cancelling) | None => {
                    if let Some(entry) = self.saved(path, job, &job.status) {
                        entries.push(entry);
                    }
                }
                Some(status) => {
                    finished_running = self.saved(path, job, &self.settle(attempts, status))
                }
            }
        }
        entries.extend(self.waiting.iter().filter_map(|path| {
            let job = &self.jobs[path];
            self.saved(path, job, &job.status)
        }));
        entries.extend(finished_running);
        entries.extend(
            self.jobs
                .iter()
                .filter(|(path, job)| {
                    !matches!(
                        job.status,
                        QueueStatus::Waiting { .. } | QueueStatus::Running { .. }
                    ) && self.running.as_ref() != Some(*path)
                })
                .filter_map(|(path, job)| self.saved(path, job, &job.status)),
        );
        Snapshot { entries }
    }

    fn saved(&self, path: &Path, job: &Job, status: &QueueStatus) -> Option<Entry> {
        let state = match status {
            QueueStatus::Waiting { attempts, ready_at } => SavedStatus::Waiting {
                attempts: *attempts,
                remaining_ms: ready_at.saturating_sub(self.now),
            },
            QueueStatus::Running { attempts } => SavedStatus::Waiting {
                attempts: *attempts,
                remaining_ms: 0,
            },
            QueueStatus::Succeeded(manifest) => SavedStatus::KnownGood((**manifest).clone()),
            QueueStatus::Quarantined { attempts, reason } => SavedStatus::Quarantined {
                attempts: *attempts,
                reason: reason.clone(),
            },
            QueueStatus::Cancelled | QueueStatus::Changed | QueueStatus::StartFailed(_) => {
                return None;
            }
        };
        Some(Entry {
            path: path.into(),
            hash: job.hash,
            state,
        })
    }

    /// O((discovered paths + jobs) log paths). Drop missing non-running jobs.
    pub fn reconcile(&mut self, candidates: &[crate::discovery::Candidate]) {
        let paths: std::collections::BTreeSet<_> =
            candidates.iter().map(|candidate| &candidate.path).collect();
        self.jobs.retain(|path, _| {
            let keep = self.running.as_ref() == Some(path) || paths.contains(path);
            if !keep {
                self.supervisor.forget(path);
            }
            keep
        });
        self.waiting.retain(|path| self.jobs.contains_key(path));
    }

    /// Restore an empty queue in O(jobs log jobs + manifest bytes).
    pub fn restore(&mut self, snapshot: Snapshot, now_ms: u64) -> Result<(), Invalid> {
        if !self.jobs.is_empty() || snapshot.entries.len() > self.limits.max_jobs {
            return Err(Invalid::InvalidEntry);
        }
        snapshot.validate()?;
        self.now = now_ms;
        for Entry { path, hash, state } in snapshot.entries {
            let status = match state {
                SavedStatus::Waiting {
                    attempts,
                    remaining_ms,
                } if attempts < self.limits.max_attempts => {
                    self.waiting.push_back(path.clone());
                    QueueStatus::Waiting {
                        attempts,
                        ready_at: now_ms.saturating_add(remaining_ms),
                    }
                }
                SavedStatus::Waiting { attempts, .. } => QueueStatus::Quarantined {
                    attempts,
                    reason: Failure::ProcessIo(std::io::ErrorKind::Interrupted),
                },
                SavedStatus::KnownGood(manifest) => QueueStatus::Succeeded(Arc::new(manifest)),
                SavedStatus::Quarantined { attempts, reason } => {
                    QueueStatus::Quarantined { attempts, reason }
                }
            };
            self.jobs.insert(path, Job { hash, status });
        }
        Ok(())
    }

    fn complete(&mut self, path: PathBuf) {
        let QueueStatus::Running { attempts } = self.jobs[&path].status else {
            unreachable!()
        };
        let status = self.settle(attempts, self.supervisor.status(&path).expect("known scan"));
        if matches!(status, QueueStatus::Waiting { .. }) {
            self.waiting.push_back(path.clone());
        }
        self.jobs.get_mut(&path).unwrap().status = status;
    }

    fn settle(&self, attempts: u32, status: Status) -> QueueStatus {
        match status {
            Status::Succeeded(manifest) => QueueStatus::Succeeded(manifest),
            Status::Cancelled => QueueStatus::Cancelled,
            Status::Changed => QueueStatus::Changed,
            Status::PreparationFailed(failure) => {
                QueueStatus::StartFailed(StartError::Stage(failure))
            }
            Status::LaunchFailed { errno } => QueueStatus::StartFailed(StartError::Exec { errno }),
            Status::Quarantined(reason) => {
                if attempts < self.limits.max_attempts
                    && matches!(reason, Failure::Crash { .. } | Failure::Timeout)
                {
                    let wait = self
                        .limits
                        .initial_backoff_ms
                        .saturating_mul(1_u64.checked_shl(attempts - 1).unwrap_or(u64::MAX))
                        .min(self.limits.max_backoff_ms);
                    QueueStatus::Waiting {
                        attempts,
                        ready_at: self.now.saturating_add(wait),
                    }
                } else {
                    QueueStatus::Quarantined { attempts, reason }
                }
            }
            Status::Running | Status::Cancelling => unreachable!("completed scan"),
        }
    }
}

#[cfg(test)]
mod batch_tests {
    use super::*;

    #[test]
    fn waiting_scan_enters_a_fresh_budget_after_exhaustion() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("queued.clap");
        std::fs::write(&path, b"fixture").unwrap();
        let worker = Supervisor::new(std::env::current_exe().unwrap(), Default::default()).unwrap();
        let mut queue = ScanQueue::new(
            worker,
            Limits {
                max_jobs: 2,
                max_attempts: 1,
                initial_backoff_ms: 1,
                max_backoff_ms: 1,
                batch_attempt_budget: 1,
            },
        );
        // Seed the completed first start without depending on a kernel
        // that supports the scanner's nested namespace sandbox in CI.
        queue.starts = 1;
        assert_eq!(queue.submit(path.clone(), [3; 32]), Submit::Accepted);
        queue.poll(0);
        assert!(matches!(
            queue.status(&path),
            Some(QueueStatus::Waiting { attempts: 0, .. })
        ));
        assert!(queue.begin_batch_if_exhausted());
        queue.poll(1);
        assert!(matches!(
            queue.status(&path),
            Some(QueueStatus::Running { attempts: 1 })
        ));
        assert!(!queue.begin_batch_if_exhausted());
    }
}
