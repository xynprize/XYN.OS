//! Per-source consent and ownership. Endpoint borrows keep the registry alive during capture.

use std::{
    collections::BTreeMap,
    sync::{Arc, Weak, atomic::Ordering},
};

use crate::{BudgetError, CapturePool, CaptureProducer, CaptureWorker, Shared, SourceConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    System,
    Instrument,
    Microphone,
    Call,
    Unknown,
}

#[derive(Debug)]
struct Source<const N: usize> {
    kind: SourceKind,
    config: SourceConfig,
    enabled: Option<Enabled<N>>,
}

#[derive(Debug)]
struct Enabled<const N: usize> {
    producer: CaptureProducer<N>,
    worker: CaptureWorker<N>,
    access: Arc<Shared>,
}

impl<const N: usize> Drop for Enabled<N> {
    fn drop(&mut self) {
        self.producer.disconnect();
        self.worker
            .clear(&mut self.producer)
            .expect("paired endpoints");
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RegistryError {
    Duplicate,
    Missing,
    Disabled,
    ConsentRequired,
    Budget(BudgetError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consent {
    Enable,
    AllowSensitiveSource,
}

#[derive(Debug)]
pub struct SourceRegistry<const N: usize> {
    sources: BTreeMap<u64, Source<N>>,
    pool: CapturePool,
}

/// Access to one enabled source. Both endpoint references can be sent to scoped threads.
#[derive(Debug)]
pub struct Capture<'a, const N: usize> {
    pub producer: &'a mut CaptureProducer<N>,
    pub worker: &'a mut CaptureWorker<N>,
    pub export: ExportAccess<'a>,
}

/// Permission to begin export from the matching source while its registry is alive.
#[derive(Debug)]
pub struct ExportAccess<'a> {
    pub(crate) shared: &'a Arc<Shared>,
    pub(crate) pool: &'a CapturePool,
    pub(crate) authority: Option<&'a crate::policy::Authority>,
}

/// O(1) status handle for a UI. It does not keep the source alive.
#[derive(Debug)]
pub struct CaptureIndicator(Weak<Shared>);

impl CaptureIndicator {
    pub fn is_capturing(&self) -> bool {
        self.0
            .upgrade()
            .is_some_and(|s| s.capturing.load(Ordering::Acquire))
    }
}

impl<'a, const N: usize> Capture<'a, N> {
    pub fn indicator(&self) -> CaptureIndicator {
        CaptureIndicator(Arc::downgrade(self.export.shared))
    }
}

impl<const N: usize> SourceRegistry<N> {
    pub fn new(cap_bytes: usize) -> Self {
        Self {
            sources: BTreeMap::new(),
            pool: CapturePool::new(cap_bytes),
        }
    }

    pub(crate) fn observation(&self, id: u64) -> Option<(SourceConfig, Option<&CaptureWorker<N>>)> {
        let source = self.sources.get(&id)?;
        Some((
            source.config,
            source.enabled.as_ref().map(|source| &source.worker),
        ))
    }

    /// O(log sources). Registers one disabled source.
    pub fn register(
        &mut self,
        id: u64,
        kind: SourceKind,
        config: SourceConfig,
    ) -> Result<(), RegistryError> {
        match self.sources.entry(id) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Source {
                    kind,
                    config,
                    enabled: None,
                });
                Ok(())
            }
            std::collections::btree_map::Entry::Occupied(_) => Err(RegistryError::Duplicate),
        }
    }

    /// O(log sources + queue blocks × block samples) plus the capture allocations.
    pub fn enable(&mut self, id: u64, consent: Consent) -> Result<(), RegistryError> {
        let source = self.sources.get_mut(&id).ok_or(RegistryError::Missing)?;
        if matches!(
            source.kind,
            SourceKind::Microphone | SourceKind::Call | SourceKind::Unknown
        ) && consent != Consent::AllowSensitiveSource
        {
            return Err(RegistryError::ConsentRequired);
        }
        if source.enabled.is_none() {
            let (producer, worker) = self
                .pool
                .add_source(source.config)
                .map_err(RegistryError::Budget)?;
            let access = Arc::clone(&worker.shared);
            source.enabled = Some(Enabled {
                producer,
                worker,
                access,
            });
        }
        Ok(())
    }

    /// O(log sources). True when the producer is enabled, unpaused and connected.
    pub fn is_capturing(&self, id: u64) -> bool {
        self.sources
            .get(&id)
            .and_then(|s| s.enabled.as_ref())
            .is_some_and(|s| s.access.capturing.load(Ordering::Acquire))
    }

    /// O(log sources). Borrows the endpoints and export permission without moving audio out.
    pub fn capture(&mut self, id: u64) -> Result<Capture<'_, N>, RegistryError> {
        let source = self.sources.get_mut(&id).ok_or(RegistryError::Missing)?;
        let source = source.enabled.as_mut().ok_or(RegistryError::Disabled)?;
        Ok(Capture {
            producer: &mut source.producer,
            worker: &mut source.worker,
            export: ExportAccess {
                shared: &source.access,
                pool: &self.pool,
                authority: None,
            },
        })
    }

    /// O(sources) to visit all enabled endpoints. Registration and consent remain per-source.
    pub fn captures(&mut self) -> impl Iterator<Item = (u64, Capture<'_, N>)> {
        self.sources.iter_mut().filter_map(|(&id, source)| {
            let source = source.enabled.as_mut()?;
            Some((
                id,
                Capture {
                    producer: &mut source.producer,
                    worker: &mut source.worker,
                    export: ExportAccess {
                        shared: &source.access,
                        pool: &self.pool,
                        authority: None,
                    },
                },
            ))
        })
    }

    /// O(log sources + ring and queue samples). Scrubs and deallocates this source off-thread.
    pub fn disable(&mut self, id: u64) -> Result<(), RegistryError> {
        self.sources
            .get_mut(&id)
            .ok_or(RegistryError::Missing)?
            .enabled = None;
        Ok(())
    }

    /// O(sources + total allocated samples). Scrubs and disables all sources off-thread.
    pub fn logout(&mut self) {
        for source in self.sources.values_mut() {
            source.enabled = None;
        }
    }
}
