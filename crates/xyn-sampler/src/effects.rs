//! Precomputed source effects. They run once, off the audio thread, when the
//! sampler is prepared, and give the voices a new buffer to read. A zone with
//! no effects shares its source buffer untouched.

use std::{ops::Range, sync::Arc, time::Duration};

use crate::zone::{Channels, SamplerZone, duration_frames};

/// How time stretching treats pitch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StretchMode {
    /// Tape-style: a longer sample plays lower, a pitch change changes length.
    #[default]
    Resample,
    /// Time and pitch apart: overlap-add with waveform-similarity alignment
    /// (WSOLA), then resampling for the pitch. Best on tonal and vocal
    /// material; transients can smear.
    Stretch,
}

/// Change a sample's length and pitch before playback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeStretch {
    pub mode: StretchMode,
    /// Pitch shift in cents, -2400 to 2400.
    pub pitch_cents: f32,
    /// Length multiplier, 0.25 to 4, applied after `time`.
    pub multiplier: f32,
    /// Target length of the trimmed region, when set.
    pub time: Option<Duration>,
}

impl Default for TimeStretch {
    fn default() -> Self {
        Self {
            mode: StretchMode::Resample,
            pitch_cents: 0.0,
            multiplier: 1.0,
            time: None,
        }
    }
}

impl TimeStretch {
    fn is_identity(&self) -> bool {
        self.pitch_cents == 0.0 && self.multiplier == 1.0 && self.time.is_none()
    }
}

/// Effects baked into the sample, in this order: remove DC offset, swap
/// stereo, reverse polarity, time stretch, normalize, then the fades and the
/// loop crossfade. Trim from silence and length move the trim range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceEffects {
    /// Subtract each channel's mean.
    pub remove_dc: bool,
    /// Exchange left and right (stereo sources only).
    pub swap_stereo: bool,
    /// Invert the waveform.
    pub reverse_polarity: bool,
    pub stretch: TimeStretch,
    /// Scale so the trimmed region peaks at full scale.
    pub normalize: bool,
    /// Fade in from the trim start.
    pub fade_in: Duration,
    /// Fade out to the trim end.
    pub fade_out: Duration,
    /// Equal-power crossfade into the loop seam.
    pub loop_crossfade: Duration,
    /// Move the trim past leading and trailing audio quieter than this level
    /// (linear, 0 to 1). 0 leaves the trim alone.
    pub trim_silence: f32,
    /// Fraction of the trimmed region kept from its start, 0 (exclusive) to 1.
    pub length: f32,
}

impl Default for SourceEffects {
    fn default() -> Self {
        Self {
            remove_dc: false,
            swap_stereo: false,
            reverse_polarity: false,
            stretch: TimeStretch::default(),
            normalize: false,
            fade_in: Duration::ZERO,
            fade_out: Duration::ZERO,
            loop_crossfade: Duration::ZERO,
            trim_silence: 0.0,
            length: 1.0,
        }
    }
}

impl SourceEffects {
    pub(crate) fn is_identity(&self) -> bool {
        *self == Self::default()
    }
}

/// The most frames a time stretch may make: about 11 minutes at 48 kHz.
const MAX_STRETCHED_FRAMES: usize = 1 << 25;

/// The zone the voices will read: its precomputed effects baked into a new
/// buffer, with the trim and loop points moved to match and `effects` reset.
/// For drawing a sample as it will play. A zone with no effects comes back
/// as it is, sharing its buffer.
pub fn precompute(zone: &SamplerZone) -> Result<SamplerZone, &'static str> {
    render(zone)
}

/// Apply a zone's source effects. Returns the zone unchanged when it has
/// none. O(source frames) for every effect but `Stretch` mode, which costs
/// O(frames × search window).
pub(crate) fn render(zone: &SamplerZone) -> Result<SamplerZone, &'static str> {
    let fx = zone.effects;
    if fx.is_identity() {
        return Ok(zone.clone());
    }
    let ch = zone.channels.count();
    if !zone.samples.len().is_multiple_of(ch) || zone.sample_rate == 0 {
        return Err("invalid source layout or sample rate");
    }
    let frames = zone.samples.len() / ch;
    if zone.trim.is_empty() || zone.trim.end > frames {
        return Err("invalid trim range");
    }
    if !(fx.length > 0.0 && fx.length <= 1.0) || !(0.0..1.0).contains(&fx.trim_silence) {
        return Err("length must be within 0..=1 and silence threshold within 0..1");
    }
    let mut out = zone.clone();
    let mut pcm: Vec<f32> = zone
        .samples
        .iter()
        .map(|v| if v.is_finite() { *v } else { 0.0 })
        .collect();

    if fx.remove_dc {
        for c in 0..ch {
            let mean = pcm
                .iter()
                .skip(c)
                .step_by(ch)
                .map(|v| f64::from(*v))
                .sum::<f64>()
                / frames as f64;
            for v in pcm.iter_mut().skip(c).step_by(ch) {
                *v = (f64::from(*v) - mean) as f32;
            }
        }
    }
    if fx.swap_stereo && zone.channels == Channels::Stereo {
        for frame in pcm.as_chunks_mut::<2>().0 {
            frame.swap(0, 1);
        }
    }
    if fx.reverse_polarity {
        for v in &mut pcm {
            *v = -*v;
        }
    }

    if !fx.stretch.is_identity() {
        let st = fx.stretch;
        if !(-2400.0..=2400.0).contains(&st.pitch_cents) || !(0.25..=4.0).contains(&st.multiplier) {
            return Err("stretch pitch must be within ±2400 cents and multiplier within 0.25..=4");
        }
        let target = match st.time {
            Some(time) => {
                let wanted = duration_frames(time, zone.sample_rate)
                    .filter(|f| *f > 0)
                    .ok_or("stretch time must be above zero")?;
                wanted as f64 / zone.trim.len() as f64
            }
            None => 1.0,
        } * f64::from(st.multiplier);
        let pitch = (f64::from(st.pitch_cents) / 1200.0).exp2();
        // Only the trimmed part is stretched: the rest is never played, and stretching it could cost far
        // more than the part that is. Sizes are checked before anything is allocated.
        let (from, len) = (zone.trim.start, zone.trim.len());
        let (factor, longest) = match st.mode {
            StretchMode::Resample => (target / pitch, target / pitch),
            StretchMode::Stretch => (target, target * pitch.max(1.0)),
        };
        let biggest = len as f64 * longest;
        if !(len as f64 * factor >= 2.0 && biggest <= MAX_STRETCHED_FRAMES as f64) {
            return Err("stretch makes the sample too short or too long");
        }
        let part = &pcm[from * ch..(from + len) * ch];
        let stretched = match st.mode {
            // Playing back slower by `target` lowers the pitch with it; the
            // pitch shift then speeds it up again by `pitch`.
            StretchMode::Resample => resample(part, ch, factor),
            StretchMode::Stretch => {
                // Short enough that both the input and WSOLA's output hold several grains, so a
                // short trim pitched down still reads all of its input.
                let shortest = len.min((len as f64 * target * pitch) as usize);
                let window = (zone.sample_rate as usize / 25)
                    .max(64)
                    .min(shortest / 4)
                    .max(16);
                let long = wsola(part, ch, target * pitch, window);
                resample(&long, ch, 1.0 / pitch)
            }
        };
        let new_frames = stretched.len() / ch;
        if new_frames < 2 {
            return Err("stretch makes the sample too short or too long");
        }
        let scale = |at: usize| {
            ((at.saturating_sub(from) as f64 * factor).round() as usize).min(new_frames)
        };
        out.trim = 0..new_frames;
        out.loop_points = zone.loop_points.as_ref().map(|points| {
            let start = scale(points.start).min(new_frames - 1);
            start..scale(points.end).clamp(start + 1, new_frames)
        });
        pcm = stretched;
    }

    if fx.trim_silence > 0.0 {
        let loud = |frame: usize| {
            pcm[frame * ch..frame * ch + ch]
                .iter()
                .any(|v| v.abs() > fx.trim_silence)
        };
        let first = out.trim.clone().find(|f| loud(*f));
        let last = out.trim.clone().rev().find(|f| loud(*f));
        if let (Some(first), Some(last)) = (first, last) {
            out.trim = first..last + 1;
        }
    }
    if fx.length < 1.0 {
        let keep = ((out.trim.len() as f64 * f64::from(fx.length)).round() as usize).max(1);
        out.trim.end = out.trim.start + keep;
    }
    if let Some(points) = &out.loop_points {
        let start = points.start.clamp(out.trim.start, out.trim.end - 1);
        let end = points.end.clamp(start + 1, out.trim.end);
        out.loop_points = Some(start..end);
    }

    if fx.normalize {
        let peak = pcm[out.trim.start * ch..out.trim.end * ch]
            .iter()
            .fold(0.0f32, |p, v| p.max(v.abs()));
        if peak > 0.0 {
            let gain = 1.0 / peak;
            for v in &mut pcm {
                *v *= gain;
            }
        }
    }

    let fade = |d: Duration| duration_frames(d, zone.sample_rate).unwrap_or(u64::MAX);
    let fade_in = fade(fx.fade_in).min(out.trim.len() as u64) as usize;
    for i in 0..fade_in {
        let g = i as f32 / fade_in as f32;
        let f = out.trim.start + i;
        for v in &mut pcm[f * ch..f * ch + ch] {
            *v *= g;
        }
    }
    let fade_out = fade(fx.fade_out).min(out.trim.len() as u64) as usize;
    for i in 0..fade_out {
        let g = i as f32 / fade_out as f32;
        let f = out.trim.end - 1 - i;
        for v in &mut pcm[f * ch..f * ch + ch] {
            *v *= g;
        }
    }

    if let Some(points) = out.loop_points.clone() {
        let wanted = fade(fx.loop_crossfade) as usize;
        crossfade_loop(&mut pcm, ch, &points, &out.trim, zone.reverse, wanted);
    }

    out.samples = Arc::from(pcm);
    out.effects = SourceEffects::default();
    Ok(out)
}

/// Blend the audio leading into the loop's seam with the audio leading into
/// its other end, so the wrap is continuous. Forward loops blend the last
/// `len` frames before `end` with the `len` frames before `start`; reverse
/// loops mirror that after `start` and after `end`. The length is cut to what
/// the loop and the trim allow.
fn crossfade_loop(
    pcm: &mut [f32],
    ch: usize,
    points: &Range<usize>,
    trim: &Range<usize>,
    reverse: bool,
    wanted: usize,
) {
    let room = if reverse {
        trim.end.saturating_sub(points.end)
    } else {
        points.start.saturating_sub(trim.start)
    };
    let len = wanted.min(points.len() / 2).min(room);
    if len == 0 {
        return;
    }
    let source: Vec<f32> = pcm.to_vec();
    for i in 0..len {
        let t = (i as f64 + 0.5) / len as f64;
        let (keep, take) = (
            (t * std::f64::consts::FRAC_PI_2).cos(),
            (t * std::f64::consts::FRAC_PI_2).sin(),
        );
        let (dst, other) = if reverse {
            // Playback runs backwards: frames start+len-1-i .. lead into start.
            (points.start + len - 1 - i, points.end + len - 1 - i)
        } else {
            (points.end - len + i, points.start - len + i)
        };
        for c in 0..ch {
            let a = f64::from(source[dst * ch + c]);
            let b = f64::from(source[other * ch + c]);
            pcm[dst * ch + c] = (a * keep + b * take) as f32;
        }
    }
}

/// Cubic resampling to `factor` times the length.
fn resample(pcm: &[f32], ch: usize, factor: f64) -> Vec<f32> {
    let frames = pcm.len() / ch;
    let new_frames = ((frames as f64) * factor).round().max(1.0) as usize;
    let at = |f: i64, c: usize| -> f64 {
        let f = f.clamp(0, frames as i64 - 1) as usize;
        f64::from(pcm[f * ch + c])
    };
    let mut out = Vec::with_capacity(new_frames * ch);
    for n in 0..new_frames {
        let pos = n as f64 / factor;
        let i = pos.floor() as i64;
        let x = pos - i as f64;
        for c in 0..ch {
            let (a, b, cc, d) = (at(i - 1, c), at(i, c), at(i + 1, c), at(i + 2, c));
            let sb = (cc - a) * 0.5;
            let sc = (d - b) * 0.5;
            let q = 3.0 * (cc - b) - 2.0 * sb - sc;
            let k = 2.0 * (b - cc) + sb + sc;
            out.push((b + x * (sb + x * (q + x * k))) as f32);
        }
    }
    out
}

/// Waveform-similarity overlap-add: lengthen by `factor` without changing
/// pitch. Hann windows of `window` frames at half-window hops; each grain is
/// shifted up to a quarter window to best continue the previous one.
fn wsola(pcm: &[f32], ch: usize, factor: f64, window: usize) -> Vec<f32> {
    let frames = pcm.len() / ch;
    let out_frames = ((frames as f64) * factor).round().max(1.0) as usize;
    if frames < window * 2 {
        return resample(pcm, ch, factor);
    }
    let hop = window / 2;
    let tolerance = window / 4;
    let hann: Vec<f64> = (0..window)
        .map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / window as f64).cos())
        .collect();
    let mono = |f: usize| -> f64 {
        (0..ch)
            .map(|c| f64::from(pcm[f.min(frames - 1) * ch + c]))
            .sum::<f64>()
    };
    let mut out = vec![0.0f64; (out_frames + window) * ch];
    let mut previous: usize = 0;
    let mut out_pos = 0;
    while out_pos < out_frames {
        let nominal = ((out_pos as f64) / factor) as i64;
        let start = if out_pos == 0 {
            0
        } else {
            // The natural continuation of the last grain.
            let natural = previous + hop;
            let lo = (nominal - tolerance as i64).max(0) as usize;
            let hi = ((nominal + tolerance as i64) as usize).min(frames.saturating_sub(window));
            let mut best = lo.min(hi);
            let mut best_score = f64::NEG_INFINITY;
            for candidate in lo..=hi.max(lo) {
                let mut score = 0.0;
                for i in (0..hop).step_by(2) {
                    score += mono(natural + i) * mono(candidate + i);
                }
                if score > best_score {
                    best_score = score;
                    best = candidate;
                }
            }
            best
        };
        for i in 0..window {
            let src = (start + i).min(frames - 1);
            for c in 0..ch {
                out[(out_pos + i) * ch + c] += f64::from(pcm[src * ch + c]) * hann[i];
            }
        }
        previous = start;
        out_pos += hop;
    }
    // The first half window has only one grain; restore its level.
    for i in 0..hop.min(out_frames) {
        let w = hann[i].max(1e-3);
        for c in 0..ch {
            out[i * ch + c] /= w;
        }
    }
    out.truncate(out_frames * ch);
    out.into_iter().map(|v| v as f32).collect()
}

/// Edison-style loop tuning: keep the loop start and move the end, within
/// `search` frames either way, to where the audio after the end best matches
/// the audio after the start, preferring a rising zero crossing like the
/// start's. Returns the tuned half-open range in source frames.
pub fn tune_loop(
    samples: &[f32],
    channels: Channels,
    points: Range<usize>,
    search: usize,
) -> Range<usize> {
    let ch = channels.count();
    let frames = samples.len() / ch;
    if points.is_empty() || points.end > frames {
        return points;
    }
    let mono = |f: usize| -> f64 {
        let f = f.min(frames - 1);
        (0..ch)
            .map(|c| {
                let v = samples[f * ch + c];
                if v.is_finite() { f64::from(v) } else { 0.0 }
            })
            .sum::<f64>()
            / ch as f64
    };
    let window = 256.min(points.len());
    let lo = points
        .end
        .saturating_sub(search)
        .max(points.start + window.max(1));
    let hi = (points.end + search).min(frames);
    let start_slope = mono(points.start + 1) - mono(points.start.saturating_sub(1));
    let mut best = points.end;
    let mut best_cost = f64::INFINITY;
    for end in lo..=hi {
        let mut cost = 0.0;
        for i in 0..window {
            let d = mono(points.start + i) - mono(end + i);
            cost += d * d;
        }
        // Jumping between differing levels or slopes clicks: weigh the seam.
        let seam = mono(end) - mono(points.start);
        let slope = mono(end + 1) - mono(end.saturating_sub(1));
        cost += window as f64 * (seam * seam + 0.25 * (slope - start_slope).powi(2));
        if cost < best_cost {
            best_cost = cost;
            best = end;
        }
    }
    points.start..best.max(points.start + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frames: usize, period: f64) -> Arc<[f32]> {
        (0..frames)
            .map(|i| (std::f64::consts::TAU * i as f64 / period).sin() as f32 * 0.5)
            .collect::<Vec<_>>()
            .into()
    }

    #[test]
    fn no_effects_share_the_source() {
        let zone = SamplerZone::new(sine(100, 10.0), Channels::Mono, 48_000);
        let out = render(&zone).unwrap();
        assert!(Arc::ptr_eq(&zone.samples, &out.samples));
    }

    #[test]
    fn dc_polarity_normalize_and_swap() {
        let pcm: Arc<[f32]> = vec![0.25, 0.1, 0.25, 0.3].into();
        let mut zone = SamplerZone::new(pcm, Channels::Stereo, 48_000);
        zone.effects.swap_stereo = true;
        zone.effects.reverse_polarity = true;
        zone.effects.normalize = true;
        let out = render(&zone).unwrap();
        assert_eq!(&*out.samples, &[-1.0 / 3.0, -2.5 / 3.0, -1.0, -2.5 / 3.0]);
        let mut zone = SamplerZone::new(vec![1.0, 2.0, 3.0].into(), Channels::Mono, 48_000);
        zone.effects.remove_dc = true;
        assert_eq!(&*render(&zone).unwrap().samples, &[-1.0, 0.0, 1.0]);
    }

    #[test]
    fn fades_trim_silence_and_length() {
        let pcm: Arc<[f32]> = [0.0; 10]
            .into_iter()
            .chain([1.0; 20])
            .chain([0.0; 10])
            .collect::<Vec<_>>()
            .into();
        let mut zone = SamplerZone::new(pcm, Channels::Mono, 1000);
        zone.effects.trim_silence = 0.01;
        zone.effects.length = 0.5;
        zone.effects.fade_in = Duration::from_millis(4);
        let out = render(&zone).unwrap();
        assert_eq!(out.trim, 10..20);
        assert_eq!(&out.samples[10..15], &[0.0, 0.25, 0.5, 0.75, 1.0]);
    }

    #[test]
    fn resample_stretch_doubles_length_and_scales_points() {
        let mut zone = SamplerZone::new(sine(1000, 50.0), Channels::Mono, 48_000);
        zone.mode = crate::TriggerMode::Gated;
        zone.loop_points = Some(200..600);
        zone.effects.stretch.multiplier = 2.0;
        let out = render(&zone).unwrap();
        assert_eq!(out.samples.len(), 2000);
        assert_eq!(out.trim, 0..2000);
        assert_eq!(out.loop_points, Some(400..1200));
    }

    fn period_of(samples: &[f32]) -> f64 {
        let crossings: Vec<usize> = (1..samples.len())
            .filter(|i| samples[i - 1] < 0.0 && samples[*i] >= 0.0)
            .collect();
        (crossings[crossings.len() - 1] - crossings[0]) as f64 / (crossings.len() - 1) as f64
    }

    #[test]
    fn wsola_stretch_keeps_the_pitch() {
        let mut zone = SamplerZone::new(sine(48_000, 100.0), Channels::Mono, 48_000);
        zone.effects.stretch = TimeStretch {
            mode: StretchMode::Stretch,
            multiplier: 1.5,
            ..TimeStretch::default()
        };
        let out = render(&zone).unwrap();
        assert_eq!(out.samples.len(), 72_000);
        let period = period_of(&out.samples[4000..68_000]);
        assert!((period - 100.0).abs() < 1.0, "{period}");
    }

    #[test]
    fn stretch_mode_shifts_pitch_without_changing_length() {
        let mut zone = SamplerZone::new(sine(48_000, 100.0), Channels::Mono, 48_000);
        zone.effects.stretch = TimeStretch {
            mode: StretchMode::Stretch,
            pitch_cents: 1200.0,
            ..TimeStretch::default()
        };
        let out = render(&zone).unwrap();
        assert!((out.samples.len() as i64 - 48_000).abs() <= 1);
        let period = period_of(&out.samples[4000..44_000]);
        assert!((period - 50.0).abs() < 0.5, "{period}");
    }

    #[test]
    fn stretch_reads_only_the_trim() {
        let mut zone = SamplerZone::new(sine(10_000, 50.0), Channels::Mono, 48_000);
        zone.mode = crate::TriggerMode::Gated;
        zone.trim = 1000..1100;
        zone.loop_points = Some(1020..1080);
        zone.effects.stretch.multiplier = 2.0;
        let out = render(&zone).unwrap();
        assert_eq!(out.samples.len(), 200);
        assert_eq!(out.trim, 0..200);
        assert_eq!(out.loop_points, Some(40..160));
    }

    #[test]
    fn a_stretch_too_long_is_refused_before_it_is_made() {
        // A one-frame trim of a long sample, stretched to 10 minutes: once the whole
        // sample was scaled by that ratio. Refused, and nothing huge allocated.
        let mut zone = SamplerZone::new(sine(480_000, 50.0), Channels::Mono, 48_000);
        zone.trim = 0..2;
        zone.effects.stretch.time = Some(Duration::from_secs(600));
        zone.effects.stretch.multiplier = 4.0;
        assert!(render(&zone).is_err());
    }

    #[test]
    fn a_short_clip_still_stretches_without_changing_pitch() {
        // 100 ms at 48 kHz is under two of the usual 40 ms windows.
        let mut zone = SamplerZone::new(sine(4_800, 100.0), Channels::Mono, 48_000);
        zone.effects.stretch = TimeStretch {
            mode: StretchMode::Stretch,
            pitch_cents: 1200.0,
            ..TimeStretch::default()
        };
        let out = render(&zone).unwrap();
        assert!((out.samples.len() as i64 - 4_800).abs() <= 1);
        let period = period_of(&out.samples[600..4200]);
        assert!((period - 50.0).abs() < 1.0, "{period}");
    }

    #[test]
    fn a_short_trim_pitched_down_keeps_its_late_sound() {
        // 25 ms of silence then 25 ms of tone, two octaves down at the same length.
        let pcm: Arc<[f32]> = (0..2_400)
            .map(|i| {
                if i < 1_200 {
                    0.0
                } else {
                    (i as f32 * 0.3).sin()
                }
            })
            .collect::<Vec<_>>()
            .into();
        let mut zone = SamplerZone::new(pcm, Channels::Mono, 48_000);
        zone.effects.stretch = TimeStretch {
            mode: StretchMode::Stretch,
            pitch_cents: -2400.0,
            ..TimeStretch::default()
        };
        let out = render(&zone).unwrap();
        assert!((out.samples.len() as i64 - 2_400).abs() <= 1);
        let late = out.samples[1_400..]
            .iter()
            .fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(late > 0.3, "{late}");
    }

    #[test]
    fn loop_crossfade_makes_the_seam_continuous() {
        // A ramp has a jump at any loop seam; the crossfade removes it.
        let pcm: Arc<[f32]> = (0..1000)
            .map(|i| i as f32 / 1000.0)
            .collect::<Vec<_>>()
            .into();
        let mut zone = SamplerZone::new(pcm, Channels::Mono, 1000);
        zone.mode = crate::TriggerMode::Gated;
        zone.loop_points = Some(300..700);
        zone.effects.loop_crossfade = Duration::from_millis(100);
        let out = render(&zone).unwrap();
        let jump = (out.samples[699] - out.samples[300]).abs();
        assert!(jump < 0.01, "{jump}");
    }

    #[test]
    fn tuner_finds_a_whole_period() {
        let pcm = sine(4000, 100.0);
        let tuned = tune_loop(&pcm, Channels::Mono, 1000..2037, 80);
        assert_eq!(tuned.start, 1000);
        assert_eq!((tuned.end - 1000) % 100, 0, "{tuned:?}");
    }
}
