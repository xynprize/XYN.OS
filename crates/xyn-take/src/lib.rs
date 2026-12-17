//! Engine-independent recording. Create, join and drop handles off the audio thread.

mod disk;
pub mod external;
mod wave;

use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use rtrb::{Producer, RingBuffer};
use serde::{Deserialize, Serialize};

pub use external::{ExpectedTake, TakeImport, TakeImportError, WaveEncoding, import_take};

pub const MAX_CHANNELS: usize = 8;
const MAX_RING_ENTRIES: usize = 1 << 20;
const ACTIVE: u8 = 1;
const STOP: u8 = 2;
const DISCONNECTED: u8 = 4;
const ABANDON: u8 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SampleFormat {
    #[default]
    Float32,
    Pcm24,
}

impl SampleFormat {
    fn bytes(self) -> u16 {
        match self {
            Self::Float32 => 4,
            Self::Pcm24 => 3,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TakeOptions {
    pub sample_rate: u32,
    pub channels: u16,
    pub format: SampleFormat,
    pub start_position: u64,
    /// SPSC entries shared by sample frames and explicitly queued events.
    pub ring_capacity: usize,
    pub commit_interval: Duration,
}

impl Default for TakeOptions {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            format: SampleFormat::Float32,
            start_position: 0,
            ring_capacity: 16_384,
            commit_interval: Duration::from_secs(2),
        }
    }
}

impl TakeOptions {
    fn validate(self) -> io::Result<()> {
        if !(1..=MAX_CHANNELS as u16).contains(&self.channels)
            || self.sample_rate == 0
            || self
                .sample_rate
                .checked_mul(u32::from(self.channels * self.format.bytes()))
                .is_none()
            || !(1..=MAX_RING_ENTRIES).contains(&self.ring_capacity)
            || self.commit_interval.is_zero()
        {
            return Err(invalid("invalid take options"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum DiscontinuityKind {
    RingOverflow,
    Xrun,
    DeviceDisconnect,
    RateChange { new_rate: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discontinuity {
    /// Absolute sample position in the original take timebase.
    pub position: u64,
    /// Missing timeline frames. The WAV stores only captured PCM.
    pub missing_frames: u64,
    #[serde(flatten)]
    pub kind: DiscontinuityKind,
}

#[derive(Debug, PartialEq, Eq)]
pub struct TakeRecord {
    pub path: PathBuf,
    /// SHA-256 of the entire published WAV, including the metadata chunk.
    pub sha256: [u8; 32],
    pub frames: u64,
    pub sample_rate: u32,
    pub channels: u16,
    pub format: SampleFormat,
    pub start_position: u64,
    pub discontinuities: Vec<Discontinuity>,
    pub salvaged: bool,
    /// Optional cache result. A cache failure leaves the published take usable.
    pub waveform: Option<Result<PathBuf, String>>,
}

#[derive(Debug)]
pub struct SalvageFailure {
    pub path: PathBuf,
    pub error: io::Error,
}

#[derive(Debug, Default)]
pub struct SalvageReport {
    pub recovered: Vec<TakeRecord>,
    pub failed: Vec<SalvageFailure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushStatus {
    Accepted,
    Dropped,
    InvalidInput,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventStatus {
    Accepted,
    Full,
    InvalidInput,
    Closed,
}

#[derive(Clone, Copy, Debug)]
enum Entry {
    Frame {
        position: u64,
        samples: [f32; MAX_CHANNELS],
    },
    Event(Discontinuity),
}

#[derive(Debug)]
struct Shared {
    state: AtomicU8,
    position: AtomicU64,
}

impl Shared {
    fn enter(&self) -> Option<Admission<'_>> {
        self.state
            .compare_exchange(0, ACTIVE, Ordering::Acquire, Ordering::Relaxed)
            .ok()?;
        Some(Admission(&self.state))
    }
}

struct Admission<'a>(&'a AtomicU8);

impl Drop for Admission<'_> {
    fn drop(&mut self) {
        self.0.fetch_and(!ACTIVE, Ordering::Release);
    }
}

#[derive(Debug)]
pub struct TakeInput {
    producer: Producer<Entry>,
    shared: Arc<Shared>,
    channels: usize,
}

impl TakeInput {
    /// Push a whole interleaved block in O(frames × channels) time and O(1)
    /// space. If it does not fit, advance the timeline and drop the whole block
    /// in O(1) time. Adjacent drops are coalesced by the writer.
    pub fn push(&mut self, samples: &[f32]) -> PushStatus {
        if !samples.len().is_multiple_of(self.channels) {
            return PushStatus::InvalidInput;
        }
        let Some(_admission) = self.shared.enter() else {
            return PushStatus::Closed;
        };
        let frames = samples.len() / self.channels;
        let position = self.shared.position.load(Ordering::Relaxed);
        let Some(end) = position.checked_add(frames as u64) else {
            return PushStatus::InvalidInput;
        };
        let status = if let Ok(chunk) = self.producer.write_chunk_uninit(frames) {
            chunk.fill_from_iter(samples.chunks_exact(self.channels).enumerate().map(
                |(index, frame)| {
                    let mut samples = [0.0; MAX_CHANNELS];
                    samples[..frame.len()].copy_from_slice(frame);
                    Entry::Frame {
                        position: position + index as u64,
                        samples,
                    }
                },
            ));
            PushStatus::Accepted
        } else {
            PushStatus::Dropped
        };
        self.shared.position.store(end, Ordering::Release);
        status
    }

    /// Queue an xrun in O(1) time. A full event queue leaves the timeline
    /// unchanged, so the caller can retry before submitting further audio.
    pub fn xrun(&mut self, missing_frames: u64) -> EventStatus {
        self.event(DiscontinuityKind::Xrun, missing_frames)
    }

    /// Mark a device rate change in O(1) time. The WAV keeps its original
    /// rate. Supply original-rate audio subsequently or start a new take.
    pub fn rate_change(&mut self, new_rate: u32) -> EventStatus {
        if new_rate == 0 {
            return EventStatus::InvalidInput;
        }
        self.event(DiscontinuityKind::RateChange { new_rate }, 0)
    }

    fn event(&mut self, kind: DiscontinuityKind, missing_frames: u64) -> EventStatus {
        let Some(_admission) = self.shared.enter() else {
            return EventStatus::Closed;
        };
        let position = self.shared.position.load(Ordering::Relaxed);
        let Some(end) = position.checked_add(missing_frames) else {
            return EventStatus::InvalidInput;
        };
        let event = Discontinuity {
            position,
            missing_frames,
            kind,
        };
        if self.producer.push(Entry::Event(event)).is_err() {
            return EventStatus::Full;
        }
        self.shared.position.store(end, Ordering::Release);
        EventStatus::Accepted
    }

    /// Stop at the current sample position in O(1). This works even when the
    /// ring is full. Returns whether the disconnect initiated the stop.
    pub fn disconnect(&mut self) -> bool {
        self.shared
            .state
            .compare_exchange(0, STOP | DISCONNECTED, Ordering::Release, Ordering::Relaxed)
            .is_ok()
    }
}

impl Drop for TakeInput {
    fn drop(&mut self) {
        self.shared.state.fetch_or(STOP, Ordering::Release);
    }
}

/// Owns the disk worker. Finish or drop this handle on a non-audio thread.
#[derive(Debug)]
pub struct TakeWriter {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<io::Result<Option<TakeRecord>>>>,
}

impl TakeWriter {
    /// Prepare a take in an existing project takes directory and start its
    /// writer. O(ring capacity) storage and setup, plus filesystem operations.
    /// The final name must be a single filename ending in .wav.
    pub fn start(
        directory: impl AsRef<Path>,
        name: &str,
        options: TakeOptions,
    ) -> io::Result<(TakeInput, Self)> {
        Self::start_inner(directory.as_ref(), name, options, None)
    }

    /// Start recording with a live waveform reader. Its cache is published
    /// after the take, in O(peak count), and reported in the take record.
    pub fn start_with_waveform(
        directory: impl AsRef<Path>,
        name: &str,
        options: TakeOptions,
        cache_dir: impl Into<PathBuf>,
    ) -> io::Result<(TakeInput, Self, xyn_media::LiveWaveformReader)> {
        options.validate()?;
        let waveform = xyn_media::LiveWaveform::new(xyn_media::AudioSpec {
            format: xyn_media::AudioFormat::Wav,
            channels: usize::from(options.channels),
            sample_rate: options.sample_rate,
            bit_depth: Some(u32::from(options.format.bytes()) * 8),
        })?;
        let reader = waveform.reader();
        let (input, writer) = Self::start_inner(
            directory.as_ref(),
            name,
            options,
            Some((waveform, cache_dir.into())),
        )?;
        Ok((input, writer, reader))
    }

    fn start_inner(
        directory: &Path,
        name: &str,
        options: TakeOptions,
        waveform: Option<(xyn_media::LiveWaveform, PathBuf)>,
    ) -> io::Result<(TakeInput, Self)> {
        options.validate()?;
        let staging = disk::Staging::create(directory, name, options)?;
        let (producer, consumer) = RingBuffer::new(options.ring_capacity);
        let shared = Arc::new(Shared {
            state: AtomicU8::new(0),
            position: AtomicU64::new(options.start_position),
        });
        let writer_state = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("xyn-take".into())
            .spawn(move || {
                let result = disk::record(staging, consumer, &writer_state, waveform);
                writer_state.state.fetch_or(STOP, Ordering::Release);
                result
            })?;
        let input = TakeInput {
            producer,
            channels: usize::from(options.channels),
            shared: Arc::clone(&shared),
        };
        Ok((
            input,
            Self {
                shared,
                worker: Some(worker),
            },
        ))
    }

    /// Stop admission, drain queued audio and publish. This waits for the
    /// writer. Cost is linear in queued samples plus published bytes for hashing.
    pub fn finish(mut self) -> io::Result<TakeRecord> {
        self.shared.state.fetch_or(STOP, Ordering::AcqRel);
        self.worker
            .take()
            .expect("take has one worker")
            .join()
            .map_err(|_| io::Error::other("take writer panicked"))??
            .ok_or_else(|| io::Error::other("take abandoned"))
    }
}

impl Drop for TakeWriter {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.shared.state.fetch_or(ABANDON, Ordering::Release);
            let _ = worker.join();
        }
    }
}

/// Recover abandoned takes and report malformed staging entries individually.
/// Live writers are skipped. Work is linear in directory entries, event
/// records and recovered WAV bytes (hashing). Partial final PCM frames are
/// truncated. Call off the audio thread.
pub fn salvage(directory: impl AsRef<Path>) -> io::Result<SalvageReport> {
    disk::salvage(directory.as_ref())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backed_up_ring_drops_whole_blocks() {
        let (producer, mut consumer) = RingBuffer::new(4);
        let shared = Arc::new(Shared {
            state: AtomicU8::new(0),
            position: AtomicU64::new(10),
        });
        let mut input = TakeInput {
            producer,
            shared,
            channels: 1,
        };
        assert_eq!(input.push(&[0.25; 3]), PushStatus::Accepted);
        assert_eq!(input.push(&[1.0; 2]), PushStatus::Dropped);
        assert_eq!(input.push(&[0.125]), PushStatus::Accepted);
        assert_eq!(input.xrun(7), EventStatus::Full);
        for position in [10, 11, 12, 15] {
            assert!(
                matches!(consumer.pop(), Ok(Entry::Frame { position: p, .. }) if p == position)
            );
        }
        assert!(consumer.pop().is_err());
        assert_eq!(input.push(&[0.5]), PushStatus::Accepted);
        assert!(matches!(
            consumer.pop(),
            Ok(Entry::Frame { position: 16, .. })
        ));
    }
}
