use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering::SeqCst},
};

use crate::{ChannelReading, Reading};

/// A reader for the most recently published audio-block measurements.
#[derive(Debug, Clone)]
pub struct MeterReader(pub(super) Arc<Snapshot>);

impl MeterReader {
    /// Read a consistent snapshot, or return `None` if publication overlapped.
    /// An overlapping read can keep its previous result and try next time.
    pub fn try_read(&self) -> Option<Reading> {
        self.0.try_read()
    }
}

#[derive(Debug, Default)]
pub(super) struct ChannelSnapshot {
    peak: AtomicU64,
    rms: AtomicU64,
    clips: AtomicU64,
    true_peak: AtomicU64,
}

impl ChannelSnapshot {
    pub(super) fn store(&self, reading: ChannelReading) {
        self.peak.store(reading.sample_peak.to_bits(), SeqCst);
        self.rms.store(reading.rms.to_bits(), SeqCst);
        self.clips.store(reading.clip_count, SeqCst);
        self.true_peak.store(reading.true_peak.to_bits(), SeqCst);
    }

    pub(super) fn load(&self) -> ChannelReading {
        ChannelReading {
            sample_peak: f64::from_bits(self.peak.load(SeqCst)),
            rms: f64::from_bits(self.rms.load(SeqCst)),
            clip_count: self.clips.load(SeqCst),
            true_peak: f64::from_bits(self.true_peak.load(SeqCst)),
        }
    }
}

#[derive(Debug)]
pub(super) struct Snapshot {
    sequence: AtomicU64,
    channel_count: usize,
    channels: [ChannelSnapshot; 2],
    momentary: AtomicU64,
    short_term: AtomicU64,
    integrated: AtomicU64,
}

impl Snapshot {
    pub(super) fn new(channel_count: usize) -> Self {
        let silent = f64::NEG_INFINITY.to_bits();
        Self {
            sequence: AtomicU64::new(0),
            channel_count,
            channels: Default::default(),
            momentary: AtomicU64::new(silent),
            short_term: AtomicU64::new(silent),
            integrated: AtomicU64::new(silent),
        }
    }

    // One writer publishes with a bounded set of atomic loads and stores.
    // Sequential consistency gives both sequence reads and the values a single
    // order, so readers can detect an overlapping publication without retrying.
    pub(super) fn publish(&self, reading: Reading) {
        let sequence = self.sequence.load(SeqCst);
        self.sequence.store(sequence.wrapping_add(1), SeqCst);
        for (channel, value) in self.channels.iter().zip(reading.channels) {
            channel.store(value);
        }
        self.momentary
            .store(reading.momentary_lufs.to_bits(), SeqCst);
        self.short_term
            .store(reading.short_term_lufs.to_bits(), SeqCst);
        self.integrated
            .store(reading.integrated_lufs.to_bits(), SeqCst);
        self.sequence.store(sequence.wrapping_add(2), SeqCst);
    }

    fn try_read(&self) -> Option<Reading> {
        let before = self.sequence.load(SeqCst);
        if !before.is_multiple_of(2) {
            return None;
        }
        let reading = Reading {
            channel_count: self.channel_count,
            channels: self.channels.each_ref().map(ChannelSnapshot::load),
            momentary_lufs: f64::from_bits(self.momentary.load(SeqCst)),
            short_term_lufs: f64::from_bits(self.short_term.load(SeqCst)),
            integrated_lufs: f64::from_bits(self.integrated.load(SeqCst)),
        };
        (before == self.sequence.load(SeqCst)).then_some(reading)
    }
}
