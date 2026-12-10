//! Mono and stereo audio meters with allocation-free processing and atomic readout.

mod bus;
mod snapshot;
mod true_peak;

use std::sync::Arc;

use ebur128::{EbuR128, Mode};
use snapshot::Snapshot;
use true_peak::TruePeak;

pub use bus::{MeterBus, MeterConsumer, MeterFrame, MeterProducer, MeterUpdate};
pub use snapshot::MeterReader;

/// All frame counts are per channel.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub sample_rate: u32,
    pub channels: usize,
    pub max_block_frames: usize,
    pub rms_window_frames: usize,
    pub peak_hold_frames: u32,
    pub peak_release_db_per_second: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeterError {
    InvalidConfig,
    InvalidBlock,
    NonFiniteSample,
    Loudness(ebur128::Error),
}

impl std::fmt::Display for MeterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidConfig => f.write_str("invalid meter configuration"),
            Self::InvalidBlock => f.write_str("block is misaligned or exceeds the configured size"),
            Self::NonFiniteSample => f.write_str("block contains a nonfinite sample"),
            Self::Loudness(error) => write!(f, "EBU loudness meter: {error}"),
        }
    }
}

impl std::error::Error for MeterError {}

/// Linear amplitudes relative to full scale. Clips count samples with magnitude >= 1.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct ChannelReading {
    pub sample_peak: f64,
    pub rms: f64,
    pub clip_count: u64,
    pub true_peak: f64,
}

/// The second channel is zeroed for mono. Unavailable or silent loudness is -infinity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub channel_count: usize,
    pub channels: [ChannelReading; 2],
    pub momentary_lufs: f64,
    pub short_term_lufs: f64,
    pub integrated_lufs: f64,
}

#[derive(Debug, Default)]
struct Channel {
    reading: ChannelReading,
    rms_energy: f64,
    hold_remaining: u32,
    true_peak: TruePeak,
}

impl Channel {
    fn push(&mut self, sample: f64, hold: u32, release: f64, previous_square: &mut f64) {
        let level = sample.abs();
        if level >= self.reading.sample_peak {
            self.reading.sample_peak = level;
            self.hold_remaining = hold;
        } else if self.hold_remaining > 0 {
            self.hold_remaining -= 1;
        } else {
            self.reading.sample_peak = level.max(self.reading.sample_peak * release);
        }
        if level >= 1.0 {
            self.reading.clip_count = self.reading.clip_count.saturating_add(1);
        }
        let square = sample * sample;
        self.rms_energy += square - *previous_square;
        *previous_square = square;
        self.true_peak.push(sample);
    }
}

/// Single audio-thread writer. Construct, finish and drop it off the audio thread.
#[derive(Debug)]
pub struct Meter {
    config: Config,
    release: f64,
    channels: [Channel; 2],
    rms_ring: Vec<[f64; 2]>,
    rms_cursor: usize,
    rms_count: usize,
    ebu: EbuR128,
    frames_until_update: usize,
    completed_intervals: usize,
    reading: Reading,
    snapshot: Arc<Snapshot>,
}

impl Meter {
    /// Preallocate state for 44.1, 48 or 96 kHz mono or stereo.
    pub fn new(config: Config) -> Result<(Self, MeterReader), MeterError> {
        if !matches!(config.sample_rate, 44_100 | 48_000 | 96_000)
            || !matches!(config.channels, 1 | 2)
            || config.max_block_frames == 0
            || config.rms_window_frames == 0
            || !config.peak_release_db_per_second.is_finite()
            || config.peak_release_db_per_second <= 0.0
        {
            return Err(MeterError::InvalidConfig);
        }
        let mut rms_ring = Vec::new();
        rms_ring
            .try_reserve_exact(config.rms_window_frames)
            .map_err(|_| MeterError::InvalidConfig)?;
        rms_ring.resize(config.rms_window_frames, [0.0; 2]);
        let ebu = EbuR128::new(
            config.channels as u32,
            config.sample_rate,
            Mode::S | Mode::I | Mode::HISTOGRAM,
        )
        .map_err(MeterError::Loudness)?;
        let snapshot = Arc::new(Snapshot::new(config.channels));
        let reader = MeterReader(Arc::clone(&snapshot));
        Ok((
            Self {
                config,
                release: 10_f64.powf(
                    -config.peak_release_db_per_second / (20.0 * f64::from(config.sample_rate)),
                ),
                channels: Default::default(),
                rms_ring,
                rms_cursor: 0,
                rms_count: 0,
                ebu,
                frames_until_update: config.sample_rate as usize / 10,
                completed_intervals: 0,
                reading: Reading {
                    channel_count: config.channels,
                    channels: Default::default(),
                    momentary_lufs: f64::NEG_INFINITY,
                    short_term_lufs: f64::NEG_INFINITY,
                    integrated_lufs: f64::NEG_INFINITY,
                },
                snapshot,
            },
            reader,
        ))
    }

    /// Process one interleaved block and publish a snapshot. No allocation,
    /// locking or syscalls. Invalid blocks leave the meter untouched.
    ///
    /// O(frames × channels) sample work with fixed-size FIRs, plus
    /// O((3 × sample_rate × channels + 1000) × updates) for loudness queries.
    /// Updates occur every 100 ms. History is a fixed-size histogram.
    pub fn process(&mut self, samples: &[f32]) -> Result<(), MeterError> {
        let channels = self.config.channels;
        if !samples.len().is_multiple_of(channels)
            || samples.len() / channels > self.config.max_block_frames
        {
            return Err(MeterError::InvalidBlock);
        }
        if samples.iter().any(|sample| !sample.is_finite()) {
            return Err(MeterError::NonFiniteSample);
        }

        for frame in samples.chunks_exact(channels) {
            let previous = &mut self.rms_ring[self.rms_cursor];
            for ((meter, &sample), square) in self.channels.iter_mut().zip(frame).zip(previous) {
                meter.push(
                    f64::from(sample),
                    self.config.peak_hold_frames,
                    self.release,
                    square,
                );
            }
            self.rms_cursor = (self.rms_cursor + 1) % self.rms_ring.len();
        }
        self.rms_count = self
            .rms_count
            .saturating_add(samples.len() / channels)
            .min(self.rms_ring.len());
        self.update_loudness(samples)?;
        self.publish();
        Ok(())
    }

    fn update_loudness(&mut self, mut samples: &[f32]) -> Result<(), MeterError> {
        let channels = self.config.channels;
        while !samples.is_empty() {
            let frames = (samples.len() / channels).min(self.frames_until_update);
            let (interval, rest) = samples.split_at(frames * channels);
            self.ebu
                .add_frames_f32(interval)
                .map_err(MeterError::Loudness)?;
            samples = rest;
            self.frames_until_update -= frames;
            if self.frames_until_update == 0 {
                self.frames_until_update = self.config.sample_rate as usize / 10;
                self.completed_intervals = (self.completed_intervals + 1).min(30);
                if self.completed_intervals >= 4 {
                    self.reading.momentary_lufs = self
                        .ebu
                        .loudness_momentary()
                        .map_err(MeterError::Loudness)?;
                    self.reading.integrated_lufs =
                        self.ebu.loudness_global().map_err(MeterError::Loudness)?;
                }
                if self.completed_intervals == 30 {
                    self.reading.short_term_lufs = self
                        .ebu
                        .loudness_shortterm()
                        .map_err(MeterError::Loudness)?;
                }
            }
        }
        Ok(())
    }

    fn publish(&mut self) {
        for (reading, channel) in self.reading.channels.iter_mut().zip(&self.channels) {
            *reading = channel.reading;
            if self.rms_count > 0 {
                reading.rms = (channel.rms_energy.max(0.0) / self.rms_count as f64).sqrt();
            }
            reading.true_peak = channel.true_peak.peak();
        }
        self.snapshot.publish(self.reading);
    }

    /// Flush the true-peak FIR tail for an offline export and return the final
    /// reading at the last input sample. The FIR flush adds no silence to the
    /// RMS or loudness windows, and integrated gating keeps its 100 ms cadence.
    pub fn finish(mut self) -> Reading {
        if self.completed_intervals >= 4 {
            self.reading.momentary_lufs = self
                .ebu
                .loudness_momentary()
                .expect("momentary mode is enabled");
        }
        if self.completed_intervals >= 30 {
            self.reading.short_term_lufs = self
                .ebu
                .loudness_shortterm()
                .expect("short-term mode is enabled");
        }
        for channel in &mut self.channels[..self.config.channels] {
            channel.true_peak.finish();
        }
        self.publish();
        self.reading
    }
}
