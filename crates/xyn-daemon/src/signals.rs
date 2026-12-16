use signal_hook::{
    SigId,
    consts::{SIGINT, SIGTERM},
    flag,
    low_level::unregister,
};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) struct Signals {
    stop: Arc<AtomicBool>,
    registrations: Vec<SigId>,
}

impl Signals {
    pub(super) fn register() -> io::Result<Self> {
        let mut signals = Self {
            stop: Arc::new(AtomicBool::new(false)),
            registrations: Vec::new(),
        };
        for signal in [SIGTERM, SIGINT] {
            signals
                .registrations
                .push(flag::register(signal, signals.stop.clone())?);
        }
        Ok(signals)
    }

    pub(super) fn running(&self) -> bool {
        !self.stop.load(Ordering::Acquire)
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        for id in self.registrations.drain(..) {
            unregister(id);
        }
    }
}
