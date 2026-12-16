use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use xyn_meter::{MeterConsumer, MeterFrame};
use xyn_protocol::MeterTap;

use super::{EngineControl, Session};

const POLL_INTERVAL: Duration = Duration::from_millis(8);

/// Maps an engine slot to a committed model track. After clearing and reusing
/// a slot, return the sequence from MeterProducer::clear as the barrier.
#[derive(Debug, Clone, Copy)]
pub struct MeterTrack<'a> {
    pub track_id: &'a str,
    pub after_sequence: u64,
}

#[derive(Debug)]
struct Reading {
    id: String,
    tap: MeterTap,
    frame: MeterFrame,
}

#[derive(Debug)]
pub(super) struct Meters {
    consumer: Option<MeterConsumer>,
    tracks: BTreeMap<usize, Reading>,
    last_poll: Option<Instant>,
    dirty: bool,
}

impl Meters {
    pub fn new(consumer: Option<MeterConsumer>) -> Self {
        Self {
            consumer,
            tracks: BTreeMap::new(),
            last_poll: None,
            dirty: false,
        }
    }

    fn clear(&mut self) {
        if !self.tracks.is_empty() {
            self.tracks.clear();
            self.dirty = true;
        }
    }

    fn payload(&self) -> Value {
        let tracks: BTreeMap<_,_> = self.tracks.values().map(|reading| {
            let frame = &reading.frame;
            let channels: Vec<_> = frame.channels[..frame.channel_count].iter().map(|channel| {
                json!({"samplePeak":channel.sample_peak,"rms":channel.rms,"truePeak":channel.true_peak,
                    "clipCount":channel.clip_count})
            }).collect();
            (reading.id.as_str(), json!({"sequence":frame.sequence,"channelCount":frame.channel_count,
                "channels":channels,"tap":reading.tap}))
        }).collect();
        json!({"tracks":tracks})
    }
}

impl<E: EngineControl> Session<E> {
    pub(super) fn reset_meters(&mut self) {
        self.meters.clear();
        self.meters.last_poll = None;
    }

    pub(super) fn refresh_meter_bus(&mut self) {
        if let Some(consumer) = self.engine.meter_bus() {
            self.meters.consumer = Some(consumer);
        }
        self.reset_meters();
    }

    /// O(bus slots + changed slots × log tracks + subscribers). Called only
    /// on the session owner. Reader contention may delay a snapshot, never
    /// the control thread. Return the next useful wake interval if subscribed.
    pub fn poll_meters(&mut self) -> Option<Duration> {
        if !self.events.has_meter_subscribers() || self.meters.consumer.is_none() {
            return None;
        }
        let now = Instant::now();
        let remaining = self
            .meters
            .last_poll
            .map(|time| POLL_INTERVAL.saturating_sub(now.saturating_duration_since(time)));
        if let Some(remaining) = remaining.filter(|remaining| !remaining.is_zero()) {
            return Some(remaining);
        }
        self.meters.last_poll = Some(now);
        if self.require_engine().is_ok() {
            self.collect_meter_readings();
        } else {
            self.meters.clear();
        }
        if self.meters.dirty
            && self
                .events
                .publish_meters(self.revision, self.meters.payload())
        {
            self.meters.dirty = false;
        }
        Some(POLL_INTERVAL.saturating_sub(now.elapsed()))
    }

    fn collect_meter_readings(&mut self) {
        let meter_track = |slot, sequence| {
            let mapping = self.engine.meter_track(slot)?;
            if sequence <= mapping.after_sequence {
                return None;
            }
            let tap = self.project.track_meter_tap(mapping.track_id)?;
            Some((mapping.track_id, tap))
        };
        let before = self.meters.tracks.len();
        self.meters.tracks.retain(|&slot, reading| {
            meter_track(slot, reading.frame.sequence) == Some((reading.id.as_str(), reading.tap))
        });
        self.meters.dirty |= self.meters.tracks.len() != before;
        let consumer = self
            .meters
            .consumer
            .as_mut()
            .expect("active meter consumer");
        for update in consumer.drain_changed() {
            if let Some(frame) = update.frame
                && let Some((id, tap)) = meter_track(update.track_slot, frame.sequence)
            {
                self.meters.tracks.insert(
                    update.track_slot,
                    Reading {
                        id: id.into(),
                        tap,
                        frame,
                    },
                );
                self.meters.dirty = true;
            } else {
                self.meters.dirty |= self.meters.tracks.remove(&update.track_slot).is_some();
            }
        }
    }
}
