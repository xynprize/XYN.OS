//! Recall source authorization with an adapter-supplied monotonic clock.
//! The adapter maps Trace observations to stable IDs and classifications.

use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::{
    CaptureWorker, PushOutcome, SourceConfig,
    registry::{Capture, Consent, RegistryError, SourceKind, SourceRegistry},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SourceId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceClass {
    BrowserOutput,
    SystemOutput,
    Instrument,
    InterfaceInput,
    MidiPort,
    Microphone,
    Communication,
    Unknown,
}

impl SourceClass {
    fn sensitive(self) -> bool {
        matches!(self, Self::Microphone | Self::Communication | Self::Unknown)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Descriptor {
    pub id: SourceId,
    pub class: SourceClass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indicator {
    Off,
    Capturing,
    Paused,
    Cleared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditKind {
    Started,
    Paused,
    Resumed,
    Cleared,
    Grant { expires: Option<u64> },
    Revoked,
    PublicationWithdrawn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditEntry {
    pub source: SourceId,
    pub tick: u64,
    pub kind: AuditKind,
}

#[derive(Debug)]
struct Audit {
    limit: usize,
    entries: VecDeque<AuditEntry>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PolicyError {
    Missing,
    Duplicate,
    PermissionDenied(SourceId),
    InvalidExpiry,
    Capture(RegistryError),
}

#[derive(Debug)]
pub(crate) struct Authority {
    descriptor: Descriptor,
    deadline: AtomicU64,
    revocation: AtomicU64,
    callback_tick: AtomicU64,
    control_tick: AtomicU64,
    audit: Arc<Mutex<Audit>>,
    pub(crate) live_child: Mutex<Option<crate::live::LiveChild>>,
}

#[derive(Debug)]
pub(crate) struct Publication<'a> {
    authority: &'a Authority,
    deadline: u64,
    revocation: u64,
}

impl Publication<'_> {
    pub(crate) fn allowed(&self) -> bool {
        (self.deadline == u64::MAX || self.authority.now() < self.deadline)
            && self.authority.allowed()
            && self.authority.revocation.load(Ordering::Acquire) == self.revocation
    }

    pub(crate) fn withdraw(&self) {
        self.authority.record(AuditKind::PublicationWithdrawn);
    }
}

impl Authority {
    fn now(&self) -> u64 {
        self.callback_tick
            .load(Ordering::Acquire)
            .max(self.control_tick.load(Ordering::Acquire))
    }

    pub(crate) fn allowed(&self) -> bool {
        let deadline = self.deadline.load(Ordering::Acquire);
        deadline == u64::MAX || self.now() < deadline
    }

    pub(crate) fn publication(&self) -> Option<Publication<'_>> {
        let publication = Publication {
            authority: self,
            revocation: self.revocation.load(Ordering::Acquire),
            deadline: self.deadline.load(Ordering::Acquire),
        };
        publication.allowed().then_some(publication)
    }

    pub(crate) fn tick(&self, tick: u64) {
        self.control_tick.fetch_max(tick, Ordering::AcqRel);
    }

    fn record(&self, kind: AuditKind) {
        self.append(self.audit.lock().unwrap(), kind);
    }

    fn append(&self, mut audit: MutexGuard<'_, Audit>, kind: AuditKind) {
        if audit.limit == 0 {
            return;
        }
        if audit.entries.len() == audit.limit {
            audit.entries.pop_front();
        }
        audit.entries.push_back(AuditEntry {
            source: self.descriptor.id,
            tick: self.now(),
            kind,
        });
    }
}

/// Control-plane grant and revocation handle. It owns no capture data.
#[derive(Debug, Clone)]
pub struct GrantHandle(Arc<Authority>);

impl GrantHandle {
    /// O(1) audit work off the callback. Expiry is exclusive and uses adapter ticks.
    pub fn grant(&self, now: u64, expires: Option<u64>) -> Result<(), PolicyError> {
        let authority = &self.0;
        let guard = authority.audit.lock().unwrap();
        authority.tick(now);
        if expires.is_some_and(|end| end <= authority.now() || end == u64::MAX) {
            return Err(PolicyError::InvalidExpiry);
        }
        authority
            .deadline
            .store(expires.unwrap_or(u64::MAX), Ordering::Release);
        authority.append(guard, AuditKind::Grant { expires });
        Ok(())
    }

    /// O(1). The next callback observes the new deadline without locks or syscalls.
    pub fn revoke(&self, now: u64) {
        let authority = &self.0;
        let mut live = authority.live_child.lock().unwrap();
        if let Some(child) = live.as_mut() {
            child.stop();
        }
        authority.deadline.store(0, Ordering::Release);
        authority.revocation.fetch_add(1, Ordering::AcqRel);
        authority.tick(now);
        let guard = authority.audit.lock().unwrap();
        // A concurrent grant may have re-opened the gate before we took the audit lock.
        if authority.deadline.swap(0, Ordering::AcqRel) != 0 {
            authority.revocation.fetch_add(1, Ordering::AcqRel);
        }
        authority.append(guard, AuditKind::Revoked);
    }

    /// Advance the injected clock when callbacks are paused or absent.
    pub fn advance_clock(&self, tick: u64) {
        let mut live = self.0.live_child.lock().unwrap();
        self.0.tick(tick);
        if !self.0.allowed()
            && let Some(child) = live.as_mut()
        {
            child.stop();
        }
    }
}

#[derive(Debug)]
pub struct PolicyRegistry<const N: usize> {
    registry: SourceRegistry<N>,
    sources: BTreeMap<SourceId, (Arc<Authority>, bool)>,
    audit: Arc<Mutex<Audit>>,
}

impl<const N: usize> PolicyRegistry<N> {
    pub fn new(capacity: usize, audit_limit: usize) -> Self {
        Self {
            registry: SourceRegistry::new(capacity),
            sources: BTreeMap::new(),
            audit: Arc::new(Mutex::new(Audit {
                limit: audit_limit,
                entries: VecDeque::new(),
            })),
        }
    }

    /// O(log sources). Register metadata only, with capture off.
    pub fn register(
        &mut self,
        descriptor: Descriptor,
        config: SourceConfig,
    ) -> Result<GrantHandle, PolicyError> {
        if self.sources.contains_key(&descriptor.id) {
            return Err(PolicyError::Duplicate);
        }
        let kind = match descriptor.class {
            SourceClass::Microphone => SourceKind::Microphone,
            SourceClass::Communication => SourceKind::Call,
            SourceClass::Unknown => SourceKind::Unknown,
            _ => SourceKind::System,
        };
        self.registry
            .register(descriptor.id.0, kind, config)
            .map_err(PolicyError::Capture)?;
        let authority = Arc::new(Authority {
            descriptor,
            deadline: AtomicU64::new(if descriptor.class.sensitive() {
                0
            } else {
                u64::MAX
            }),
            revocation: AtomicU64::new(0),
            callback_tick: AtomicU64::new(0),
            control_tick: AtomicU64::new(0),
            audit: self.audit.clone(),
            live_child: Mutex::new(None),
        });
        self.sources
            .insert(descriptor.id, (authority.clone(), false));
        Ok(GrantHandle(authority))
    }

    /// Explicitly start an authorized source. O(log sources) plus capture allocation.
    pub fn start(&mut self, id: SourceId, tick: u64) -> Result<(), PolicyError> {
        let (auth, started) = self.sources.get_mut(&id).ok_or(PolicyError::Missing)?;
        auth.tick(tick);
        if !auth.allowed() {
            return Err(PolicyError::PermissionDenied(id));
        }
        if !*started {
            self.registry
                .enable(id.0, Consent::AllowSensitiveSource)
                .map_err(PolicyError::Capture)?;
            *started = true;
            auth.record(AuditKind::Started);
        }
        Ok(())
    }

    /// O(log sources). Endpoint access keeps policy enforcement in the capture path.
    pub fn session(&mut self, id: SourceId) -> Result<Session<'_, N>, PolicyError> {
        let (auth, _) = self.sources.get(&id).ok_or(PolicyError::Missing)?;
        let mut capture = self.registry.capture(id.0).map_err(PolicyError::Capture)?;
        capture.export.authority = Some(auth);
        Ok(Session {
            capture,
            authority: auth,
        })
    }

    /// O(selected sources × log sources + returned segments). Off-thread snapshot
    /// of authorized capture. Unknown source IDs and reversed viewports are errors.
    pub fn timeline(
        &self,
        selected: &[SourceId],
        viewport: Range<u64>,
    ) -> Result<crate::timeline::Timeline, crate::timeline::Error> {
        use crate::timeline::{self, Error};
        if viewport.start > viewport.end {
            return Err(Error::InvalidRange);
        }
        let mut views = BTreeMap::new();
        for id in selected {
            let (authority, _) = self.sources.get(id).ok_or(Error::UnknownSource)?;
            let (config, worker) = self
                .registry
                .observation(id.0)
                .ok_or(Error::UnknownSource)?;
            views.entry(*id).or_insert_with(|| {
                timeline::stream(
                    authority.descriptor,
                    config,
                    authority.allowed(),
                    worker,
                    viewport.clone(),
                )
            });
        }
        Ok(timeline::Timeline::new(viewport, views))
    }

    /// O(audit entries). Contains only source IDs, events and adapter ticks.
    pub fn audit(&self) -> Vec<AuditEntry> {
        self.audit.lock().unwrap().entries.iter().copied().collect()
    }
}

#[derive(Debug)]
pub struct Session<'a, const N: usize> {
    capture: Capture<'a, N>,
    pub(crate) authority: &'a Authority,
}

impl<const N: usize> Session<'_, N> {
    pub(crate) fn live_allowed(&self) -> bool {
        self.authority.descriptor.class != SourceClass::MidiPort
            && self.authority.allowed()
            && !self.capture.producer.disconnected
    }

    pub(crate) fn disconnect_live(&mut self) {
        self.capture.producer.disconnect();
        self.capture.worker.drain();
    }

    /// O(1). Split the policy-managed producer from the worker and export access.
    pub fn split(&mut self) -> (PolicyProducer<'_, N>, PolicyWorker<'_, N>) {
        (
            PolicyProducer {
                producer: self.capture.producer,
                authority: self.authority,
            },
            PolicyWorker {
                worker: self.capture.worker,
                access: crate::registry::ExportAccess {
                    shared: self.capture.export.shared,
                    pool: self.capture.export.pool,
                    authority: Some(self.authority),
                },
            },
        )
    }

    /// O(block samples). Allocation-free callback path.
    pub fn push(&mut self, tick: u64, samples: &[f32; N]) -> PushOutcome {
        PolicyProducer {
            producer: self.capture.producer,
            authority: self.authority,
        }
        .push(tick, samples)
    }

    /// O(1). Status derives from the same producer state that enforces capture.
    pub fn indicator(&self) -> Indicator {
        let producer = &self.capture.producer;
        if producer.permission_blocked || producer.disconnected {
            Indicator::Off
        } else if producer.cleared {
            Indicator::Cleared
        } else if producer.paused {
            Indicator::Paused
        } else {
            Indicator::Capturing
        }
    }

    /// O(1) off-thread audit work. Coordinate at a callback boundary.
    pub fn pause(&mut self, paused: bool) {
        if self.capture.producer.paused == paused {
            return;
        }
        self.capture.producer.cleared = false;
        self.capture.producer.set_paused(paused);
        self.authority.record(if paused {
            AuditKind::Paused
        } else {
            AuditKind::Resumed
        });
    }

    /// O(ring and queue samples). Run off the callback.
    pub fn clear(&mut self) {
        self.capture
            .worker
            .clear(self.capture.producer)
            .expect("paired endpoints");
        self.authority.record(AuditKind::Cleared);
    }

    /// Drain queued frames using the existing Recall worker.
    pub fn worker(&mut self) -> &mut CaptureWorker<N> {
        self.capture.worker
    }

    /// O(1). Access to export and the worker without bypassing authorization.
    pub fn export(&mut self) -> (&mut CaptureWorker<N>, crate::registry::ExportAccess<'_>) {
        (
            self.capture.worker,
            crate::registry::ExportAccess {
                shared: self.capture.export.shared,
                pool: self.capture.export.pool,
                authority: Some(self.authority),
            },
        )
    }
}

#[derive(Debug)]
pub struct PolicyProducer<'a, const N: usize> {
    producer: &'a mut crate::CaptureProducer<N>,
    authority: &'a Authority,
}

impl<const N: usize> PolicyProducer<'_, N> {
    /// O(block samples). Real-time path. The injected tick is in the grant clock's units.
    pub fn push(&mut self, tick: u64, samples: &[f32; N]) -> PushOutcome {
        let policy = self.authority;
        let previous = policy.callback_tick.load(Ordering::Relaxed);
        policy
            .callback_tick
            .store(previous.max(tick), Ordering::Release);
        self.producer
            .push_authorized(policy.allowed().then_some(samples))
    }
}

#[derive(Debug)]
pub struct PolicyWorker<'a, const N: usize> {
    pub worker: &'a mut CaptureWorker<N>,
    pub access: crate::registry::ExportAccess<'a>,
}

impl<'a, const N: usize> PolicyWorker<'a, N> {
    /// O(log ring blocks + selected segments). Consumes the worker split and
    /// returns its worker and an ordinary export plan, with no allocation.
    pub fn prepare_timeline_export(
        self,
        selection: &crate::timeline::FrameSelection,
    ) -> Result<(&'a mut CaptureWorker<N>, crate::export::ExportPlan<'a>), crate::timeline::Error>
    {
        use crate::timeline::{self, Error};
        let authority = self.access.authority.ok_or(Error::Unauthorized)?;
        if selection.source() != authority.descriptor.id {
            return Err(Error::UnknownSource);
        }
        if !authority.allowed() {
            return Err(Error::Unauthorized);
        }
        timeline::check(self.worker, selection)?;
        let plan = self
            .access
            .begin(
                self.worker,
                crate::export::Selection::Frames(selection.frames()),
            )
            .map_err(Error::Export)?;
        Ok((self.worker, plan))
    }
}
