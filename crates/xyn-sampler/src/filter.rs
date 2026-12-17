//! Per-voice state-variable filter (trapezoidal, after Andrew Simper's
//! "linear trapezoidal integrated SVF"). Stable under fast modulation.

use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FilterKind {
    /// No filter; the voice is not touched.
    #[default]
    Off,
    /// 12 dB per octave low-pass.
    LowPass,
    /// 24 dB per octave low-pass: two stages in series.
    LowPass24,
    /// 12 dB per octave high-pass.
    HighPass,
    /// Band-pass with unity gain at the peak when resonance is 0.
    BandPass,
    /// Band-reject.
    Notch,
}

/// The voice filter. Mod X adds to the cutoff and mod Y to the resonance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Filter {
    pub kind: FilterKind,
    /// 0 to 1, mapped exponentially from 20 Hz to 20 kHz (capped below
    /// Nyquist).
    pub cutoff: f32,
    /// 0 to 1; 1 is close to self-oscillation.
    pub resonance: f32,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            kind: FilterKind::Off,
            cutoff: 1.0,
            resonance: 0.0,
        }
    }
}

impl Filter {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if (0.0..=1.0).contains(&self.cutoff) && (0.0..=1.0).contains(&self.resonance) {
            Ok(())
        } else {
            Err("filter cutoff and resonance must be within 0..=1")
        }
    }
}

/// Cutoff in hertz for a normalised position.
pub fn cutoff_hz(position: f64) -> f64 {
    20.0 * 1000f64.powf(position.clamp(0.0, 1.0))
}

#[derive(Clone, Copy, Debug, Default)]
struct Coefficients {
    a1: f64,
    a2: f64,
    a3: f64,
    k: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FilterState {
    /// Two stages, two channels, two integrators.
    ic: [[[f64; 2]; 2]; 2],
    key: (f64, f64),
    coefficients: Coefficients,
    primed: bool,
}

impl FilterState {
    /// Filter one stereo frame. Coefficients are recomputed only when the
    /// cutoff or resonance moved.
    pub(crate) fn process(
        &mut self,
        kind: FilterKind,
        cutoff: f64,
        resonance: f64,
        rate: f64,
        input: [f64; 2],
    ) -> [f64; 2] {
        if kind == FilterKind::Off {
            return input;
        }
        if !self.primed || self.key != (cutoff, resonance) {
            let hz = cutoff_hz(cutoff).min(rate * 0.49);
            let g = (PI * hz / rate).tan();
            let k = 2.0 - 1.96 * resonance.clamp(0.0, 1.0);
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            self.coefficients = Coefficients {
                a1,
                a2,
                a3: g * a2,
                k,
            };
            self.key = (cutoff, resonance);
            self.primed = true;
        }
        let stages = if kind == FilterKind::LowPass24 { 2 } else { 1 };
        let c = self.coefficients;
        let mut output = input;
        for stage in 0..stages {
            for (ch, sample) in output.iter_mut().enumerate() {
                let [ic1, ic2] = &mut self.ic[stage][ch];
                let v0 = *sample;
                let v3 = v0 - *ic2;
                let v1 = c.a1 * *ic1 + c.a2 * v3;
                let v2 = *ic2 + c.a2 * *ic1 + c.a3 * v3;
                *ic1 = 2.0 * v1 - *ic1;
                *ic2 = 2.0 * v2 - *ic2;
                *sample = match kind {
                    FilterKind::LowPass | FilterKind::LowPass24 => v2,
                    FilterKind::HighPass => v0 - c.k * v1 - v2,
                    FilterKind::BandPass => c.k * v1,
                    FilterKind::Notch => v0 - c.k * v1,
                    FilterKind::Off => v0,
                };
            }
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gain(kind: FilterKind, cutoff: f64, freq: f64) -> f64 {
        let rate = 46_000.0;
        let mut state = FilterState::default();
        let mut peak: f64 = 0.0;
        for n in 0..48_000 {
            let x = (2.0 * PI * freq * n as f64 / rate).sin();
            let y = state.process(kind, cutoff, 0.0, rate, [x, x])[0];
            if n > 24_000 {
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn low_pass_passes_lows_and_cuts_highs() {
        // Cutoff position 0.5 is about 632 Hz.
        assert!(gain(FilterKind::LowPass, 0.5, 100.0) > 0.95);
        assert!(gain(FilterKind::LowPass, 0.5, 6_000.0) < 0.03);
        assert!(gain(FilterKind::LowPass24, 0.5, 6_000.0) < 0.002);
    }

    #[test]
    fn high_pass_and_notch_behave() {
        assert!(gain(FilterKind::HighPass, 0.5, 100.0) < 0.05);
        assert!(gain(FilterKind::HighPass, 0.5, 6_000.0) > 0.95);
        assert!(gain(FilterKind::Notch, 0.5, cutoff_hz(0.5)) < 0.05);
        let band = gain(FilterKind::BandPass, 0.5, cutoff_hz(0.5));
        assert!((band - 1.0).abs() < 0.05, "{band}");
    }
}
