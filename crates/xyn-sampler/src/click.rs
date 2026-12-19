//! Generated beat and downbeat tones for the monitor path.

use std::{error::Error, fmt};

use xyn_midi_sched::{Meter, PPQ, TempoMap, TempoPoint};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarTempo {
    /// Zero-based arrangement bar. The first entry must start at zero.
    pub bar: u64,
    pub beats_per_bar: u8,
    /// Number of metronome beats per minute.
    pub bpm: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Playback { bar: u64 },
    Record { bar: u64, count_in_bars: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub sample_rate: u32,
    /// Peak linear amplitude of a downbeat, in [0, 1].
    pub level: f32,
    pub start: Start,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickError {
    InvalidConfig,
    InvalidTempo,
    TimelineOverflow,
}

impl fmt::Display for ClickError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidConfig => "expected a positive sample rate and click level in [0, 1]",
            Self::InvalidTempo => "expected an ordered bar tempo map starting at bar zero",
            Self::TimelineOverflow => "metronome timeline exceeds the tick or frame range",
        };
        f.write_str(message)
    }
}

impl Error for ClickError {}

#[derive(Debug)]
struct Section {
    bar: u64,
    tick: u64,
    beats: u8,
}

#[derive(Debug)]
struct Schedule {
    sections: Vec<Section>,
    tempo: TempoMap,
}

impl Schedule {
    fn new(sample_rate: u32, points: &[BarTempo], prefix: u64) -> Result<Self, ClickError> {
        if points.first().is_none_or(|point| point.bar != 0)
            || points.windows(2).any(|pair| pair[0].bar >= pair[1].bar)
        {
            return Err(ClickError::InvalidTempo);
        }
        let mut tempo = Vec::with_capacity(points.len());
        let mut sections: Vec<Section> = Vec::with_capacity(points.len());
        for point in points {
            let micros = (60_000_000.0 / point.bpm).round();
            if !point.bpm.is_finite()
                || !(1.0..=f64::from(u32::MAX)).contains(&micros)
                || u64::from(micros as u32) * u64::from(sample_rate) < 1_000_000
                || point.beats_per_bar == 0
            {
                return Err(ClickError::InvalidTempo);
            }

            // Extend the initial tempo/meter backwards when the count-in
            // starts before arrangement bar zero. All later changes shift.
            let (bar, tick) = if let Some(prior) = sections.last() {
                let bar = point
                    .bar
                    .checked_add(prefix)
                    .ok_or(ClickError::TimelineOverflow)?;
                (bar, tick_at(prior, bar)?)
            } else {
                (0, 0)
            };
            sections.push(Section {
                bar,
                tick,
                beats: point.beats_per_bar,
            });
            tempo.push(TempoPoint {
                tick,
                micros_per_quarter: micros as u32,
                meter: Meter {
                    numerator: point.beats_per_bar,
                    denominator: 4,
                },
            });
        }
        Ok(Self {
            sections,
            tempo: TempoMap::new(sample_rate, tempo).map_err(|_| ClickError::InvalidTempo)?,
        })
    }

    fn bar(&self, bar: u64) -> Result<(usize, u64), ClickError> {
        let section = self.sections.partition_point(|section| section.bar <= bar) - 1;
        Ok((section, tick_at(&self.sections[section], bar)?))
    }

    fn frame(&self, tick: u64) -> Result<u64, ClickError> {
        self.tempo
            .frame_at(tick)
            .map_err(|_| ClickError::TimelineOverflow)
    }
}

fn tick_at(section: &Section, bar: u64) -> Result<u64, ClickError> {
    (bar - section.bar)
        .checked_mul(u64::from(section.beats) * u64::from(PPQ))
        .and_then(|offset| section.tick.checked_add(offset))
        .ok_or(ClickError::TimelineOverflow)
}

#[derive(Debug)]
struct Beat {
    section: usize,
    tick: u64,
    in_bar: u8,
    frame: u64,
}

impl Beat {
    fn next(&self, schedule: &Schedule, origin: u64) -> Option<Self> {
        let tick = self.tick.checked_add(u64::from(PPQ))?;
        let frame = schedule.frame(tick).ok()?.checked_sub(origin)?;
        let mut section = self.section;
        let in_bar = (self.in_bar + 1) % schedule.sections[section].beats;
        if schedule
            .sections
            .get(section + 1)
            .is_some_and(|entry| entry.tick == tick)
        {
            section += 1;
        }
        Some(Self {
            section,
            tick,
            in_bar,
            frame,
        })
    }
}

/// An independent monitor-only source. Route its output to monitoring.
/// The arrangement renderer does not consume this source by default.
#[derive(Debug)]
pub struct Metronome {
    schedule: Schedule,
    origin: u64,
    position: u64,
    next: Option<Beat>,
    record_frame: Option<u64>,
    record_reported: bool,
    voice: ClickVoice,
}

impl Metronome {
    /// Prepare and allocate off the audio thread. O(tempo changes + click
    /// samples) storage and time. The duration of the arrangement and
    /// count-in do not determine memory use.
    pub fn new(config: Config, points: &[BarTempo]) -> Result<Self, ClickError> {
        let voice = ClickVoice::new(config.sample_rate, config.level)?;
        let (start_bar, prefix, record_bar) = match config.start {
            Start::Playback { bar } => (bar, 0, None),
            Start::Record { bar, count_in_bars } => (
                bar.saturating_sub(count_in_bars),
                count_in_bars.saturating_sub(bar),
                Some(bar.max(count_in_bars)),
            ),
        };
        let schedule = Schedule::new(config.sample_rate, points, prefix)?;
        let (section, tick) = schedule.bar(start_bar)?;
        let origin = schedule.frame(tick)?;
        let record_frame = record_bar
            .map(|bar| {
                let (_, tick) = schedule.bar(bar)?;
                Ok(schedule.frame(tick)? - origin)
            })
            .transpose()?;
        Ok(Self {
            schedule,
            origin,
            position: 0,
            record_frame,
            record_reported: false,
            voice,
            next: Some(Beat {
                section,
                tick,
                in_bar: 0,
                frame: 0,
            }),
        })
    }

    /// Recording boundary in frames from the first monitor sample, or None
    /// for playback. The host uses this to start the take at the boundary.
    pub fn record_start_frame(&self) -> Option<u64> {
        self.record_frame
    }

    /// Overwrite the stereo monitor block. If this block contains the
    /// record start, return its zero-based offset exactly once. Empty
    /// blocks consume no frames. The click continues after the boundary.
    ///
    /// O(frames + beats × log(tempo changes + 1)) time and O(1) extra
    /// space. No allocation, locks or syscalls. Reclaim on a control thread.
    pub fn process(&mut self, monitor: &mut [[f32; 2]]) -> Option<usize> {
        let record = self
            .record_frame
            .and_then(|at| at.checked_sub(self.position))
            .and_then(|offset| usize::try_from(offset).ok())
            .filter(|&offset| !self.record_reported && offset < monitor.len());
        self.record_reported |= record.is_some();
        for frame in monitor {
            if let Some(beat) = &self.next
                && beat.frame == self.position
            {
                self.voice.trigger(beat.in_bar == 0);
                self.next = beat.next(&self.schedule, self.origin);
            }
            *frame = [self.voice.next_sample(); 2];
            self.position = self.position.saturating_add(1);
        }
        record
    }
}

/// Precomputed beat and downbeat sounds, independent of the transport grid.
#[derive(Debug)]
pub struct ClickVoice {
    sounds: [Box<[f32]>; 2],
    active: usize,
    played: usize,
}

impl ClickVoice {
    /// Allocate and synthesize both tones on the control thread.
    pub fn new(sample_rate: u32, level: f32) -> Result<Self, ClickError> {
        if sample_rate == 0 || !(0.0..=1.0).contains(&level) {
            return Err(ClickError::InvalidConfig);
        }
        let sounds = [
            tone(sample_rate, 880.0, 0.5 * level),
            tone(sample_rate, 1760.0, level),
        ];
        Ok(Self {
            played: sounds[0].len(),
            active: 0,
            sounds,
        })
    }

    pub fn trigger(&mut self, accent: bool) {
        self.active = usize::from(accent);
        self.played = 0;
    }

    pub fn reset(&mut self) {
        self.played = self.sounds[self.active].len();
    }

    pub fn next_sample(&mut self) -> f32 {
        let Some(&value) = self.sounds[self.active].get(self.played) else {
            return 0.0;
        };
        self.played += 1;
        value
    }
}

fn tone(rate: u32, frequency: f64, peak: f32) -> Box<[f32]> {
    let length = rate.div_ceil(100) as usize;
    let phase = std::f64::consts::TAU * (frequency / f64::from(rate)).min(0.45);
    (0..length)
        .map(|sample| {
            let position = sample as f64 / length as f64;
            let envelope = (1.0 - position).powi(3);
            (f64::from(peak) * envelope * (phase * sample as f64).cos()) as f32
        })
        .collect()
}
