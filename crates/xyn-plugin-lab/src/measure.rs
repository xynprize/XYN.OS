//! Fixture-based Plugin Lab measurements. This module never loads a plugin.

use std::fmt::Write as _;

use crate::BuildHash;
use serde::Serialize;

const MAX_CORRELATION_WORK: usize = 16 * 1024 * 1024;
/// Relative tolerance for dot products indistinguishable at fixture precision.
const CORRELATION_TIE_EPSILON: f64 = 1e-6;
/// A fit explaining less than one trillionth of the capture energy has no match.
const MIN_CORRELATION_CONFIDENCE: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureKind {
    Impulse,
    /// A custom aperiodic timing fixture.
    Other,
    /// Noise or another randomized timing fixture.
    Random,
    /// An aperiodic fixture for nonlinear testing.
    Nonlinear,
    Click,
    Sweep,
    /// A sine or other steady periodic tone.
    SteadyTone,
}

enum LatencyMethod {
    ImpulsePeak,
    Correlation,
    NotApplicable,
}

impl FixtureKind {
    /// Choose the latency method in O(1) from fixture metadata.
    fn latency_method(self) -> LatencyMethod {
        match self {
            Self::Impulse => LatencyMethod::ImpulsePeak,
            Self::Click | Self::Sweep | Self::Other | Self::Random | Self::Nonlinear => {
                LatencyMethod::Correlation
            }
            Self::SteadyTone => LatencyMethod::NotApplicable,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub fixture_hash: [u8; 32],
    pub build_hash: BuildHash,
    pub sample_rate_hz: u32,
    pub block_frames: u32,
    pub channels: usize,
    pub kind: FixtureKind,
    pub seed: Option<u64>,
    pub reported_latency_frames: u32,
    pub latency_tolerance_frames: u32,
    /// Inclusive upper bound in frames. For correlation, capture this many
    /// extra frames after the full fixture, feeding silence to the plugin.
    pub max_lag_frames: u32,
    pub input_end_frame: usize,
    pub tail_threshold: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Bypass<'a> {
    pub output: &'a [f32],
    /// Applied to the bypassed output before subtracting the input.
    pub gain_offset_db: f64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidGeometry,
    InvalidThreshold,
    NonDeterministicNull,
    InvalidBypass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "status", content = "frames")]
pub enum LatencyOutcome {
    Measured(u32),
    NotApplicable,
    NoMatch,
    InsufficientCaptureCoverage,
    WorkLimitExceeded,
    Inconclusive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LatencyPolarity {
    Normal,
    Inverted,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Latency {
    pub outcome: LatencyOutcome,
    /// Explanation when latency is not applicable to the fixture kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    pub measured_frames: Option<u32>,
    /// Polarity of a successful correlation fit, derived from its signed gain.
    pub polarity: Option<LatencyPolarity>,
    /// Absolute normalized dot product of a successful correlation fit, in [0, 1].
    pub confidence: Option<f64>,
    pub reported_frames: u32,
    pub tolerance_frames: u32,
    pub mismatch: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sanity {
    pub nan_samples: usize,
    pub infinite_samples: usize,
    pub first_nonfinite_sample: Option<usize>,
    pub dc_offset_per_channel: Vec<Option<f64>>,
    pub denormal_samples_after_input: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum Tail {
    Settled { frames: usize, seconds: f64 },
    Truncated { observed_frames: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum NullDb {
    NegativeInfinity,
    DbFs(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Null {
    pub residual_rms: f64,
    pub residual_dbfs: NullDb,
    pub gain_offset_db: f64,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub fixture_hash: [u8; 32],
    pub build_hash: BuildHash,
    pub sample_rate_hz: u32,
    pub block_frames: u32,
    pub channels: usize,
    pub seed: Option<u64>,
    pub latency: Latency,
    pub sanity: Sanity,
    pub tail: Tail,
    pub tail_threshold: f32,
    pub bypass: Option<Null>,
}

/// Off-thread only. Sanity, impulse latency, tail and bypass are O(samples).
/// Correlation fits a gain and delay over the entire capture. It needs the full
/// fixture plus `max_lag_frames` of output after the fixture. Steady tones skip
/// latency measurement. Bypass uses a separate output the same length as the input.
pub fn measure(
    input: &[f32],
    output: &[f32],
    settings: Settings,
    bypass: Option<Bypass<'_>>,
) -> Result<Report, Error> {
    let channels = settings.channels;
    if channels == 0
        || channels > 64
        || input.is_empty()
        || output.is_empty()
        || !input.len().is_multiple_of(channels)
        || !output.len().is_multiple_of(channels)
        || settings.sample_rate_hz == 0
        || settings.block_frames == 0
        || settings.input_end_frame > input.len() / channels
    {
        return Err(Error::InvalidGeometry);
    }
    if !settings.tail_threshold.is_finite() || settings.tail_threshold <= 0.0 {
        return Err(Error::InvalidThreshold);
    }
    let max_lag = settings.max_lag_frames as usize;
    let (outcome, polarity, confidence) = match settings.kind.latency_method() {
        LatencyMethod::ImpulsePeak => {
            let outcome = impulse_lag(input, output, channels, max_lag)
                .map_or(LatencyOutcome::NoMatch, LatencyOutcome::Measured);
            (outcome, None, None)
        }
        LatencyMethod::Correlation => match correlation(input, output, channels, max_lag) {
            Ok(fit) => (
                LatencyOutcome::Measured(fit.lag),
                Some(fit.polarity),
                Some(fit.confidence),
            ),
            Err(outcome) => (outcome, None, None),
        },
        LatencyMethod::NotApplicable => (LatencyOutcome::NotApplicable, None, None),
    };
    let measured = match outcome {
        LatencyOutcome::Measured(frames) => Some(frames),
        _ => None,
    };
    let sanity = sanity(output, channels, settings.input_end_frame * channels);
    let tail = tail(output, settings);
    let residual = bypass
        .map(|bypass| null(input, bypass, settings))
        .transpose()?;
    Ok(Report {
        fixture_hash: settings.fixture_hash,
        build_hash: settings.build_hash,
        sample_rate_hz: settings.sample_rate_hz,
        block_frames: settings.block_frames,
        channels,
        seed: settings.seed,
        latency: Latency {
            outcome,
            reason: (outcome == LatencyOutcome::NotApplicable).then_some("periodic fixture"),
            measured_frames: measured,
            polarity,
            confidence,
            reported_frames: settings.reported_latency_frames,
            tolerance_frames: settings.latency_tolerance_frames,
            mismatch: measured.map(|frames| {
                frames.abs_diff(settings.reported_latency_frames)
                    > settings.latency_tolerance_frames
            }),
        },
        sanity,
        tail,
        tail_threshold: settings.tail_threshold,
        bypass: residual,
    })
}

fn peak(samples: &[f32]) -> Option<usize> {
    samples
        .iter()
        .enumerate()
        .filter(|(_, v)| v.is_finite() && **v != 0.0)
        .max_by(|(i, a), (j, b)| a.abs().total_cmp(&b.abs()).then_with(|| j.cmp(i)))
        .map(|(index, _)| index)
}

fn impulse_lag(input: &[f32], output: &[f32], channels: usize, max_lag: usize) -> Option<u32> {
    let base = peak(input)? / channels;
    let end = (base.saturating_add(max_lag).saturating_add(1)).min(output.len() / channels);
    let search = output.get(base * channels..end * channels)?;
    u32::try_from(peak(search)? / channels).ok()
}

struct CorrelationFit {
    lag: u32,
    polarity: LatencyPolarity,
    confidence: f64,
}

/// With full coverage, every shifted fixture has energy E_x and the capture
/// has energy E_y. Expanding the squared residual over the capture gives
/// E_y - 2 g d_L + g² E_x, where d_L is the dot product at lag L. Minimizing
/// over gain gives g = d_L / E_x and residual E_y - d_L² / E_x. Thus the
/// largest |d_L| minimizes residual, and its sign gives the polarity.
/// Silent samples add zero to d_L. E_y still includes the full capture.
///
/// Time is O(input samples + output samples + (max_lag + 1) × nnz(input)).
/// The sparse index uses O(nnz(input)) scratch bounded by the 16 Mi sample
/// comparison cap. Each channel's nonzero samples are indexed separately
/// through their interleaved offsets. There is no allocation per lag.
fn correlation(
    input: &[f32],
    output: &[f32],
    channels: usize,
    max_lag: usize,
) -> Result<CorrelationFit, LatencyOutcome> {
    if output
        .len()
        .checked_sub(input.len())
        .is_none_or(|remaining| remaining / channels < max_lag)
    {
        return Err(LatencyOutcome::InsufficientCaptureCoverage);
    }

    let max_nonzero = MAX_CORRELATION_WORK / (max_lag + 1);
    let mut signal = Vec::new();
    let mut input_energy = 0.0;
    for (index, &sample) in input.iter().enumerate() {
        if !sample.is_finite() {
            return Err(LatencyOutcome::Inconclusive);
        }
        if sample != 0.0 {
            if signal.len() == max_nonzero {
                return Err(LatencyOutcome::WorkLimitExceeded);
            }
            let sample = f64::from(sample);
            input_energy += sample * sample;
            signal.push(index);
        }
    }
    if input_energy == 0.0 {
        return Err(LatencyOutcome::NoMatch);
    }
    let mut output_energy = 0.0;
    for &sample in output {
        if !sample.is_finite() {
            return Err(LatencyOutcome::Inconclusive);
        }
        let sample = f64::from(sample);
        output_energy += sample * sample;
    }
    if output_energy == 0.0 {
        return Err(LatencyOutcome::NoMatch);
    }

    let mut best_lag = 0;
    let mut best_dot: f64 = 0.0;
    let mut runner_up: f64 = 0.0;
    for lag in 0..=max_lag {
        let shift = lag * channels;
        let dot: f64 = signal
            .iter()
            .map(|&index| f64::from(input[index]) * f64::from(output[shift + index]))
            .sum();
        if dot.abs() > best_dot.abs() {
            runner_up = best_dot.abs();
            best_dot = dot;
            best_lag = lag;
        } else {
            runner_up = runner_up.max(dot.abs());
        }
    }
    let confidence = best_dot.abs() / (input_energy * output_energy).sqrt();
    if confidence < MIN_CORRELATION_CONFIDENCE {
        return Err(LatencyOutcome::NoMatch);
    }
    if best_dot.abs() - runner_up <= CORRELATION_TIE_EPSILON * best_dot.abs() {
        return Err(LatencyOutcome::Inconclusive);
    }
    Ok(CorrelationFit {
        lag: best_lag as u32,
        polarity: if best_dot < 0.0 {
            LatencyPolarity::Inverted
        } else {
            LatencyPolarity::Normal
        },
        confidence: confidence.min(1.0),
    })
}

fn sanity(output: &[f32], channels: usize, input_end: usize) -> Sanity {
    let mut info = Sanity {
        nan_samples: 0,
        infinite_samples: 0,
        first_nonfinite_sample: None,
        dc_offset_per_channel: Vec::new(),
        denormal_samples_after_input: 0,
    };
    let mut channels_sum = vec![(0f64, 0usize); channels];
    for (index, &sample) in output.iter().enumerate() {
        if !sample.is_finite() {
            info.nan_samples += usize::from(sample.is_nan());
            info.infinite_samples += usize::from(sample.is_infinite());
            info.first_nonfinite_sample.get_or_insert(index);
        } else {
            let (sum, count) = &mut channels_sum[index % channels];
            *sum += f64::from(sample);
            *count += 1;
            info.denormal_samples_after_input +=
                usize::from(index >= input_end && sample.is_subnormal());
        }
    }
    info.dc_offset_per_channel = channels_sum
        .into_iter()
        .map(|(sum, count)| (count > 0).then(|| sum / count as f64))
        .collect();
    info
}

fn tail(output: &[f32], settings: Settings) -> Tail {
    let input_end_sample = settings.input_end_frame * settings.channels;
    let output = &output[input_end_sample.min(output.len())..];
    let observed_frames = output.len() / settings.channels;
    let frames = output
        .chunks_exact(settings.channels)
        .rposition(|frame| {
            frame
                .iter()
                .any(|sample| !sample.is_finite() || sample.abs() >= settings.tail_threshold)
        })
        .map_or(0, |last| last + 1);
    if frames == observed_frames {
        Tail::Truncated { observed_frames }
    } else {
        Tail::Settled {
            frames,
            seconds: frames as f64 / f64::from(settings.sample_rate_hz),
        }
    }
}

fn null(input: &[f32], bypass: Bypass<'_>, settings: Settings) -> Result<Null, Error> {
    if matches!(settings.kind, FixtureKind::Random | FixtureKind::Nonlinear)
        && settings.seed.is_none()
    {
        return Err(Error::NonDeterministicNull);
    }
    let gain = 10f64.powf(bypass.gain_offset_db / 20.0);
    if !gain.is_finite() || gain == 0.0 || input.len() != bypass.output.len() {
        return Err(Error::InvalidBypass);
    }
    let mut square_sum = 0.0;
    for (&a, &b) in input.iter().zip(bypass.output) {
        let residual = f64::from(b) * gain - f64::from(a);
        square_sum += residual * residual;
    }
    if !square_sum.is_finite() {
        return Err(Error::InvalidBypass);
    }
    let residual_rms = (square_sum / input.len() as f64).sqrt();
    let residual_dbfs = if residual_rms == 0.0 {
        NullDb::NegativeInfinity
    } else {
        NullDb::DbFs(20.0 * residual_rms.log10())
    };
    Ok(Null {
        residual_rms,
        residual_dbfs,
        gain_offset_db: bypass.gain_offset_db,
    })
}

impl Report {
    /// O(output bytes).
    pub fn json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// O(channels + output bytes). One measurement per row with explicit units.
    pub fn csv(&self) -> String {
        let mut text = String::from("figure,value,unit\n");
        let mut line = |field: &str, value: String, unit: &str| {
            writeln!(text, "{field},{value},{unit}").unwrap();
        };
        let hex = |bytes: &[u8; 32]| {
            bytes.iter().fold(String::new(), |mut text, byte| {
                write!(text, "{byte:02x}").unwrap();
                text
            })
        };
        let maybe = |value: Option<u32>| value.map_or(String::new(), |v| v.to_string());
        line("fixture_hash", hex(&self.fixture_hash), "sha256");
        line("build_hash", hex(&self.build_hash), "sha256");
        line("sample_rate", self.sample_rate_hz.to_string(), "Hz");
        line("block_size", self.block_frames.to_string(), "frames");
        line("channels", self.channels.to_string(), "channels");
        line(
            "seed",
            self.seed.map_or(String::new(), |n| n.to_string()),
            "integer",
        );
        line(
            "latency_measured",
            maybe(self.latency.measured_frames),
            "frames",
        );
        line(
            "latency_outcome",
            match self.latency.outcome {
                LatencyOutcome::Measured(_) => "measured",
                LatencyOutcome::NotApplicable => "not_applicable",
                LatencyOutcome::NoMatch => "no_match",
                LatencyOutcome::WorkLimitExceeded => "work_limit_exceeded",
                LatencyOutcome::Inconclusive => "inconclusive",
                LatencyOutcome::InsufficientCaptureCoverage => "insufficient_capture_coverage",
            }
            .into(),
            "status",
        );
        if let Some(reason) = self.latency.reason {
            line("latency_reason", reason.into(), "text");
        }
        line(
            "latency_reported",
            self.latency.reported_frames.to_string(),
            "frames",
        );
        line(
            "latency_polarity",
            match self.latency.polarity {
                Some(LatencyPolarity::Normal) => "normal",
                Some(LatencyPolarity::Inverted) => "inverted",
                None => "",
            }
            .into(),
            "polarity",
        );
        line(
            "latency_confidence",
            self.latency
                .confidence
                .map_or(String::new(), |value| value.to_string()),
            "ratio",
        );
        line(
            "latency_tolerance",
            self.latency.tolerance_frames.to_string(),
            "frames",
        );
        line(
            "latency_mismatch",
            self.latency
                .mismatch
                .map_or(String::new(), |v| v.to_string()),
            "boolean",
        );
        line("nan", self.sanity.nan_samples.to_string(), "samples");
        line(
            "infinite",
            self.sanity.infinite_samples.to_string(),
            "samples",
        );
        line(
            "first_nonfinite",
            self.sanity
                .first_nonfinite_sample
                .map_or(String::new(), |v| v.to_string()),
            "sample index",
        );
        line(
            "denormal_after_input",
            self.sanity.denormal_samples_after_input.to_string(),
            "samples",
        );
        for (channel, value) in self.sanity.dc_offset_per_channel.iter().enumerate() {
            line(
                &format!("dc_channel_{channel}"),
                value.map_or(String::new(), |v| v.to_string()),
                "full scale",
            );
        }
        line(
            "tail_threshold",
            self.tail_threshold.to_string(),
            "full scale",
        );
        match self.tail {
            Tail::Settled { frames, seconds } => {
                line("tail", frames.to_string(), "frames");
                line("tail", seconds.to_string(), "seconds");
            }
            Tail::Truncated { observed_frames } => line(
                "tail_truncated",
                observed_frames.to_string(),
                "observed frames",
            ),
        }
        if let Some(null) = self.bypass {
            line("bypass_rms", null.residual_rms.to_string(), "full scale");
            line(
                "bypass_null",
                match null.residual_dbfs {
                    NullDb::NegativeInfinity => "-inf".into(),
                    NullDb::DbFs(db) => db.to_string(),
                },
                "dBFS",
            );
            line("bypass_gain", null.gain_offset_db.to_string(), "dB");
        }
        text
    }
}
