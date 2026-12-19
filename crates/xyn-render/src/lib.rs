//! Sample-accurate, deterministic stereo rendering from a self-contained plan.

pub mod compare;
mod graph;
mod instrument;
mod processor;
mod timeline;

use std::{collections::BTreeMap, fmt, sync::Arc};

pub use instrument::{Instrument, MidiEvent};
pub use processor::{Delay, Gain, Polarity, Processor};
pub use xyn_midi_sched::{Meter as TempoMeter, TempoPoint};

/// One stereo frame in left, right order, in linear floating-point units.
pub type Frame = [f32; 2];

/// Decoded audio at the plan sample rate. Interleaved mono or stereo.
#[derive(Debug, Clone)]
pub struct Source {
    pub channels: usize,
    pub samples: Arc<[f32]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FadeCurve {
    Linear,
    EqualPower,
    Exponential,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fade {
    pub frames: usize,
    pub curve: FadeCurve,
}

#[derive(Debug, Clone)]
pub struct Clip {
    pub source: String,
    pub source_offset: usize,
    pub timeline_start: usize,
    pub length: usize,
    pub gain: f32,
    pub fade_in: Option<Fade>,
    pub fade_out: Option<Fade>,
}

impl Clip {
    pub fn new(source: impl Into<String>, timeline_start: usize, length: usize) -> Self {
        Self {
            source: source.into(),
            source_offset: 0,
            timeline_start,
            length,
            gain: 1.0,
            fade_in: None,
            fade_out: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub frame: usize,
    pub value: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tap {
    /// After inserts, before fader and pan.
    PreFader,
    /// After inserts, fader and pan.
    PostFader,
}

#[derive(Debug, Clone)]
pub struct Send {
    pub target: String,
    pub tap: Tap,
    pub gain: f32,
}

#[derive(Debug)]
pub struct Track {
    pub id: String,
    pub clips: Vec<Clip>,
    /// Main post-fader route. A non-master track with no explicit route goes to master.
    pub output: Option<String>,
    pub sends: Vec<Send>,
    pub gain: f32,
    /// Stereo pan or balance in [-1, 1]. None passes both channels at unity.
    pub pan: Option<f32>,
    pub gain_automation: Vec<Point>,
    pub pan_automation: Vec<Point>,
    pub mute: bool,
    pub solo: bool,
    /// Strip input stage, applied in this order before the inserts: invert both
    /// channels, swap left and right, then scale the side signal `(L - R) / 2`
    /// by `1 - stereo_separation`. Separation is in [-1, 1]: 1 is mono, 0 leaves
    /// the image as it is, -1 doubles the side. The live engine (patched Maolan)
    /// applies the same matrix.
    pub phase_invert: bool,
    pub swap_lr: bool,
    pub stereo_separation: f32,
    pub inserts: Vec<Box<dyn Processor>>,
}

impl Track {
    pub fn audio(id: impl Into<String>) -> Self {
        Self {
            pan: Some(0.0),
            ..Self::bus(id)
        }
    }

    pub fn bus(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            clips: Vec::new(),
            output: None,
            sends: Vec::new(),
            gain: 1.0,
            pan: None,
            gain_automation: Vec::new(),
            pan_automation: Vec::new(),
            mute: false,
            solo: false,
            phase_invert: false,
            swap_lr: false,
            stereo_separation: 0.0,
            inserts: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PanLaw {
    /// Centre gain in dB per channel, relative to the unity endpoints.
    pub centre_db: f32,
}

impl Default for PanLaw {
    fn default() -> Self {
        Self {
            centre_db: -std::f32::consts::LOG10_2 * 10.0,
        }
    }
}

#[derive(Debug)]
pub struct RenderPlan {
    pub sample_rate: u32,
    pub length_frames: usize,
    pub block_size: usize,
    pub pan_law: PanLaw,
    pub sources: BTreeMap<String, Source>,
    pub tracks: Vec<Track>,
    pub instruments: BTreeMap<String, Instrument>,
    pub tempo_map: Vec<TempoPoint>,
    pub master: Track,
}

impl RenderPlan {
    pub fn new(sample_rate: u32, length_frames: usize, block_size: usize) -> Self {
        Self {
            sample_rate,
            length_frames,
            block_size,
            pan_law: PanLaw::default(),
            sources: BTreeMap::new(),
            tracks: Vec::new(),
            instruments: BTreeMap::new(),
            tempo_map: vec![TempoPoint {
                tick: 0,
                micros_per_quarter: 500_000,
                meter: TempoMeter {
                    numerator: 4,
                    denominator: 4,
                },
            }],
            master: Track::bus("master"),
        }
    }

    /// Validate and preallocate render state. Time is O(S + U + N log(N + 1) +
    /// E log(N + 1) + C log(U + 1) + sum(Ct log(Ct + 1)) + A + P + D + B),
    /// where S is source samples, U sources, N nodes, E routes, C clips, Ct clips on
    /// a track, A automation points, P inserts, D total delay storage, and
    /// B block size. Custom processor setup costs are additional.
    pub fn prepare(self) -> Result<Renderer, Error> {
        graph::prepare(self, &[])
    }

    /// Prepare selected tracks' post-fader taps with master latency,
    /// linear inserts and fader applied. Setup adds O(stems × (block
    /// size + master inserts + compensated delay storage)).
    pub fn prepare_stems(self, tracks: &[String]) -> Result<Renderer, Error> {
        graph::prepare(self, tracks)
    }
}

#[derive(Debug)]
pub struct Renderer {
    sample_rate: u32,
    length_frames: usize,
    programme_frames: usize,
    position: usize,
    program_end: usize,
    last_block: usize,
    master: usize,
    latency: usize,
    order: Vec<usize>,
    nodes: Vec<graph::Node>,
    taps: Vec<graph::Taps>,
    block: Vec<Frame>,
    stems: Vec<graph::Stem>,
}

impl Renderer {
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn length_frames(&self) -> usize {
        self.length_frames
    }

    /// Number of samples of compensated latency, including the master inserts.
    pub fn latency_samples(&self) -> usize {
        self.latency
    }

    /// Configure a tail before rendering. End uses the same frame coordinates
    /// as the original mix, including initial compensated latency. Local
    /// inputs stop at the corresponding programme boundary. Existing insert
    /// state and PDC continue to run for up to max_tail frames.
    pub fn extend_with_silence(&mut self, end: usize, max_tail: usize) -> Result<(), Error> {
        if self.position != 0 || end > self.programme_frames {
            return Err(Error::InvalidPlan("invalid tail extent"));
        }
        self.length_frames = end
            .checked_add(max_tail)
            .ok_or(Error::InvalidPlan("tail length overflows"))?;
        self.program_end = end.saturating_sub(self.latency);
        Ok(())
    }

    /// Last master block, without advancing the renderer.
    pub fn current_block(&self) -> &[Frame] {
        &self.block[..self.last_block]
    }

    /// Aligned stem block in the order passed to prepare_stems.
    pub fn stem_block(&self, stem: usize) -> Option<&[Frame]> {
        Some(&self.stems.get(stem)?.block[..self.last_block])
    }

    /// Return the next block, or an empty slice at end. The configured render
    /// length includes latency. Work is O(F * (N + E + P) + K + A), where F is
    /// returned frames, K counts active-clip visits and starts in this block,
    /// and A counts automation breakpoints passed. Custom DSP costs are additional.
    /// Uses only prepared storage. There is no allocation, I/O or locking.
    pub fn next_block(&mut self) -> &[Frame] {
        let count = self.block.len().min(self.length_frames - self.position);
        for (offset, sample) in self.block[..count].iter_mut().enumerate() {
            let frame = self.position + offset;
            for &node in &self.order {
                self.taps[node] =
                    self.nodes[node].process(frame, frame < self.program_end, &self.taps);
            }
            let master = self.taps[self.master];
            *sample = master.post;
            for stem in &mut self.stems {
                stem.capture(offset, &self.taps, master);
            }
        }
        self.position += count;
        self.last_block = count;
        &self.block[..count]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidPlan(&'static str),
    DuplicateTrack(String),
    InvalidSource {
        id: String,
        reason: &'static str,
    },
    InvalidTrack {
        id: String,
        reason: &'static str,
    },
    InvalidClip {
        track: String,
        source: String,
        reason: &'static str,
    },
    InvalidInstrument {
        id: String,
        reason: String,
    },
    MissingTrack {
        from: String,
        target: String,
    },
    Cycle(Vec<String>),
    LatencyOverflow(String),
    Allocation(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPlan(reason) => f.write_str(reason),
            Self::DuplicateTrack(id) => write!(f, "duplicate track {id}"),
            Self::InvalidSource { id, reason } => write!(f, "source {id}: {reason}"),
            Self::InvalidTrack { id, reason } => write!(f, "track {id}: {reason}"),
            Self::InvalidClip {
                track,
                source,
                reason,
            } => write!(f, "clip from {source} on {track}: {reason}"),
            Self::InvalidInstrument { id, reason } => write!(f, "instrument {id}: {reason}"),
            Self::MissingTrack { from, target } => {
                write!(f, "route from {from} references missing track {target}")
            }
            Self::Cycle(path) => write!(f, "routing cycle: {}", path.join(" -> ")),
            Self::LatencyOverflow(id) => write!(f, "latency overflows on track {id}"),
            Self::Allocation(reason) => write!(f, "cannot allocate {reason}"),
        }
    }
}

impl std::error::Error for Error {}

fn add(sum: &mut Frame, input: Frame, gain: f32) {
    sum[0] += input[0] * gain;
    sum[1] += input[1] * gain;
}

fn valid_gain(value: f32) -> bool {
    value.is_finite() && value >= 0.0
}
