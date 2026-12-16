//! Offline render comparison in the reference file's sample coordinates.

use std::{fs::File, io, path::Path};

use rustix::fs::{Mode, OFlags, open};
use serde::Serialize;
use xyn_media::{AudioInfo, decode_file_from, resample_pcm};

const MAX_PCM_SAMPLES: usize = 64 * 1024 * 1024;
pub const MAX_OFFSET_FRAMES: u32 = 8192;
const ANCHOR_FRAMES: usize = 4096;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    BitExact,
    #[default]
    Float,
    Resampled,
}

impl Profile {
    fn limits(self) -> (f64, f64) {
        match self {
            Self::BitExact => (0.0, 0.0),
            Self::Float => (1e-5, 1e-6),
            Self::Resampled => (2e-3, 2e-4),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub profile: Profile,
    pub max_offset_frames: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            profile: Profile::Float,
            max_offset_frames: 1024,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Difference {
    /// The reference timeline, which can be negative for candidate lead-in.
    pub reference_frame: i64,
    pub channel: usize,
    pub reference: f32,
    pub candidate: f32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub schema_version: u32,
    pub profile: Profile,
    pub sample_rate: u32,
    pub candidate_sample_rate: u32,
    pub channels: usize,
    pub reference_frames: usize,
    pub candidate_frames: usize,
    pub candidate_frames_at_reference_rate: usize,
    pub max_offset_frames: u32,
    /// Positive means the candidate is late. Compare r[n] with c[n + offset].
    pub offset_frames: i64,
    /// Absolute normalized correlation on the chosen reference window.
    pub alignment_score: Option<f64>,
    pub compared_frames: usize,
    /// Exact decoded PCM bits, with identical unaligned geometry.
    pub bit_exact: bool,
    pub aligned_bit_exact: bool,
    pub peak_tolerance: f64,
    pub rms_tolerance: f64,
    pub peak_difference: f64,
    pub rms_difference: f64,
    /// Residual RMS relative to reference RMS in dB. Perfect null and silent
    /// reference have no finite value and are represented as JSON null.
    pub null_depth_db: Option<f64>,
    pub first_frame_over_tolerance: Option<Difference>,
    pub within_tolerance: bool,
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Media(xyn_media::Error),
    InvalidOptions,
    InvalidGeometry,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Media(e) => e.fmt(f),
            Self::InvalidOptions => write!(
                f,
                "alignment window must be at most {MAX_OFFSET_FRAMES} frames"
            ),
            Self::InvalidGeometry => f.write_str(
                "inputs need matching channel counts and rates (resampled permits rate conversion)",
            ),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
impl From<xyn_media::Error> for Error {
    fn from(value: xyn_media::Error) -> Self {
        Self::Media(value)
    }
}

fn append(samples: &mut Vec<f32>, block: &[f32]) -> io::Result<()> {
    if block.len() > MAX_PCM_SAMPLES - samples.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "input exceeds the 256 MiB decoded PCM limit",
        ));
    }
    samples.try_reserve(block.len())?;
    samples.extend_from_slice(block);
    Ok(())
}

fn load(path: &Path) -> Result<(AudioInfo, Vec<f32>), Error> {
    let file = File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)?,
    );
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "comparison input must be a regular file",
        )
        .into());
    }
    let mut pcm = Vec::new();
    let info = decode_file_from(file, |_, block| append(&mut pcm, block))?;
    Ok((info, pcm))
}

/// Compare decoded audio, aligning the candidate on a bounded integer-frame
/// search. O(decoded samples + window × min(4096, reference frames) × channels),
/// plus optional candidate resampling. O(decoded samples) working storage.
/// Alignment can identify an inversion but comparison never flips or scales PCM.
pub fn compare_files(
    reference: impl AsRef<Path>,
    candidate: impl AsRef<Path>,
    options: Options,
) -> Result<Report, Error> {
    if options.max_offset_frames > MAX_OFFSET_FRAMES {
        return Err(Error::InvalidOptions);
    }
    let (a_info, a) = load(reference.as_ref())?;
    let (b_info, mut b) = load(candidate.as_ref())?;
    let channels = a_info.spec.channels;
    let rate = a_info.spec.sample_rate;
    let b_rate = b_info.spec.sample_rate;
    if b_info.spec.channels != channels
        || (rate != b_rate && options.profile != Profile::Resampled)
        || a.is_empty()
        || b.is_empty()
    {
        return Err(Error::InvalidGeometry);
    }
    let candidate_frames = b.len() / channels;
    let bit_exact = rate == b_rate
        && a.len() == b.len()
        && a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits());
    if b_rate != rate {
        let mut converted = Vec::new();
        resample_pcm(
            channels,
            b_rate,
            rate,
            |push| push(&b),
            |block| append(&mut converted, block),
        )?;
        if converted.is_empty() || converted.iter().any(|sample| !sample.is_finite()) {
            return Err(Error::InvalidGeometry);
        }
        b = converted;
    }
    let a = Pcm {
        samples: &a,
        channels,
    };
    let b = Pcm {
        samples: &b,
        channels,
    };
    let (offset, score) = if bit_exact {
        (0, (energy(a.samples) > 0.0).then_some(1.0))
    } else {
        align(a, b, options.max_offset_frames)
    };
    let (peak_limit, rms_limit) = options.profile.limits();
    let residual = residual(
        a,
        b,
        offset,
        peak_limit,
        options.profile == Profile::BitExact,
    );
    Ok(Report {
        schema_version: 1,
        profile: options.profile,
        sample_rate: rate,
        candidate_sample_rate: b_rate,
        channels,
        reference_frames: a.frames(),
        candidate_frames,
        candidate_frames_at_reference_rate: b.frames(),
        max_offset_frames: options.max_offset_frames,
        offset_frames: offset,
        alignment_score: score,
        compared_frames: residual.frames,
        bit_exact,
        aligned_bit_exact: residual.exact,
        peak_tolerance: peak_limit,
        rms_tolerance: rms_limit,
        peak_difference: residual.peak,
        rms_difference: residual.rms,
        null_depth_db: residual.null_depth_db,
        first_frame_over_tolerance: residual.first,
        within_tolerance: residual.first.is_none() && residual.rms <= rms_limit,
    })
}

#[derive(Clone, Copy)]
struct Pcm<'a> {
    samples: &'a [f32],
    channels: usize,
}

impl Pcm<'_> {
    fn frames(self) -> usize {
        self.samples.len() / self.channels
    }

    fn sample(self, frame: i64, channel: usize) -> f32 {
        if frame < 0 || frame >= self.frames() as i64 {
            0.0
        } else {
            self.samples[frame as usize * self.channels + channel]
        }
    }
}

fn energy(samples: &[f32]) -> f64 {
    samples
        .iter()
        .map(|&sample| f64::from(sample).powi(2))
        .sum()
}

fn align(reference: Pcm<'_>, candidate: Pcm<'_>, bound: u32) -> (i64, Option<f64>) {
    let width = reference.frames().min(ANCHOR_FRAMES);
    let anchor_bytes = width * reference.channels;
    let mut anchor_start = 0;
    let mut best_energy = 0.0;
    for start in (0..reference.frames()).step_by(width) {
        let frame = start.min(reference.frames() - width);
        let offset = frame * reference.channels;
        let current = energy(&reference.samples[offset..offset + anchor_bytes]);
        if current > best_energy {
            best_energy = current;
            anchor_start = frame;
        }
    }
    if best_energy == 0.0 {
        return (0, None);
    }

    // Start at zero and visit offsets by absolute distance. An exact or
    // numerically tied correlation keeps the smaller displacement.
    let mut best = (0, None::<f64>);
    let offsets = std::iter::once(0).chain((1..=i64::from(bound)).flat_map(|d| [d, -d]));
    for shift in offsets {
        let mut dot = 0.0;
        let mut other_energy = 0.0;
        for frame in anchor_start..anchor_start + width {
            for channel in 0..reference.channels {
                let x = f64::from(reference.sample(frame as i64, channel));
                let y = f64::from(candidate.sample(frame as i64 + shift, channel));
                dot += x * y;
                other_energy += y * y;
            }
        }
        if other_energy > 0.0 {
            let score = (dot.abs() / (best_energy * other_energy).sqrt()).min(1.0);
            if best.1.is_none_or(|prior| score > prior + 1e-12) {
                best = (shift, Some(score));
            }
            if best.1 == Some(1.0) {
                break;
            }
        }
    }
    best
}

struct Residual {
    frames: usize,
    exact: bool,
    peak: f64,
    rms: f64,
    null_depth_db: Option<f64>,
    first: Option<Difference>,
}

fn residual(a: Pcm<'_>, b: Pcm<'_>, offset: i64, peak_limit: f64, strict: bool) -> Residual {
    let start = 0.min(-offset);
    let end = (a.frames() as i64).max(b.frames() as i64 - offset);
    let frames = (end - start) as usize;
    let mut exact = true;
    let mut first = None;
    let mut peak: f64 = 0.0;
    let mut diff_energy = 0.0;
    let mut ref_energy = 0.0;
    for frame in start..end {
        for channel in 0..a.channels {
            let x = a.sample(frame, channel);
            let y = b.sample(frame + offset, channel);
            let equal = x.to_bits() == y.to_bits();
            exact &= equal;
            let diff = (f64::from(x) - f64::from(y)).abs();
            peak = peak.max(diff);
            diff_energy += diff * diff;
            ref_energy += f64::from(x).powi(2);
            if first.is_none() && (diff > peak_limit || (strict && !equal)) {
                first = Some(Difference {
                    reference_frame: frame,
                    channel,
                    reference: x,
                    candidate: y,
                });
            }
        }
    }
    Residual {
        frames,
        exact,
        first,
        peak,
        rms: (diff_energy / (frames * a.channels) as f64).sqrt(),
        null_depth_db: (diff_energy > 0.0 && ref_energy > 0.0)
            .then(|| 10.0 * (diff_energy / ref_energy).log10()),
    }
}
