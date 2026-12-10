//! Per-voice modulation: envelopes with tension, LFOs and the targets they
//! drive (volume, pan, pitch, mod X and mod Y).

use std::{f64::consts::TAU, time::Duration};

use crate::zone::duration_frames;

/// Bend a segment's progress `x` in `0..=1`. Tension 0 is a straight line.
/// Positive tension starts slowly and finishes fast (`x^(4^t)`), negative
/// tension starts fast and settles slowly. Tension is clamped to `-1..=1`.
pub(crate) fn bend(x: f64, tension: f32) -> f64 {
    if tension == 0.0 {
        return x;
    }
    let tension = f64::from(tension.clamp(-1.0, 1.0));
    x.clamp(0.0, 1.0).powf(4f64.powf(tension))
}

/// Shape of a low-frequency oscillator, one cycle from phase 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LfoShape {
    /// Starts at 0 and rises.
    #[default]
    Sine,
    /// Starts at 0, peaks at a quarter cycle.
    Triangle,
    /// Rises from -1 to 1 over the cycle.
    Saw,
    /// 1 for the first half cycle, -1 for the second.
    Pulse,
}

/// A free-running LFO that restarts with each note.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lfo {
    pub enabled: bool,
    /// Depth from -1 to 1. Negative depth inverts the wave.
    pub amount: f32,
    pub shape: LfoShape,
    /// Cycles per second, above 0 and at most 100.
    pub rate_hz: f32,
    /// Silence before the LFO starts.
    pub delay: Duration,
    /// Linear fade-in of the depth after the delay.
    pub attack: Duration,
}

impl Default for Lfo {
    fn default() -> Self {
        Self {
            enabled: false,
            amount: 0.0,
            shape: LfoShape::Sine,
            rate_hz: 4.0,
            delay: Duration::ZERO,
            attack: Duration::ZERO,
        }
    }
}

/// An envelope that drives a target by `amount` times its level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModEnvelope {
    pub enabled: bool,
    /// Depth from -1 to 1.
    pub amount: f32,
    pub shape: crate::Envelope,
}

impl Default for ModEnvelope {
    fn default() -> Self {
        Self {
            enabled: false,
            amount: 0.0,
            shape: crate::Envelope::default(),
        }
    }
}

/// One modulation target: an envelope and an LFO, summed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModTarget {
    pub envelope: ModEnvelope,
    pub lfo: Lfo,
}

/// Modulation beyond the volume envelope. Every part is off by default, so a
/// default zone renders exactly as it did before modulation existed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Modulation {
    /// Tremolo on the voice level.
    pub volume_lfo: Lfo,
    /// Adds to the zone's pan, clamped to -1..=1.
    pub pan: ModTarget,
    /// Scaled by `pitch_range_semitones`.
    pub pitch: ModTarget,
    /// Adds to the filter cutoff (0..=1).
    pub mod_x: ModTarget,
    /// Adds to the filter resonance (0..=1).
    pub mod_y: ModTarget,
    /// Semitones reached by a pitch envelope or LFO at full depth, 0 to 48.
    pub pitch_range_semitones: f32,
}

impl Default for Modulation {
    fn default() -> Self {
        Self {
            volume_lfo: Lfo::default(),
            pan: ModTarget::default(),
            pitch: ModTarget::default(),
            mod_x: ModTarget::default(),
            mod_y: ModTarget::default(),
            pitch_range_semitones: 12.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct EnvelopeFrames {
    delay: u64,
    attack: u64,
    hold: u64,
    decay: u64,
    sustain: f64,
    pub(crate) release: u64,
    attack_tension: f32,
    decay_tension: f32,
    pub(crate) release_tension: f32,
}

impl EnvelopeFrames {
    pub(crate) fn new(envelope: crate::Envelope, sample_rate: u32) -> Result<Self, &'static str> {
        let frames = |duration| {
            duration_frames(duration, sample_rate).ok_or("envelope duration exceeds frame range")
        };
        let tensions = [
            envelope.attack_tension,
            envelope.decay_tension,
            envelope.release_tension,
        ];
        if !tensions.iter().all(|t| (-1.0..=1.0).contains(t)) {
            return Err("envelope tension must be within -1..=1");
        }
        Ok(Self {
            delay: frames(envelope.delay)?,
            attack: frames(envelope.attack)?,
            hold: frames(envelope.hold)?,
            decay: frames(envelope.decay)?,
            sustain: f64::from(envelope.sustain),
            release: frames(envelope.release)?,
            attack_tension: envelope.attack_tension,
            decay_tension: envelope.decay_tension,
            release_tension: envelope.release_tension,
        })
    }

    /// Level while the note is held, `age` frames after it started.
    pub(crate) fn level(&self, age: u64) -> f64 {
        if age < self.delay {
            return 0.0;
        }
        let age = age - self.delay;
        if age < self.attack {
            return bend(age as f64 / self.attack as f64, self.attack_tension);
        }
        let age = age - self.attack;
        if age < self.hold {
            return 1.0;
        }
        let age = age - self.hold;
        if age < self.decay {
            if self.decay_tension == 0.0 {
                return 1.0 - (1.0 - self.sustain) * age as f64 / self.decay as f64;
            }
            let x = bend(age as f64 / self.decay as f64, self.decay_tension);
            return 1.0 - (1.0 - self.sustain) * x;
        }
        self.sustain
    }

    /// Fraction of the release-start level left, given the linear fraction
    /// `remaining` from 1 down to 0.
    pub(crate) fn fall(remaining: f64, tension: f32) -> f64 {
        if tension == 0.0 {
            remaining
        } else {
            1.0 - bend(1.0 - remaining, tension)
        }
    }

    /// Level of a modulation envelope: held, or `released_at` frames into the
    /// note it was released and `age` is now.
    pub(crate) fn mod_level(&self, age: u64, released_at: Option<u64>) -> f64 {
        let Some(at) = released_at else {
            return self.level(age);
        };
        let start = self.level(at);
        let since = age.saturating_sub(at);
        if since >= self.release {
            return 0.0;
        }
        let remaining = (self.release - since) as f64 / self.release as f64;
        start * Self::fall(remaining, self.release_tension)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparedLfo {
    pub(crate) amount: f64,
    shape: LfoShape,
    cycles_per_frame: f64,
    delay: u64,
    attack: u64,
}

impl PreparedLfo {
    fn new(lfo: Lfo, rate: u32) -> Result<Option<Self>, &'static str> {
        if !lfo.enabled {
            return Ok(None);
        }
        if !(-1.0..=1.0).contains(&lfo.amount) || !(lfo.rate_hz > 0.0 && lfo.rate_hz <= 100.0) {
            return Err("LFO amount must be within -1..=1 and rate within 0..=100 Hz");
        }
        let frames = |d| duration_frames(d, rate).ok_or("LFO duration exceeds frame range");
        Ok(Some(Self {
            amount: f64::from(lfo.amount),
            shape: lfo.shape,
            cycles_per_frame: f64::from(lfo.rate_hz) / f64::from(rate),
            delay: frames(lfo.delay)?,
            attack: frames(lfo.attack)?,
        }))
    }

    /// Wave times depth, in `-|amount|..=|amount|`.
    pub(crate) fn value(&self, age: u64) -> f64 {
        let (wave, ramp) = self.parts(age);
        wave * ramp * self.amount
    }

    /// The raw wave in `-1..=1` and the delay-and-attack ramp in `0..=1`.
    pub(crate) fn parts(&self, age: u64) -> (f64, f64) {
        if age < self.delay {
            return (0.0, 0.0);
        }
        let age = age - self.delay;
        let ramp = if self.attack == 0 {
            1.0
        } else {
            (age as f64 / self.attack as f64).min(1.0)
        };
        let phase = (age as f64 * self.cycles_per_frame).fract();
        let wave = match self.shape {
            LfoShape::Sine => (TAU * phase).sin(),
            LfoShape::Triangle => {
                if phase < 0.25 {
                    4.0 * phase
                } else if phase < 0.75 {
                    2.0 - 4.0 * phase
                } else {
                    4.0 * phase - 4.0
                }
            }
            LfoShape::Saw => 2.0 * phase - 1.0,
            LfoShape::Pulse => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
        };
        (wave, ramp)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparedTarget {
    envelope: Option<(EnvelopeFrames, f64)>,
    lfo: Option<PreparedLfo>,
}

impl PreparedTarget {
    fn new(target: ModTarget, rate: u32) -> Result<Option<Self>, &'static str> {
        let envelope = if target.envelope.enabled {
            if !(-1.0..=1.0).contains(&target.envelope.amount)
                || !(0.0..=1.0).contains(&target.envelope.shape.sustain)
            {
                return Err("modulation envelope amount or sustain out of range");
            }
            Some((
                EnvelopeFrames::new(target.envelope.shape, rate)?,
                f64::from(target.envelope.amount),
            ))
        } else {
            None
        };
        let lfo = PreparedLfo::new(target.lfo, rate)?;
        Ok((envelope.is_some() || lfo.is_some()).then_some(Self { envelope, lfo }))
    }

    /// Sum of envelope level times depth and the LFO, roughly `-2..=2`.
    pub(crate) fn value(&self, age: u64, released_at: Option<u64>) -> f64 {
        let envelope = self.envelope.map_or(0.0, |(env, amount)| {
            env.mod_level(age, released_at) * amount
        });
        envelope + self.lfo.map_or(0.0, |lfo| lfo.value(age))
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparedModulation {
    pub(crate) volume_lfo: Option<PreparedLfo>,
    pub(crate) pan: Option<PreparedTarget>,
    pub(crate) pitch: Option<PreparedTarget>,
    pub(crate) mod_x: Option<PreparedTarget>,
    pub(crate) mod_y: Option<PreparedTarget>,
    pub(crate) pitch_range: f64,
}

impl PreparedModulation {
    pub(crate) fn new(modulation: Modulation, rate: u32) -> Result<Self, &'static str> {
        if !(0.0..=48.0).contains(&modulation.pitch_range_semitones) {
            return Err("pitch modulation range must be within 0..=48 semitones");
        }
        Ok(Self {
            volume_lfo: PreparedLfo::new(modulation.volume_lfo, rate)?,
            pan: PreparedTarget::new(modulation.pan, rate)?,
            pitch: PreparedTarget::new(modulation.pitch, rate)?,
            mod_x: PreparedTarget::new(modulation.mod_x, rate)?,
            mod_y: PreparedTarget::new(modulation.mod_y, rate)?,
            pitch_range: f64::from(modulation.pitch_range_semitones),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_tension_is_a_straight_line_and_tension_bends_both_ways() {
        assert_eq!(bend(0.3, 0.0), 0.3);
        assert!(bend(0.5, 1.0) < 0.1);
        assert!(bend(0.5, -1.0) > 0.8);
        assert_eq!(bend(1.0, 0.7), 1.0);
        assert_eq!(bend(0.0, -0.7), 0.0);
    }

    #[test]
    fn lfo_waits_for_its_delay_then_fades_in() {
        let lfo = PreparedLfo::new(
            Lfo {
                enabled: true,
                amount: 1.0,
                shape: LfoShape::Pulse,
                rate_hz: 1.0,
                delay: Duration::from_millis(10),
                attack: Duration::from_millis(10),
            },
            1000,
        )
        .unwrap()
        .unwrap();
        assert_eq!(lfo.value(5), 0.0);
        assert_eq!(lfo.value(15), 0.5);
        assert_eq!(lfo.value(25), 1.0);
        assert_eq!(lfo.value(10 + 600), -1.0);
    }

    #[test]
    fn mod_envelope_releases_from_its_current_level() {
        let env = EnvelopeFrames::new(
            crate::Envelope {
                attack: Duration::from_millis(10),
                sustain: 0.5,
                decay: Duration::from_millis(10),
                release: Duration::from_millis(10),
                ..crate::Envelope::default()
            },
            1000,
        )
        .unwrap();
        assert_eq!(env.mod_level(30, None), 0.5);
        assert_eq!(env.mod_level(35, Some(30)), 0.25);
        assert_eq!(env.mod_level(45, Some(30)), 0.0);
    }
}
