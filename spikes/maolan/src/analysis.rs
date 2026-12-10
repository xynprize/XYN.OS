//! Signal checks for generated tones. All single-pass O(n) over the samples, no FFT dependency.

use serde::Serialize;
use std::path::Path;

/// Channel 0 of a WAV file as f32 in [-1, 1], plus its rate.
pub fn read_channel0(path: &Path) -> Result<(Vec<f32>, u32), String> {
    let mut reader =
        hound::WavReader::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels.max(1));
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .step_by(channels)
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?,
        hound::SampleFormat::Int => {
            let scale = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .step_by(channels)
                .map(|s| s.map(|v| v as f32 / scale))
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?
        }
    };
    Ok((samples, spec.sample_rate))
}

/// Amplitude of one frequency component (Goertzel). For a pure sine of amplitude A over a whole
/// number of cycles this returns A.
pub fn tone_amplitude(samples: &[f32], rate: u32, freq: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let w = 2.0 * std::f64::consts::PI * freq / f64::from(rate);
    let coeff = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for &x in samples {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    2.0 * power.max(0.0).sqrt() / samples.len() as f64
}

/// Summary of a captured or rendered tone.
#[derive(Debug, Clone, Serialize)]
pub struct ToneReport {
    pub frames: usize,
    pub rate: u32,
    pub peak: f32,
    pub rms: f64,
    /// Goertzel amplitude at the expected frequency, over the active region.
    pub tone_amplitude: f64,
    /// Fraction of RMS energy at the expected frequency (1.0 = pure tone).
    pub tone_purity: f64,
    /// First sample whose magnitude exceeds 10 % of peak.
    pub onset: Option<usize>,
    /// Last such sample.
    pub offset: Option<usize>,
    /// Silent runs (>= 1 ms below -100 dBFS) between onset and offset: dropouts.
    pub dropouts: Vec<(usize, usize)>,
    /// Silent frames after `offset` up to the end of the file.
    pub trailing_silence: usize,
}

pub fn analyse_tone(samples: &[f32], rate: u32, freq: f64) -> ToneReport {
    let peak = samples.iter().fold(0f32, |m, &x| m.max(x.abs()));
    let gate = peak * 0.1;
    let onset = samples.iter().position(|x| x.abs() > gate && peak > 0.0);
    let offset = samples.iter().rposition(|x| x.abs() > gate && peak > 0.0);
    let (active, dropouts) = match (onset, offset) {
        (Some(a), Some(b)) => (&samples[a..=b], silent_runs(&samples[a..=b], rate, a)),
        _ => (&samples[0..0], Vec::new()),
    };
    let rms = if active.is_empty() {
        0.0
    } else {
        (active
            .iter()
            .map(|&x| f64::from(x) * f64::from(x))
            .sum::<f64>()
            / active.len() as f64)
            .sqrt()
    };
    let amp = tone_amplitude(active, rate, freq);
    ToneReport {
        frames: samples.len(),
        rate,
        peak,
        rms,
        tone_amplitude: amp,
        // A sine of amplitude A has RMS A/sqrt(2).
        tone_purity: if rms > 0.0 {
            (amp / std::f64::consts::SQRT_2) / rms
        } else {
            0.0
        },
        onset,
        offset,
        dropouts,
        trailing_silence: offset.map_or(samples.len(), |b| samples.len() - b - 1),
    }
}

fn silent_runs(samples: &[f32], rate: u32, base: usize) -> Vec<(usize, usize)> {
    const SILENT: f32 = 1e-5; // -100 dBFS
    let min_run = (rate / 1000).max(1) as usize;
    let mut runs = Vec::new();
    let mut start = None;
    for (i, &x) in samples.iter().enumerate() {
        match (x.abs() < SILENT, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s >= min_run {
                    runs.push((base + s, i - s));
                }
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start
        && samples.len() - s >= min_run
    {
        runs.push((base + s, samples.len() - s));
    }
    runs
}

/// Largest absolute sample difference after aligning `b` to `a` at `lag`, over `a`'s length.
pub fn max_abs_diff(a: &[f32], b: &[f32], lag: usize) -> f32 {
    a.iter()
        .zip(b.iter().skip(lag))
        .fold(0f32, |m, (x, y)| m.max((x - y).abs()))
}

/// Note counts and pitches from a Standard MIDI File. Single pass over the bytes: O(n), no
/// allocation beyond the result.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct MidiSummary {
    pub tracks: u16,
    pub ticks_per_quarter: u16,
    pub note_ons: usize,
    /// Note-offs, counting note-ons with velocity 0.
    pub note_offs: usize,
    pub controllers: usize,
    pub last_tick: u64,
    /// Note-on pitches in file order (events within one track; merged in chunk order).
    pub note_on_pitches: Vec<u8>,
    /// Note-off pitches in file order, including velocity-0 note-ons.
    pub note_off_pitches: Vec<u8>,
}

pub fn summarise_midi(bytes: &[u8]) -> Result<MidiSummary, String> {
    fn be16(b: &[u8], at: usize) -> Result<u16, String> {
        b.get(at..at + 2)
            .map(|x| u16::from_be_bytes([x[0], x[1]]))
            .ok_or_else(|| "truncated".into())
    }
    fn be32(b: &[u8], at: usize) -> Result<usize, String> {
        b.get(at..at + 4)
            .map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]) as usize)
            .ok_or_else(|| "truncated".into())
    }
    fn varlen(b: &[u8], at: &mut usize) -> Result<u64, String> {
        let mut v = 0u64;
        for _ in 0..4 {
            let byte = *b.get(*at).ok_or("truncated varlen")?;
            *at += 1;
            v = (v << 7) | u64::from(byte & 0x7f);
            if byte & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err("varlen longer than 4 bytes".into())
    }
    if bytes.get(0..4) != Some(b"MThd") {
        return Err("not a Standard MIDI File".into());
    }
    let header_len = be32(bytes, 4)?;
    let mut sum = MidiSummary {
        tracks: be16(bytes, 10)?,
        ticks_per_quarter: be16(bytes, 12)?,
        ..MidiSummary::default()
    };
    let mut at = 8 + header_len;
    while at + 8 <= bytes.len() {
        let len = be32(bytes, at + 4)?;
        let (start, end) = (at + 8, at + 8 + len);
        if end > bytes.len() {
            return Err("track chunk past end of file".into());
        }
        if &bytes[at..at + 4] == b"MTrk" {
            let (mut i, mut tick, mut status) = (start, 0u64, 0u8);
            while i < end {
                tick += varlen(bytes, &mut i)?;
                let mut byte = *bytes.get(i).ok_or("truncated event")?;
                if byte & 0x80 != 0 {
                    i += 1;
                    if byte < 0xf0 {
                        status = byte;
                    }
                } else {
                    // Running status: this byte is the first data byte.
                    byte = status;
                }
                match byte {
                    0xff => {
                        i += 1; // meta type
                        let n = varlen(bytes, &mut i)? as usize;
                        i += n;
                    }
                    0xf0 | 0xf7 => {
                        let n = varlen(bytes, &mut i)? as usize;
                        i += n;
                    }
                    s if s >= 0x80 => {
                        let data_len = if matches!(s & 0xf0, 0xc0 | 0xd0) {
                            1
                        } else {
                            2
                        };
                        let d = bytes.get(i..i + data_len).ok_or("truncated data")?;
                        match s & 0xf0 {
                            0x90 if d[1] > 0 => {
                                sum.note_ons += 1;
                                sum.note_on_pitches.push(d[0]);
                            }
                            0x90 | 0x80 => {
                                sum.note_offs += 1;
                                sum.note_off_pitches.push(d[0]);
                            }
                            0xb0 => sum.controllers += 1,
                            _ => {}
                        }
                        i += data_len;
                    }
                    _ => return Err("data byte with no running status".into()),
                }
                sum.last_tick = sum.last_tick.max(tick);
            }
        }
        at = end;
    }
    Ok(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, amp: f32, n: usize, rate: u32) -> Vec<f32> {
        (0..n)
            .map(|i| {
                amp * (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(rate)).sin() as f32
            })
            .collect()
    }

    #[test]
    fn goertzel_recovers_amplitude() {
        let s = sine(1000.0, 0.125, 48_000, 48_000);
        let a = tone_amplitude(&s, 48_000, 1000.0);
        assert!((a - 0.125).abs() < 1e-4, "{a}");
        assert!(tone_amplitude(&s, 48_000, 3000.0) < 1e-4);
    }

    #[test]
    fn finds_dropout_and_trailing_silence() {
        let mut s = sine(1000.0, 0.5, 4_800, 48_000);
        s[1000..1200].fill(0.0);
        s.extend(std::iter::repeat_n(0.0, 480));
        let r = analyse_tone(&s, 48_000, 1000.0);
        assert_eq!(r.dropouts.len(), 1);
        assert!(r.dropouts[0].0 >= 1000 && r.dropouts[0].1 >= 48);
        assert!(r.trailing_silence >= 480);
        assert!(r.tone_purity > 0.9, "{}", r.tone_purity);
    }

    #[test]
    fn midi_summary_counts_notes_with_running_status() {
        let mut f = b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x01\xe0".to_vec();
        let trk: &[u8] = &[
            0x00, 0xff, 0x51, 0x03, 0x07, 0xa1, 0x20, // tempo meta
            0x00, 0x90, 60, 100, // note on
            0x60, 64, 90, // running status note on
            0x81, 0x40, 60, 0, // running status, velocity 0 = off
            0x10, 0x80, 64, 0, // note off
            0x00, 0xb0, 1, 64, // controller
            0x00, 0xff, 0x2f, 0x00, // end of track
        ];
        f.extend_from_slice(b"MTrk");
        f.extend_from_slice(&(trk.len() as u32).to_be_bytes());
        f.extend_from_slice(trk);
        let m = summarise_midi(&f).unwrap();
        assert_eq!((m.note_ons, m.note_offs, m.controllers), (2, 2, 1));
        assert_eq!(
            (m.note_on_pitches, m.note_off_pitches),
            (vec![60, 64], vec![60, 64])
        );
        assert_eq!(m.ticks_per_quarter, 480);
        assert_eq!(m.last_tick, 0x60 + 0xc0 + 0x10);
        assert!(summarise_midi(b"RIFF").is_err());
    }

    #[test]
    fn silence_is_reported_as_no_onset() {
        let r = analyse_tone(&[0.0; 1000], 48_000, 1000.0);
        assert!(r.onset.is_none() && r.rms == 0.0);
    }
}
