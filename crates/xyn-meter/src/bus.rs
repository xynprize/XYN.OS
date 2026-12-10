use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
};

use crate::{ChannelReading, MeterError, snapshot::ChannelSnapshot, true_peak::TruePeak};

/// A per-block reading. Amplitudes are linear and relative to full scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeterFrame {
    pub sequence: u64,
    pub channel_count: usize,
    /// The unused channel is zeroed for mono.
    pub channels: [ChannelReading; 2],
}

/// Latest value at a slot that changed since the previous drain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeterUpdate {
    pub track_slot: usize,
    pub sequence: u64,
    /// `None` indicates that the adapter cleared this slot.
    pub frame: Option<MeterFrame>,
}

/// Prepares one producer and one consumer for a fixed number of track slots.
#[derive(Debug)]
pub struct MeterBus;

impl MeterBus {
    /// Allocate O(max_tracks) state off the audio thread. Supports mono or
    /// stereo and the same sample rates as the standalone meter.
    pub fn prepare(
        max_tracks: usize,
        channels: usize,
        sample_rate: u32,
    ) -> Result<(MeterProducer, MeterConsumer), MeterError> {
        if max_tracks == 0
            || !matches!(channels, 1 | 2)
            || !matches!(sample_rate, 44_100 | 48_000 | 96_000)
        {
            return Err(MeterError::InvalidConfig);
        }
        let slots = Arc::<[Slot]>::from(allocate::<Slot>(max_tracks)?);
        Ok((
            MeterProducer {
                slots: Arc::clone(&slots),
                history: allocate(max_tracks)?,
                channels,
            },
            MeterConsumer {
                slots,
                cache: allocate(max_tracks)?,
                channels,
            },
        ))
    }
}

fn allocate<T: Default>(len: usize) -> Result<Vec<T>, MeterError> {
    let mut items = Vec::new();
    items
        .try_reserve_exact(len)
        .map_err(|_| MeterError::InvalidConfig)?;
    items.resize_with(len, T::default);
    Ok(items)
}

#[derive(Debug, Default)]
struct Slot {
    sequence: AtomicU64,
    present: AtomicBool,
    readings: [ChannelSnapshot; 2],
}

impl Slot {
    // One writer. The odd sequence marks a write in progress. Sequential
    // consistency orders the sequence checks with every atomic field access.
    fn publish(&self, readings: Option<[ChannelReading; 2]>) -> u64 {
        let previous = self.sequence.load(SeqCst);
        self.sequence.store(previous.wrapping_add(1), SeqCst);
        if let Some(readings) = readings {
            for (cell, reading) in self.readings.iter().zip(readings) {
                cell.store(reading);
            }
        }
        self.present.store(readings.is_some(), SeqCst);
        // Zero is reserved for the never-published value.
        let mut next = previous.wrapping_add(2);
        if next == 0 {
            next = 2;
        }
        self.sequence.store(next, SeqCst);
        next / 2
    }

    fn read(&self, channel_count: usize) -> Option<(u64, Option<MeterFrame>)> {
        let before = self.sequence.load(SeqCst);
        if before == 0 || !before.is_multiple_of(2) {
            return None;
        }
        let frame = self.present.load(SeqCst).then(|| MeterFrame {
            sequence: before / 2,
            channel_count,
            channels: self.readings.each_ref().map(ChannelSnapshot::load),
        });
        (before == self.sequence.load(SeqCst)).then_some((before / 2, frame))
    }
}

/// The single audio-side writer. Prepare and drop it off the audio thread.
#[derive(Debug)]
pub struct MeterProducer {
    slots: Arc<[Slot]>,
    history: Vec<[TruePeak; 2]>,
    channels: usize,
}

impl MeterProducer {
    /// Measure planar audio and publish the most recent block. All channels
    /// must have equal, nonzero lengths and finite samples. A rejected block
    /// leaves the slot and its FIR history unchanged.
    ///
    /// O(frames × channels), wait-free, no allocation, locks or syscalls.
    /// True peak uses the streaming 4× FIR and retains the delay line across
    /// blocks. An interpolation is reported in the block where it is computed.
    pub fn push(&mut self, track_slot: usize, block: &[&[f32]]) -> Result<(), MeterError> {
        let Some(slot) = self.slots.get(track_slot) else {
            return Err(MeterError::InvalidBlock);
        };
        if block.len() != self.channels
            || block[0].is_empty()
            || block.iter().any(|samples| samples.len() != block[0].len())
        {
            return Err(MeterError::InvalidBlock);
        }
        if block
            .iter()
            .flat_map(|channel| channel.iter())
            .any(|x| !x.is_finite())
        {
            return Err(MeterError::NonFiniteSample);
        }

        let mut readings = [ChannelReading::default(); 2];
        for ((reading, filter), samples) in readings
            .iter_mut()
            .zip(&mut self.history[track_slot])
            .zip(block)
        {
            filter.begin_block();
            let mut energy = 0.0;
            for &sample in *samples {
                let sample = f64::from(sample);
                let magnitude = sample.abs();
                reading.sample_peak = reading.sample_peak.max(magnitude);
                reading.clip_count += u64::from(magnitude >= 1.0);
                energy += sample * sample;
                filter.push(sample);
            }
            reading.rms = (energy / samples.len() as f64).sqrt();
            reading.true_peak = filter.peak();
        }
        slot.publish(Some(readings));
        Ok(())
    }

    /// O(1) clear at a track removal or reassign boundary, before any audio
    /// from a new track reaches the slot. Publishes a tombstone and resets FIR
    /// history and returns the sequence of the clear. The sequence remains
    /// slot-local across reuse, so an adapter can reject frames for the old
    /// track using this barrier.
    pub fn clear(&mut self, track_slot: usize) -> Result<u64, MeterError> {
        let Some(slot) = self.slots.get(track_slot) else {
            return Err(MeterError::InvalidBlock);
        };
        self.history[track_slot] = Default::default();
        Ok(slot.publish(None))
    }
}

#[derive(Debug, Default)]
struct Cached {
    sequence: u64,
    frame: Option<MeterFrame>,
    drained: u64,
}

/// The single control-side reader. It coalesces updates to the latest value.
#[derive(Debug)]
pub struct MeterConsumer {
    slots: Arc<[Slot]>,
    cache: Vec<Cached>,
    channels: usize,
}

impl MeterConsumer {
    fn refresh(&mut self, track_slot: usize) -> Option<&mut Cached> {
        let cached = self.cache.get_mut(track_slot)?;
        if let Some((sequence, frame)) = self.slots[track_slot].read(self.channels) {
            cached.sequence = sequence;
            cached.frame = frame;
        }
        Some(cached)
    }

    /// O(1) read. If a concurrent publication overlaps, retain the last
    /// complete frame, or return `None` if the slot has no known live frame.
    pub fn latest(&mut self, track_slot: usize) -> Option<MeterFrame> {
        self.refresh(track_slot)?.frame
    }

    /// O(max_tracks) scan. Allocates at most one result per changed slot.
    /// Independent of calls to `latest`. Overlapped writes remain eligible
    /// for a later drain. Multiple writes to a slot coalesce.
    pub fn drain_changed(&mut self) -> Vec<MeterUpdate> {
        let mut changed = Vec::new();
        for track_slot in 0..self.cache.len() {
            let cached = self.refresh(track_slot).expect("slot is in range");
            if cached.sequence != cached.drained {
                changed.push(MeterUpdate {
                    track_slot,
                    sequence: cached.sequence,
                    frame: cached.frame,
                });
                cached.drained = cached.sequence;
            }
        }
        changed
    }
}
