use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use xyn_protocol::Event;

#[derive(Debug)]
pub(super) struct MeterSnapshot {
    pub version: u64,
    pub event: Arc<Event>,
}

pub(super) type LatestMeters = Arc<Mutex<Option<MeterSnapshot>>>;

#[derive(Debug)]
pub(super) struct MeterFeed {
    latest: LatestMeters,
    period: Duration,
    due: Instant,
    seen: Option<u64>,
}

impl MeterFeed {
    pub fn new(latest: LatestMeters, hertz: u16) -> Self {
        Self {
            latest,
            period: Duration::from_nanos(1_000_000_000_u64.div_ceil(u64::from(hertz))),
            due: Instant::now(),
            seen: None,
        }
    }

    pub fn is_due(&self) -> bool {
        Instant::now() >= self.due
    }

    /// O(1), with no queue and no waiting on the control publisher.
    pub fn next(&mut self) -> Option<Arc<Event>> {
        let now = Instant::now();
        if now < self.due {
            return None;
        }
        let guard = self.latest.try_lock().ok()?;
        let snapshot = guard.as_ref()?;
        if self.seen == Some(snapshot.version) {
            return None;
        }
        self.seen = Some(snapshot.version);
        self.due = now + self.period;
        Some(snapshot.event.clone())
    }

    pub fn wait_timeout(&self, idle: Duration) -> Duration {
        let left = self.due.saturating_duration_since(Instant::now());
        if left.is_zero() { idle } else { left.min(idle) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use xyn_protocol::EventKind;

    #[test]
    fn stalled_reader_only_has_the_latest_snapshot_available() {
        let shared = LatestMeters::default();
        let mut slow = MeterFeed::new(shared.clone(), 10);
        for version in 1..=4096 {
            *shared.lock().unwrap() = Some(MeterSnapshot {
                version,
                event: Arc::new(Event {
                    sequence: 0,
                    revision: 0,
                    kind: EventKind::Meters,
                    payload: json!(version),
                }),
            });
        }
        assert_eq!(slow.next().unwrap().payload, 4096);
        slow.due = Instant::now();
        assert!(slow.next().is_none());
    }
}
