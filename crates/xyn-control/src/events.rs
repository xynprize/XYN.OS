//! Control-thread event replay and delivery. Socket I/O belongs to each subscription worker.
mod meter_feed;

use meter_feed::{LatestMeters, MeterFeed, MeterSnapshot};

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        mpsc::{self, Receiver, SyncSender},
    },
    time::Duration,
};

use rtrb::{Consumer, Producer, RingBuffer};
use serde_json::Value;
use xyn_protocol::{Error, ErrorCode, Event, EventKind, SUBSCRIBABLE_EVENT_KINDS, Subscribe};

use crate::{history::Gesture, project::error};

const REPLAY_LIMIT: usize = 1024;
const QUEUE_LIMIT: usize = 256;
const SUBSCRIBER_LIMIT: usize = 16;
pub(crate) const SUBSCRIBER_LIMIT_MESSAGE: &str = "event subscriber limit reached";

#[derive(Debug, Default)]
struct Position {
    updating: AtomicBool,
    sequence: AtomicU64,
    revision: AtomicU64,
}

impl Position {
    fn set(&self, event: &Event) {
        self.updating.store(true, SeqCst);
        self.revision.store(event.revision, SeqCst);
        self.sequence.store(event.sequence, SeqCst);
        self.updating.store(false, SeqCst);
    }

    // Only readers retry. The control thread never waits for a reader.
    fn resync(&self) -> Arc<Event> {
        loop {
            let sequence = self.sequence.load(SeqCst);
            let revision = self.revision.load(SeqCst);
            if !self.updating.load(SeqCst) && sequence == self.sequence.load(SeqCst) {
                return resync(sequence, revision);
            }
            std::hint::spin_loop();
        }
    }
}

fn resync(sequence: u64, revision: u64) -> Arc<Event> {
    Arc::new(Event {
        sequence,
        revision,
        kind: EventKind::Resync,
        payload: Value::Null,
    })
}

#[derive(Debug, Default)]
pub(crate) struct Events {
    sequence: u64,
    ring: VecDeque<Arc<Event>>,
    subscribers: Vec<Subscriber>,
    position: Arc<Position>,
    previous_gain: Option<Gesture>,
    meters: LatestMeters,
    meter_version: u64,
}

#[derive(Debug)]
struct Outbox {
    kinds: Option<Vec<EventKind>>,
    overflow: AtomicBool,
    wants_meters: bool,
    closed: AtomicBool,
    opening: OnceLock<[Arc<Event>; 2]>,
    shutdown: OnceLock<Arc<Event>>,
    wake: SyncSender<()>,
}

type GainSlot = Mutex<Option<Arc<Event>>>;

#[derive(Debug)]
enum PendingEvent {
    Fixed(Arc<Event>),
    Gain(Arc<GainSlot>),
}

impl PendingEvent {
    fn take(self) -> Option<Arc<Event>> {
        match self {
            Self::Fixed(event) => Some(event),
            Self::Gain(slot) => slot.lock().expect("pending gain").take(),
        }
    }
}

#[derive(Debug)]
struct Subscriber {
    outbox: Weak<Outbox>,
    queue: Producer<PendingEvent>,
    last_gain: Weak<GainSlot>,
}

impl Subscriber {
    fn enqueue(&mut self, outbox: &Outbox, event: &Arc<Event>, gain: bool, coalesce: bool) {
        if outbox.overflow.load(SeqCst) {
            return;
        }
        if coalesce
            && let Some(slot) = self.last_gain.upgrade()
            && let Ok(mut pending) = slot.try_lock()
            && pending
                .as_ref()
                .is_some_and(|last| last.sequence + 1 == event.sequence)
        {
            *pending = Some(Arc::clone(event));
            outbox.notify();
            return;
        }
        let pending = if gain {
            let slot = Arc::new(Mutex::new(Some(Arc::clone(event))));
            self.last_gain = Arc::downgrade(&slot);
            PendingEvent::Gain(slot)
        } else {
            self.last_gain = Weak::new();
            PendingEvent::Fixed(Arc::clone(event))
        };
        if self.queue.push(pending).is_err() {
            outbox.overflow.store(true, SeqCst);
        }
        outbox.notify();
    }
}

impl Outbox {
    fn accepts(&self, kind: EventKind) -> bool {
        accepts(self.kinds.as_deref(), kind)
    }

    fn notify(&self) {
        let _ = self.wake.try_send(());
    }
}

fn accepts(filter: Option<&[EventKind]>, kind: EventKind) -> bool {
    matches!(kind, EventKind::Resync | EventKind::Shutdown)
        || filter.is_none_or(|kinds| kinds.contains(&kind))
}

#[derive(Debug)]
pub(crate) struct Subscription {
    outbox: Arc<Outbox>,
    position: Arc<Position>,
    wake: Receiver<()>,
    queue: Consumer<PendingEvent>,
    replay: VecDeque<Arc<Event>>,
    delivered: Option<u64>,
    closing: bool,
    shutdown_sent: bool,
    meters: Option<MeterFeed>,
}

#[derive(Debug)]
pub(crate) enum Delivery {
    Event(Arc<Event>),
    Pending,
    Closed,
}

impl Events {
    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    fn push(&mut self, revision: u64, kind: EventKind, payload: Value) -> Arc<Event> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .expect("event sequence exhausted");
        let event = Arc::new(Event {
            sequence: self.sequence,
            revision,
            kind,
            payload,
        });
        if self.ring.len() == REPLAY_LIMIT {
            self.ring.pop_front();
        }
        self.ring.push_back(Arc::clone(&event));
        event
    }

    /// O(subscribers) after payload preparation. Each queue is single-producer
    /// single-consumer. A gain slot is replaced only if it is still pending.
    pub fn publish(
        &mut self,
        revision: u64,
        kind: EventKind,
        payload: Value,
        gain: Option<Gesture>,
    ) {
        let is_gain = gain.is_some();
        let coalesce = is_gain && gain == self.previous_gain;
        self.previous_gain = gain;
        let event = self.push(revision, kind, payload);
        self.position.set(&event);
        self.subscribers.retain_mut(|subscriber| {
            let Some(target) = subscriber.outbox.upgrade() else {
                return false;
            };
            if target.opening.get().is_none() && target.accepts(kind) {
                subscriber.enqueue(&target, &event, is_gain, coalesce);
            }
            true
        });
    }

    /// O(subscribers). Deliver a project boundary even to filtered readers, then end
    /// the old streams. Ordinary publication and resubscription use the new revision.
    pub fn opened(&mut self, revision: u64, payload: Value) {
        self.previous_gain = None;
        self.meters = LatestMeters::default();
        let project = self.push(revision, EventKind::Project, payload);
        let boundary = self.push(revision, EventKind::Resync, Value::Null);
        for outbox in self
            .subscribers
            .iter()
            .filter_map(|subscriber| subscriber.outbox.upgrade())
        {
            let _ = outbox
                .opening
                .set([Arc::clone(&project), Arc::clone(&boundary)]);
            outbox.notify();
        }
        // A reader must be able to see its terminal pair before it can
        // observe a global overflow cursor at or past this boundary.
        self.position.set(&boundary);
    }

    /// O(subscribers). Terminal delivery bypasses the normal bounded deltas.
    pub fn shutdown(&mut self, revision: u64) {
        let event = self.push(revision, EventKind::Shutdown, Value::Null);
        for target in self
            .subscribers
            .iter()
            .filter_map(|subscriber| subscriber.outbox.upgrade())
        {
            let _ = target.shutdown.set(event.clone());
            target.notify();
        }
    }

    /// O(subscribers). Meter readers are opt-in and use a single overwrite
    /// slot outside replay and reliable event queues.
    pub fn has_meter_subscribers(&self) -> bool {
        self.subscribers
            .iter()
            .filter_map(|subscriber| subscriber.outbox.upgrade())
            .any(|outbox| outbox.wants_meters && outbox.opening.get().is_none())
    }

    /// O(subscribers). Never waits for a meter reader holding the slot.
    pub fn publish_meters(&mut self, revision: u64, payload: Value) -> bool {
        let Ok(mut latest) = self.meters.try_lock() else {
            return false;
        };
        self.meter_version = self.meter_version.wrapping_add(1);
        *latest = Some(MeterSnapshot {
            version: self.meter_version,
            event: Arc::new(Event {
                sequence: self.sequence,
                revision,
                kind: EventKind::Meters,
                payload,
            }),
        });
        drop(latest);
        for reader in self
            .subscribers
            .iter()
            .filter_map(|subscriber| subscriber.outbox.upgrade())
        {
            if reader.wants_meters {
                reader.notify();
            }
        }
        true
    }

    /// O(replay length + subscribers). Registration and replay capture happen
    /// on the same single publisher, so live events cannot overtake the replay.
    pub fn subscribe(&mut self, args: Subscribe, revision: u64) -> Result<Subscription, Error> {
        let wants_meters = args
            .kinds
            .as_ref()
            .is_some_and(|kinds| kinds.contains(&EventKind::Meters));
        if let Some(rate) = args.meters_hz
            && (!wants_meters || !(1..=60).contains(&rate))
        {
            return Err(error(
                ErrorCode::InvalidArgument,
                "metersHz requires the meters kind and a rate of 1–60",
            ));
        }
        if args.kinds.as_ref().is_some_and(|kinds| {
            kinds.len() > SUBSCRIBABLE_EVENT_KINDS.len()
                || kinds.iter().enumerate().any(|(idx, kind)| {
                    !SUBSCRIBABLE_EVENT_KINDS.contains(kind) || kinds[..idx].contains(kind)
                })
        }) {
            return Err(error(
                ErrorCode::InvalidArgument,
                "expected unique model, transport, history, project, engine, render, meters, record.take or record.warning kinds",
            ));
        }
        self.subscribers
            .retain(|target| target.outbox.strong_count() != 0);
        if self.subscribers.len() == SUBSCRIBER_LIMIT {
            return Err(error(ErrorCode::ResourceLimit, SUBSCRIBER_LIMIT_MESSAGE));
        }
        let replay = match args.from_sequence {
            Some(from)
                if from > self.sequence
                    || self
                        .ring
                        .front()
                        .is_some_and(|first| from < first.sequence - 1) =>
            {
                VecDeque::from([resync(self.sequence, revision)])
            }
            Some(from) => self
                .ring
                .iter()
                .filter(|event| event.sequence > from && accepts(args.kinds.as_deref(), event.kind))
                .cloned()
                .collect(),
            None => VecDeque::new(),
        };
        let (signal, wake) = mpsc::sync_channel(1);
        let outbox = Arc::new(Outbox {
            kinds: args.kinds,
            wants_meters,
            overflow: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            opening: OnceLock::new(),
            shutdown: OnceLock::new(),
            wake: signal,
        });
        let (producer, queue) = RingBuffer::new(QUEUE_LIMIT);
        self.subscribers.push(Subscriber {
            outbox: Arc::downgrade(&outbox),
            queue: producer,
            last_gain: Weak::new(),
        });
        Ok(Subscription {
            outbox,
            position: Arc::clone(&self.position),
            wake,
            queue,
            replay,
            delivered: None,
            closing: false,
            shutdown_sent: false,
            meters: wants_meters
                .then(|| MeterFeed::new(self.meters.clone(), args.meters_hz.unwrap_or(30))),
        })
    }
}

impl Drop for Events {
    /// O(subscribers + retained events). Wake idle workers on session shutdown.
    fn drop(&mut self) {
        for outbox in self
            .subscribers
            .drain(..)
            .filter_map(|target| target.outbox.upgrade())
        {
            outbox.closed.store(true, SeqCst);
            outbox.notify();
        }
    }
}

impl Subscription {
    pub fn meter_due(&self) -> bool {
        self.meters.as_ref().is_some_and(MeterFeed::is_due)
    }

    pub fn next_meter(&mut self) -> Option<Arc<Event>> {
        if self.outbox.closed.load(SeqCst)
            || self.outbox.opening.get().is_some()
            || self.outbox.shutdown.get().is_some()
        {
            return None;
        }
        self.meters.as_mut().and_then(MeterFeed::next)
    }

    pub fn wait(&self, timeout: Duration) {
        let timeout = self
            .meters
            .as_ref()
            .map_or(timeout, |meters| meters.wait_timeout(timeout));
        let _ = self.wake.recv_timeout(timeout);
    }

    /// O(1) normally, O(discarded events) on overflow or a project boundary.
    pub fn next(&mut self) -> Delivery {
        loop {
            if let Some(shutdown) = self.outbox.shutdown.get() {
                return if std::mem::replace(&mut self.shutdown_sent, true) {
                    Delivery::Closed
                } else {
                    Delivery::Event(shutdown.clone())
                };
            }
            if !self.closing
                && let Some(pair) = self.outbox.opening.get()
            {
                self.replay = pair.iter().map(Arc::clone).collect();
                self.closing = true;
            }
            if self.closing {
                return self
                    .replay
                    .pop_front()
                    .map_or(Delivery::Closed, Delivery::Event);
            }
            if self.outbox.closed.load(SeqCst) {
                if self.outbox.shutdown.get().is_some() {
                    continue;
                }
                return Delivery::Closed;
            }
            let event = if self.outbox.overflow.load(SeqCst) {
                self.replay.clear();
                // The producer skips deltas until the old backlog is dropped.
                while self.queue.pop().is_ok() {}
                self.outbox.overflow.store(false, SeqCst);
                Some(self.position.resync())
            } else {
                self.replay
                    .pop_front()
                    .or_else(|| self.queue.pop().ok().and_then(PendingEvent::take))
            };
            if self.outbox.opening.get().is_some() || self.outbox.shutdown.get().is_some() {
                continue;
            }
            match event {
                Some(event) if self.delivered.is_none_or(|last| last < event.sequence) => {
                    self.delivered = Some(event.sequence);
                    return Delivery::Event(event);
                }
                Some(_) => continue,
                None => return Delivery::Pending,
            }
        }
    }
}

pub(crate) fn gain_gesture(command: &xyn_protocol::Command) -> Option<Gesture> {
    match command {
        xyn_protocol::Command::TrackSet(args) if args.gain_db.is_some() => {
            Gesture::from_command(command)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn take(sub: &mut Subscription) -> Arc<Event> {
        match sub.next() {
            Delivery::Event(event) => event,
            other => panic!("expected event, got {other:?}"),
        }
    }

    #[test]
    fn contended_meter_slot_leaves_reliable_events_available() {
        let mut events = Events::default();
        let slot = events.meters.clone();
        let guard = slot.lock().unwrap();
        assert!(!events.publish_meters(0, json!({"tracks":{}})));
        events.publish(1, EventKind::Model, json!({}), None);
        assert_eq!(events.sequence(), 1);
        drop(guard);
        assert!(events.publish_meters(1, json!({"tracks":{}})));
        assert_eq!(events.sequence(), 1);
        assert_eq!(events.ring.len(), 1);
    }

    fn args(from_sequence: Option<u64>) -> Subscribe {
        Subscribe {
            from_sequence,
            meters_hz: None,
            kinds: None,
        }
    }

    #[test]
    fn bounded_replay_and_slow_reader_resync_do_not_affect_fast_reader() {
        let mut events = Events::default();
        let mut slow = events.subscribe(args(None), 0).unwrap();
        let mut fast = events.subscribe(args(None), 0).unwrap();
        for seq in 1..=1026 {
            events.publish(seq, EventKind::Model, json!(seq), None);
            assert_eq!(take(&mut fast).sequence, seq);
        }
        let event = take(&mut slow);
        assert_eq!(
            (event.kind, event.sequence, event.revision),
            (EventKind::Resync, 1026, 1026)
        );
        assert!(matches!(slow.next(), Delivery::Pending));

        let mut old = events.subscribe(args(Some(1)), 1026).unwrap();
        assert_eq!(take(&mut old).kind, EventKind::Resync);
        let mut replay = events.subscribe(args(Some(2)), 1026).unwrap();
        events.publish(1027, EventKind::Model, json!(1027), None);
        for seq in 3..=1027 {
            assert_eq!(take(&mut replay).sequence, seq);
        }
        assert!(matches!(replay.next(), Delivery::Pending));
        assert_eq!(take(&mut slow).sequence, 1027);
    }

    #[test]
    fn coalescing_keeps_latest_pending_gain_and_ring_keeps_both() {
        let mut events = Events::default();
        let mut subscriber = events.subscribe(args(None), 0).unwrap();
        let gesture = || {
            Some(Gesture::Gain {
                id: "drag".into(),
                track: "track".into(),
            })
        };
        events.publish(1, EventKind::Model, json!(-3), gesture());
        events.publish(2, EventKind::Model, json!(-6), gesture());
        assert_eq!(take(&mut subscriber).payload, -6);
        assert!(matches!(subscriber.next(), Delivery::Pending));
        let mut replay = events.subscribe(args(Some(0)), 2).unwrap();
        assert_eq!(take(&mut replay).sequence, 1);
        assert_eq!(take(&mut replay).sequence, 2);
        events.publish(3, EventKind::Model, json!(-9), gesture());
        assert_eq!(take(&mut subscriber).sequence, 3);
    }

    #[test]
    fn overflow_cannot_overtake_a_project_boundary_being_published() {
        let mut events = Events::default();
        let mut reader = events.subscribe(args(None), 0).unwrap();
        for revision in 1..=257 {
            events.publish(revision, EventKind::Model, Value::Null, None);
        }
        // Pause project publication after adding both retained events, before
        // the control thread makes its terminal pair visible to this reader.
        let project = events.push(258, EventKind::Project, Value::Null);
        let boundary = events.push(258, EventKind::Resync, Value::Null);
        let overflow = take(&mut reader);
        assert_eq!((overflow.kind, overflow.sequence), (EventKind::Resync, 257));
        reader.outbox.opening.set([project, boundary]).unwrap();
        assert_eq!(take(&mut reader).sequence, 258);
        assert_eq!(take(&mut reader).sequence, 259);
        assert!(matches!(reader.next(), Delivery::Closed));
    }

    #[test]
    fn subscriber_limit_cleanup_and_project_boundary() {
        let mut events = Events::default();
        let mut readers: Vec<_> = (0..16)
            .map(|_| {
                events
                    .subscribe(
                        Subscribe {
                            from_sequence: None,
                            meters_hz: None,
                            kinds: Some(vec![EventKind::Transport]),
                        },
                        0,
                    )
                    .unwrap()
            })
            .collect();
        assert_eq!(
            events.subscribe(args(None), 0).unwrap_err().code,
            ErrorCode::ResourceLimit
        );
        drop(readers.pop());
        let mut new = events.subscribe(args(None), 0).unwrap();
        events.opened(4, json!({"command":"project.open"}));
        for reader in readers.iter_mut().chain([&mut new]) {
            assert_eq!(take(reader).kind, EventKind::Project);
            assert_eq!(take(reader).kind, EventKind::Resync);
            assert!(matches!(reader.next(), Delivery::Closed));
        }
        drop(readers);
        drop(new);
        let mut reader = events.subscribe(args(None), 4).unwrap();
        drop(events);
        assert!(matches!(reader.next(), Delivery::Closed));
    }
}
