use std::{collections::VecDeque, io, ops::Range};

use rustfft::{FftPlanner, num_complex::Complex32};

use crate::MAX_CHANNELS;

/// Hann-window positive spectral flux of first-differenced PCM. The default window is 1,024
/// frames with a 128-frame hop, 12-hop running mean, 3× adaptive
/// threshold, 0.012 absolute floor and a 45 ms minimum gap. The first
/// window primes the detector, the last complete window is compared with its
/// predecessor alone, and incomplete trailing windows are skipped. The settings have been tested on generated
/// signals and have yet to be tuned on real drums.
#[derive(Clone, Copy, Debug)]
pub struct OnsetSettings {
    pub window: usize,
    pub hop: usize,
    pub history: usize,
    pub threshold_multiplier: f32,
    pub minimum_flux: f32,
    pub minimum_gap: usize,
}

impl Default for OnsetSettings {
    fn default() -> Self {
        Self::for_rate(48_000)
    }
}

impl OnsetSettings {
    pub fn for_rate(rate: u32) -> Self {
        Self {
            window: 1024,
            hop: 128,
            history: 12,
            threshold_multiplier: 3.0,
            minimum_flux: 0.012,
            minimum_gap: (u64::from(rate) * 45 / 1000).max(1) as usize,
        }
    }

    fn valid(self) -> bool {
        (32..=16_384).contains(&self.window)
            && self.window.is_power_of_two()
            && (1..=self.window / 2).contains(&self.hop)
            && (1..=4096).contains(&self.history)
            && self.threshold_multiplier.is_finite()
            && self.threshold_multiplier >= 1.0
            && self.minimum_flux.is_finite()
            && self.minimum_flux > 0.0
            && self.minimum_gap > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Onset {
    pub frame: usize,
    /// Absolute positive spectral flux after Hann weighting.
    pub strength: f32,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn frame_count(samples: &[f32], channels: usize) -> io::Result<usize> {
    if !(1..=MAX_CHANNELS).contains(&channels)
        || !samples.len().is_multiple_of(channels)
        || samples.iter().any(|sample| !sample.is_finite())
    {
        return Err(invalid("expected finite frame-aligned PCM"));
    }
    Ok(samples.len() / channels)
}

/// Detect local maxima above the trailing adaptive threshold, retaining the
/// stronger detection within each minimum gap. Refine hits to the strongest
/// sample edge in their analysis window. For F frames, C channels, window W
/// and hop H this takes O((F/H + 1) × C × W log W) time and O(W + history)
/// working space plus the detections.
pub fn detect_onsets(
    samples: &[f32],
    channels: usize,
    settings: OnsetSettings,
) -> io::Result<Vec<Onset>> {
    let frames = frame_count(samples, channels)?;
    if !settings.valid() {
        return Err(invalid("invalid onset settings"));
    }
    let OnsetSettings {
        window,
        hop,
        history,
        threshold_multiplier,
        minimum_flux,
        minimum_gap: _,
    } = settings;
    if frames <= window {
        return Ok(Vec::new());
    }

    let fft = FftPlanner::new().plan_fft_forward(window);
    let hann: Vec<_> = (0..window)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / window as f32).cos())
        .collect();
    let mut input = vec![Complex32::default(); window];
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut prior_spectrum = vec![0.0_f64; window / 2 + 1];
    let mut spectrum = prior_spectrum.clone();
    let scale = 4.0 / channels as f64;
    let mut recent = VecDeque::with_capacity(history);
    let mut sum = 0.0;
    let mut preceding = 0.0;
    let mut candidate: Option<(usize, f64, f64)> = None;
    let mut onsets: Vec<Onset> = Vec::new();
    for start in (0..=frames - window).step_by(hop) {
        spectrum.fill(0.0);
        for ch in 0..channels {
            for (offset, (bin, &weight)) in input.iter_mut().zip(&hann).enumerate() {
                let frame = start + offset;
                let normalized = if frame > 0 {
                    let index = frame * channels + ch;
                    let edge = f64::from(samples[index]) - f64::from(samples[index - channels]);
                    edge * f64::from(weight) / (2 * window) as f64
                } else {
                    0.0
                };
                *bin = Complex32::new(normalized as f32, 0.0);
            }
            fft.process_with_scratch(&mut input, &mut scratch);
            for (magnitude, bin) in spectrum.iter_mut().zip(&input) {
                *magnitude += f64::from(bin.re).hypot(f64::from(bin.im));
            }
        }
        let difference: f64 = spectrum
            .iter()
            .zip(&prior_spectrum)
            .map(|(&current, &prior)| (current - prior).max(0.0))
            .sum();
        std::mem::swap(&mut spectrum, &mut prior_spectrum);
        if start == 0 {
            continue;
        }
        let flux = difference * scale;
        if let Some((at, strength, threshold)) = candidate {
            if strength > preceding && strength >= flux && strength >= threshold {
                record(&mut onsets, samples, channels, at, strength, &settings);
            }
            preceding = strength;
        }
        let mean = if recent.is_empty() {
            0.0
        } else {
            sum / recent.len() as f64
        };
        candidate = Some((
            start,
            flux,
            f64::from(minimum_flux).max(mean * f64::from(threshold_multiplier)),
        ));
        if recent.len() == history {
            sum -= recent.pop_front().expect("full onset history");
        }
        recent.push_back(flux);
        sum += flux;
    }
    // The final complete window has no right-hand neighbour, so it peaks
    // when it rises above its predecessor.
    if let Some((at, strength, threshold)) = candidate
        && strength > preceding
        && strength >= threshold
    {
        record(&mut onsets, samples, channels, at, strength, &settings);
    }
    Ok(onsets)
}

/// Refine a peak to its strongest edge and keep the stronger of two
/// detections closer than the minimum gap. O(window × channels).
fn record(
    onsets: &mut Vec<Onset>,
    samples: &[f32],
    channels: usize,
    at: usize,
    strength: f64,
    settings: &OnsetSettings,
) {
    let frames = samples.len() / channels;
    let minimum_gap = settings.minimum_gap;
    let frame = strongest_edge(samples, channels, at, (at + settings.window).min(frames));
    let onset = Onset {
        frame,
        strength: strength.min(f64::from(f32::MAX)) as f32,
    };
    if let Some(prior) = onsets.last()
        && frame < prior.frame.saturating_add(minimum_gap)
    {
        let previous = onsets
            .len()
            .checked_sub(2)
            .map(|index| onsets[index].frame.saturating_add(minimum_gap));
        let prior = onsets.last_mut().expect("existing onset");
        if strength > f64::from(prior.strength) && previous.is_none_or(|end| frame >= end) {
            *prior = onset;
        }
    } else {
        onsets.push(onset);
    }
}

fn strongest_edge(samples: &[f32], channels: usize, start: usize, end: usize) -> usize {
    let mut peak = (start.max(1), -1.0_f64);
    for frame in start.max(1)..end {
        let delta = (0..channels)
            .map(|ch| {
                let previous = f64::from(samples[(frame - 1) * channels + ch]);
                let current = f64::from(samples[frame * channels + ch]);
                (current - previous).abs()
            })
            .fold(0.0, f64::max);
        if delta > peak.1 {
            peak = (frame, delta);
        }
    }
    peak.0
}

/// Fall back to every N beats at constant tempo. O(number of slices) time
/// and output space. Boundaries are rounded to the nearest frame from zero.
pub fn grid_starts(
    frames: usize,
    rate: u32,
    bpm: f64,
    beats_per_slice: u32,
) -> io::Result<Vec<usize>> {
    let step = f64::from(rate) * 60.0 * f64::from(beats_per_slice) / bpm;
    if !bpm.is_finite() || !step.is_finite() || step < 1.0 {
        return Err(invalid("invalid grid tempo or slice interval"));
    }
    let mut starts = Vec::new();
    for tick in 1..frames {
        let next = (tick as f64 * step).round() as usize;
        if next >= frames {
            break;
        }
        if starts.last() != Some(&next) {
            starts.push(next);
        }
    }
    Ok(starts)
}

/// Snap each sorted interior start to the nearest preceding zero or sign
/// crossing of the channel sum, within lookback frames. An absent crossing
/// leaves that start unchanged. Return ranges that tile the decoded buffer.
/// O(samples + starts × lookback × channels) time, O(starts) output space.
pub fn snap_slices(
    samples: &[f32],
    channels: usize,
    starts: &[usize],
    lookback: usize,
) -> io::Result<Vec<Range<usize>>> {
    let frames = frame_count(samples, channels)?;
    if starts.windows(2).any(|pair| pair[0] > pair[1])
        || starts.last().is_some_and(|&start| start >= frames)
    {
        return Err(invalid(
            "slice starts must be ordered and inside the sample",
        ));
    }
    let mut ranges = Vec::new();
    let mut prior = 0;
    let sum = |frame: usize| {
        samples[frame * channels..(frame + 1) * channels]
            .iter()
            .copied()
            .map(f64::from)
            .sum::<f64>()
    };
    for (index, &start) in starts.iter().enumerate() {
        if start <= prior || (index > 0 && starts[index - 1] == start) {
            continue;
        }
        let lower = start.saturating_sub(lookback).max(prior + 1);
        let mut boundary = start;
        if lookback != 0 {
            let mut current = sum(start);
            for frame in (lower..=start).rev() {
                let previous = sum(frame - 1);
                // A zero carries a sign bit, so compare signs only between
                // nonzero samples and let the next step land on the zero.
                if current == 0.0
                    || (previous != 0.0
                        && previous.is_sign_positive() != current.is_sign_positive())
                {
                    boundary = frame;
                    break;
                }
                current = previous;
            }
        }
        ranges.push(prior..boundary);
        prior = boundary;
    }
    if prior < frames {
        ranges.push(prior..frames);
    }
    Ok(ranges)
}
