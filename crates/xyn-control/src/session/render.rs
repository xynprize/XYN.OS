use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering::AcqRel, Ordering::Acquire},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use serde_json::{Value, json};
use xyn_protocol::{Error, ErrorCode, EventKind, RenderRequest};

use super::{EngineControl, MAX_ERROR_MESSAGE_BYTES, Session, error};
use crate::{
    project::{Project, render::file_plan},
    storage::{RootedProjectStore, validate_path},
};

const PREPARING: u8 = 0;
const RENDERING: u8 = 1;
const PUBLISHING: u8 = 2;
const COMMITTED: u8 = 3;
const CANCELLED: u8 = 4;
const MAX_STEMS: usize = 16;
const MAX_OUTPUT_FRAMES: usize = 96_000 * 60 * 20;

#[derive(Debug, Default)]
pub(super) struct RenderJobs {
    serial: u64,
    active: Option<Job>,
}

#[derive(Debug)]
struct Job {
    id: u64,
    revision: u64,
    path: String,
    state: Arc<AtomicU8>,
    reported: u8,
    handle: JoinHandle<Result<(), Error>>,
}

impl Drop for RenderJobs {
    fn drop(&mut self) {
        if let Some(job) = self.active.take() {
            job.cancel();
            let _ = job.handle.join();
        }
    }
}

impl Job {
    fn cancel(&self) -> bool {
        self.state
            .try_update(AcqRel, Acquire, |state| {
                (state < COMMITTED).then_some(CANCELLED)
            })
            .is_ok()
            || self.state.load(Acquire) == CANCELLED
    }

    fn payload(&self, phase: &str) -> Value {
        json!({"jobId":self.id,"snapshotRevision":self.revision,"path":self.path,"phase":phase})
    }
}

impl<E: EngineControl> Session<E> {
    /// O(snapshot bytes). All plan preparation, file I/O and rendering run
    /// in the worker, using a snapshot taken at the accepted revision.
    pub(super) fn start_render(
        &mut self,
        request: &RenderRequest,
        stems: bool,
    ) -> Result<Value, Error> {
        self.poll_render();
        if self.render_jobs.active.is_some() {
            return Err(error(
                ErrorCode::Busy,
                "one offline render is already running",
            ));
        }
        validate_path(&request.path).map_err(render_io)?;
        if request.path.ends_with(".xyn") {
            return Err(error(
                ErrorCode::InvalidArgument,
                "render output cannot be a project bundle",
            ));
        }
        let mut ids = request.track_ids.clone();
        ids.sort_unstable();
        if stems == ids.is_empty()
            || ids.len() > MAX_STEMS
            || ids.windows(2).any(|pair| pair[0] == pair[1])
        {
            return Err(error(
                ErrorCode::InvalidArgument,
                "render.stems needs 1–16 unique trackIds and render.export takes none",
            ));
        }
        let store = self
            .store
            .as_ref()
            .ok_or_else(|| error(ErrorCode::Unsupported, "project storage is not configured"))?
            .render_store()
            .map_err(render_io)?;
        let id = self
            .render_jobs
            .serial
            .checked_add(1)
            .ok_or_else(|| error(ErrorCode::ResourceLimit, "render job IDs exhausted"))?;
        let state = Arc::new(AtomicU8::new(PREPARING));
        let worker_state = state.clone();
        let snapshot = self.project.clone();
        let options = request.clone();
        let bundle = self.bundle_origin.clone();
        let program = renderer_program();
        let handle = thread::Builder::new()
            .name("xyn-offline-render".into())
            .spawn(move || {
                run_worker(
                    &snapshot,
                    bundle.as_deref(),
                    &options,
                    store,
                    &worker_state,
                    program,
                )
            })
            .map_err(render_io)?;
        let job = Job {
            id,
            revision: self.revision,
            path: request.path.clone(),
            state,
            reported: PREPARING,
            handle,
        };
        let payload = job.payload("preparing");
        self.render_jobs.serial = id;
        self.render_jobs.active = Some(job);
        self.events
            .publish(self.revision, EventKind::Render, payload.clone(), None);
        Ok(payload)
    }

    pub(super) fn cancel_render(&mut self, id: u64) -> Result<Value, Error> {
        self.poll_render();
        let job = self
            .render_jobs
            .active
            .as_ref()
            .filter(|job| job.id == id)
            .ok_or_else(|| error(ErrorCode::NotFound, "active render job not found"))?;
        if job.cancel() {
            Ok(job.payload("cancelling"))
        } else {
            Err(error(
                ErrorCode::Busy,
                "render publication has already started",
            ))
        }
    }

    /// O(subscribers) when a phase changes. A finished thread is reaped
    /// without waiting for a running worker.
    pub fn poll_render(&mut self) {
        let Some(job) = self.render_jobs.active.as_mut() else {
            return;
        };
        let state = job.state.load(Acquire);
        if state != job.reported && matches!(state, RENDERING | PUBLISHING | COMMITTED) {
            job.reported = state;
            let phase = if state == RENDERING {
                "rendering"
            } else {
                "publishing"
            };
            let payload = job.payload(phase);
            self.events
                .publish(self.revision, EventKind::Render, payload, None);
        }
        if !job.handle.is_finished() {
            return;
        }
        let job = self.render_jobs.active.take().expect("finished active job");
        let mut payload = job.payload("completed");
        let joined = job.handle.join();
        if state == CANCELLED {
            payload["phase"] = json!("cancelled");
        } else {
            let result =
                joined.unwrap_or_else(|_| Err(error(ErrorCode::IoError, "render worker panicked")));
            if let Err(mut err) = result {
                err.message
                    .truncate(err.message.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES));
                payload["phase"] = json!("failed");
                payload["error"] = json!(err);
            }
        }
        self.events
            .publish(self.revision, EventKind::Render, payload, None);
    }
}

fn renderer_program() -> OsString {
    std::env::var_os("XYN_RENDER_BIN")
        .filter(|program| Path::new(program).is_absolute())
        .unwrap_or_else(|| "xyn-render".into())
}

fn render_io(err: io::Error) -> Error {
    let code = match err.kind() {
        io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
        io::ErrorKind::Unsupported => ErrorCode::Unsupported,
        io::ErrorKind::NotFound => ErrorCode::NotFound,
        io::ErrorKind::FileTooLarge => ErrorCode::ResourceLimit,
        _ => ErrorCode::IoError,
    };
    error(code, err.to_string())
}

fn check_cancel(state: &AtomicU8) -> io::Result<()> {
    if state.load(Acquire) == CANCELLED {
        Err(io::Error::other("render cancelled"))
    } else {
        Ok(())
    }
}

fn transition(state: &AtomicU8, from: u8, to: u8) -> io::Result<()> {
    state
        .compare_exchange(from, to, AcqRel, Acquire)
        .map(|_| ())
        .map_err(|_| io::Error::other("render cancelled"))
}

/// O(plan complexity + encoded input bytes + renderer work + output bytes).
/// Audio and temporary files remain private until the final publish boundary.
fn run_worker(
    project: &Project,
    bundle: Option<&str>,
    request: &RenderRequest,
    store: RootedProjectStore,
    state: &AtomicU8,
    program: OsString,
) -> Result<(), Error> {
    let plan = file_plan(project, request, bundle)?;
    let mut frames = plan
        .range
        .as_ref()
        .map_or(plan.frames, std::ops::Range::len);
    if request.tail_until_silent {
        frames += plan.rate as usize * 10;
    }
    if frames.saturating_mul(request.track_ids.len() + 1) > MAX_OUTPUT_FRAMES {
        return Err(error(
            ErrorCode::ResourceLimit,
            "combined mix and stems exceed the output budget",
        ));
    }
    for id in &request.track_ids {
        let exists = plan.document["tracks"]
            .as_array()
            .expect("plan tracks")
            .iter()
            .any(|track| track["id"] == *id);
        if !exists {
            return Err(error(
                ErrorCode::NotFound,
                format!("stem track {id} does not exist"),
            ));
        }
    }
    let temp = store.render_scratch().map_err(render_io)?;
    store
        .stage_render_assets(&plan.assets, temp.path(), || check_cancel(state))
        .map_err(render_io)?;
    let plan_path = temp.path().join("plan.json");
    let mut file = File::create(&plan_path).map_err(render_io)?;
    serde_json::to_writer(&mut file, &plan.document)
        .map_err(|err| error(ErrorCode::IoError, err.to_string()))?;
    let output = temp.path().join("output");
    let target = if request.track_ids.is_empty() {
        fs::create_dir(&output).map_err(render_io)?;
        output.join("mix.wav")
    } else {
        output.clone()
    };
    let mut log = tempfile::tempfile_in(temp.path()).map_err(render_io)?;
    let mut command = Command::new(program);
    command
        .arg(plan_path)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log.try_clone().map_err(render_io)?);
    if let Some(range) = plan.range {
        command
            .arg("--range")
            .arg(format!("{}:{}", range.start, range.end));
    }
    if request.tail_until_silent {
        command.args(["--tail", "until-silent"]);
    }
    if request.allow_clip {
        command.arg("--allow-clip");
    }
    for id in &request.track_ids {
        command.arg("--stem").arg(id);
    }
    transition(state, PREPARING, RENDERING).map_err(render_io)?;
    let mut child = command.spawn().map_err(render_io)?;
    let exit = loop {
        match child.try_wait() {
            Ok(Some(exit)) => break exit,
            Ok(None) => {}
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(render_io(err));
            }
        }
        if check_cancel(state).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error(ErrorCode::IoError, "render cancelled"));
        }
        thread::sleep(Duration::from_millis(10));
    };
    if !exit.success() {
        io::Seek::rewind(&mut log).map_err(render_io)?;
        let mut message = Vec::new();
        log.take(MAX_ERROR_MESSAGE_BYTES as u64)
            .read_to_end(&mut message)
            .map_err(render_io)?;
        return Err(error(
            ErrorCode::LoadFailed,
            format!(
                "offline renderer: {}",
                String::from_utf8_lossy(&message).trim()
            ),
        ));
    }
    transition(state, RENDERING, PUBLISHING).map_err(render_io)?;
    store
        .publish_render(
            &request.path,
            &output,
            || check_cancel(state),
            || transition(state, PUBLISHING, COMMITTED),
        )
        .map_err(render_io)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_cancellation_and_publication_are_mutually_exclusive() {
        for phase in [PREPARING, RENDERING, PUBLISHING] {
            let job = Job {
                id: 1,
                revision: 0,
                path: "mix".into(),
                state: Arc::new(AtomicU8::new(phase)),
                reported: 0,
                handle: thread::spawn(|| Ok(())),
            };
            assert!(job.cancel());
            assert!(transition(&job.state, phase, COMMITTED).is_err());
            job.handle.join().unwrap().unwrap();
        }

        let store = tempfile::tempdir().unwrap();
        let root = RootedProjectStore::new(store.path()).unwrap();
        let staged = tempfile::tempdir().unwrap();
        fs::write(staged.path().join("mix.wav"), b"fixture").unwrap();
        let rejected = root.publish_render(
            "cancelled",
            staged.path(),
            || Ok(()),
            || Err(io::Error::other("cancelled")),
        );
        assert!(rejected.is_err());
        assert_eq!(fs::read_dir(store.path()).unwrap().count(), 0);
    }
}
