//! The channel settings window of an instrument track: the sampler's sample, its precomputed effects, time
//! stretch, trims, loop, keyboard, envelopes, LFOs and filter, laid out like a channel sampler's two pages.
//!
//! Every control here is a field of the Xyn Sampler (`crates/xyn-sampler`), and what the window draws comes from
//! that code: the waveform is the sample as the voices will read it ([`xyn_sampler::precompute`]), and the note
//! under it is what the sampler plays for a held root note ([`xyn_sampler::Sampler`]), worked out again after each
//! change. [`Channel::state`] gives the plug-in state the engine would load (the zone format of
//! `crates/xyn-plugin-wrap`). The session has no call that stores an instrument's sound yet (`instrument.set`,
//! Codex 2's prompt 41a), so the settings live in this window until it does, and the window says so.
//!
//! Like [`crate::rack`], this turns state into plain shapes and says what a point is on, with no toolkit in it.

use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde_json::{Value, json};
use xyn_sampler::{
    Channels, Declick, Envelope, Event, Filter, FilterKind, Lfo, LfoShape, LoopMode, Message,
    ModEnvelope, ModTarget, Modulation, Sampler, SamplerConfig, SamplerZone, SourceEffects,
    StretchMode, TimeStretch, TriggerMode,
};

use crate::hint::Hint;
use crate::mixer::Mixer;
use crate::paint::{Anchor, Colour, Design, Face, Rect, Shape, Sheet};

/// The window's size.
pub const WIDTH: f32 = 560.0;
pub const HEIGHT: f32 = 530.0;
pub const TITLE: f32 = 26.0;
const TABS: f32 = 26.0;
const BODY: f32 = TITLE + TABS + 8.0;
const KNOB: f32 = 28.0;
/// The note the preview plays: held this long, then released, at the root key.
const PREVIEW_HOLD: f64 = 1.5;
const PREVIEW_TOTAL: f64 = 2.5;
const PREVIEW_RATE: u32 = 48_000;

/// The window's two pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Sample,
    Envelope,
}

/// What the envelope page's controls drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Volume,
    Pan,
    ModX,
    ModY,
    Pitch,
}

impl Target {
    pub const ALL: [Self; 5] = [Self::Volume, Self::Pan, Self::ModX, Self::ModY, Self::Pitch];

    fn index(self) -> usize {
        self as usize
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Volume => "Volume",
            Self::Pan => "Panning",
            Self::ModX => "Mod X (cutoff)",
            Self::ModY => "Mod Y (resonance)",
            Self::Pitch => "Pitch",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Self::Volume => "VOL",
            Self::Pan => "PAN",
            Self::ModX => "MOD X",
            Self::ModY => "MOD Y",
            Self::Pitch => "PITCH",
        }
    }
}

/// A control of the window. The envelope and LFO controls act on the chosen [`Target`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Declick,
    StretchMode,
    StretchPitch,
    StretchMul,
    StretchTime,
    RemoveDc,
    Normalize,
    Reverse,
    Polarity,
    SwapStereo,
    FadeIn,
    FadeOut,
    Crossfade,
    TrimSilence,
    Length,
    LoopOn,
    PingPong,
    StartOffset,
    Root,
    Coarse,
    Fine,
    EnvOn,
    Delay,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    AttackTension,
    DecayTension,
    ReleaseTension,
    EnvAmount,
    LfoOn,
    LfoShape,
    LfoAmount,
    LfoSpeed,
    LfoDelay,
    LfoAttack,
    FilterKind,
    Cutoff,
    Resonance,
    PitchRange,
}

/// How a control is worked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Dragged up and down, scrolled, double-clicked to its default.
    Knob,
    /// Clicked on and off.
    Toggle,
    /// Clicked through its options (right-click goes back).
    Choice(&'static [&'static str]),
}

/// How a knob's travel maps to its value.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Curve {
    Linear,
    /// Fine at the bottom, for times.
    Square,
    /// Equal ratios per turn, for multipliers and rates. `min` must be above zero.
    Log,
}

#[derive(Debug, Clone, Copy)]
pub struct Spec {
    pub name: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    min: f32,
    max: f32,
    /// One scroll notch, in the value's own unit.
    step: f32,
    curve: Curve,
    unit: Unit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Unit {
    Ms,
    Cents,
    Semitones,
    Times,
    Percent,
    Fraction,
    Bipolar,
    Hz,
    Note,
    Level,
    None,
}

const DECLICK: &[&str] = &["GENERIC", "TRANSIENT", "SMOOTH", "OFF"];
const STRETCH: &[&str] = &["RESAMPLE", "STRETCH"];
const SHAPES: &[&str] = &["SINE", "TRIANGLE", "SAW", "PULSE"];
const FILTERS: &[&str] = &["OFF", "LP 12", "LP 24", "HP 12", "BAND", "NOTCH"];

impl Control {
    pub fn spec(self) -> Spec {
        use Control as C;
        let knob = |name, label, min, max, step, curve, unit| Spec {
            name,
            label,
            kind: Kind::Knob,
            min,
            max,
            step,
            curve,
            unit,
        };
        let toggle = |name, label| Spec {
            name,
            label,
            kind: Kind::Toggle,
            min: 0.0,
            max: 1.0,
            step: 1.0,
            curve: Curve::Linear,
            unit: Unit::None,
        };
        let choice = |name, label, options: &'static [&'static str]| Spec {
            name,
            label,
            kind: Kind::Choice(options),
            min: 0.0,
            max: (options.len() - 1) as f32,
            step: 1.0,
            curve: Curve::Linear,
            unit: Unit::None,
        };
        let ms = |name, label, max| knob(name, label, 0.0, max, 10.0, Curve::Square, Unit::Ms);
        let bipolar =
            |name, label| knob(name, label, -1.0, 1.0, 0.05, Curve::Linear, Unit::Bipolar);
        match self {
            C::Declick => choice("Declicking mode", "DECLICK", DECLICK),
            C::StretchMode => choice("Time stretch mode", "MODE", STRETCH),
            C::StretchPitch => knob(
                "Stretch pitch",
                "PITCH",
                -1200.0,
                1200.0,
                100.0,
                Curve::Linear,
                Unit::Cents,
            ),
            C::StretchMul => knob(
                "Stretch length multiplier",
                "MUL",
                0.25,
                4.0,
                0.05,
                Curve::Log,
                Unit::Times,
            ),
            C::StretchTime => ms("Stretch to time", "TIME", 30_000.0),
            C::RemoveDc => toggle("Remove DC offset", "DC"),
            C::Normalize => toggle("Normalize", "NORM"),
            C::Reverse => toggle("Reverse", "REV"),
            C::Polarity => toggle("Reverse polarity", "POL"),
            C::SwapStereo => toggle("Swap stereo", "SWAP"),
            C::FadeIn => ms("Fade in", "IN", 2_000.0),
            C::FadeOut => ms("Fade out", "OUT", 2_000.0),
            C::Crossfade => ms("Loop crossfade", "XFADE", 500.0),
            C::TrimSilence => knob(
                "Trim silence below",
                "TRIM",
                0.0,
                0.25,
                0.005,
                Curve::Square,
                Unit::Level,
            ),
            C::Length => knob(
                "Length",
                "LENGTH",
                0.01,
                1.0,
                0.01,
                Curve::Linear,
                Unit::Percent,
            ),
            C::LoopOn => toggle("Use loop points", "LOOP"),
            C::PingPong => toggle("Ping-pong loop", "PONG"),
            C::StartOffset => knob(
                "Start offset",
                "START",
                0.0,
                0.99,
                0.01,
                Curve::Linear,
                Unit::Fraction,
            ),
            C::Root => knob(
                "Root note",
                "ROOT",
                0.0,
                127.0,
                1.0,
                Curve::Linear,
                Unit::Note,
            ),
            C::Coarse => knob(
                "Coarse tune",
                "COARSE",
                -24.0,
                24.0,
                1.0,
                Curve::Linear,
                Unit::Semitones,
            ),
            C::Fine => knob(
                "Fine tune",
                "FINE",
                -100.0,
                100.0,
                1.0,
                Curve::Linear,
                Unit::Cents,
            ),
            C::EnvOn => toggle("Envelope on", "ENV"),
            C::Delay => ms("Envelope delay", "DEL", 10_000.0),
            C::Attack => ms("Envelope attack", "ATT", 10_000.0),
            C::Hold => ms("Envelope hold", "HOLD", 10_000.0),
            C::Decay => ms("Envelope decay", "DEC", 10_000.0),
            C::Sustain => knob(
                "Envelope sustain",
                "SUS",
                0.0,
                1.0,
                0.01,
                Curve::Linear,
                Unit::Percent,
            ),
            C::Release => ms("Envelope release", "REL", 10_000.0),
            C::AttackTension => bipolar("Attack tension", "A-TEN"),
            C::DecayTension => bipolar("Decay tension", "D-TEN"),
            C::ReleaseTension => bipolar("Release tension", "R-TEN"),
            C::EnvAmount => bipolar("Envelope amount", "AMT"),
            C::LfoOn => toggle("LFO on", "LFO"),
            C::LfoShape => choice("LFO shape", "SHAPE", SHAPES),
            C::LfoAmount => bipolar("LFO amount", "AMT"),
            C::LfoSpeed => knob("LFO speed", "SPEED", 0.05, 30.0, 0.1, Curve::Log, Unit::Hz),
            C::LfoDelay => ms("LFO delay", "DEL", 5_000.0),
            C::LfoAttack => ms("LFO attack", "ATT", 5_000.0),
            C::FilterKind => choice("Filter type", "FILTER", FILTERS),
            C::Cutoff => knob(
                "Filter cutoff (mod X)",
                "CUT",
                0.0,
                1.0,
                0.01,
                Curve::Linear,
                Unit::Hz,
            ),
            C::Resonance => knob(
                "Filter resonance (mod Y)",
                "RES",
                0.0,
                1.0,
                0.01,
                Curve::Linear,
                Unit::Percent,
            ),
            C::PitchRange => knob(
                "Pitch modulation range",
                "RANGE",
                0.0,
                48.0,
                1.0,
                Curve::Linear,
                Unit::Semitones,
            ),
        }
    }
}

impl Spec {
    /// Where on its travel (0 to 1) a value sits.
    pub fn position(&self, value: f32) -> f32 {
        let span = self.max - self.min;
        let x = match self.curve {
            Curve::Linear => (value - self.min) / span,
            Curve::Square => ((value - self.min) / span).max(0.0).sqrt(),
            Curve::Log => (value / self.min).ln() / (self.max / self.min).ln(),
        };
        x.clamp(0.0, 1.0)
    }

    /// The value at a point of the travel.
    pub fn value_at(&self, position: f32) -> f32 {
        let p = position.clamp(0.0, 1.0);
        match self.curve {
            Curve::Linear => self.min + p * (self.max - self.min),
            Curve::Square => self.min + p * p * (self.max - self.min),
            Curve::Log => self.min * (self.max / self.min).powf(p),
        }
    }

    /// The value one scroll notch up (`notches` > 0) or down.
    pub fn stepped(&self, value: f32, notches: f32) -> f32 {
        let next = match self.curve {
            Curve::Log => value * (1.0 + self.step).powf(notches),
            _ => value + self.step * notches,
        };
        self.clamp(next)
    }

    pub fn clamp(&self, value: f32) -> f32 {
        let value = value.clamp(self.min, self.max);
        if matches!(self.kind, Kind::Knob) && matches!(self.unit, Unit::Note | Unit::Semitones) {
            value.round()
        } else if matches!(self.kind, Kind::Knob) {
            value
        } else {
            value.round()
        }
    }

    /// The value as the hint line says it.
    pub fn words(&self, value: f32) -> String {
        match self.kind {
            Kind::Toggle => return if value >= 0.5 { "On" } else { "Off" }.to_owned(),
            Kind::Choice(options) => {
                return options[(value.round() as usize).min(options.len() - 1)].to_owned();
            }
            Kind::Knob => {}
        }
        match self.unit {
            Unit::Ms if self.name == "Stretch to time" && value < 1.0 => "Off".to_owned(),
            Unit::Ms if value >= 1000.0 => format!("{:.2} s", value / 1000.0),
            Unit::Ms => format!("{value:.0} ms"),
            Unit::Cents => format!("{value:+.0} cents"),
            Unit::Semitones => format!("{value:+.0} semitones"),
            Unit::Times => format!("× {value:.2}"),
            Unit::Percent => format!("{:.0}%", value * 100.0),
            Unit::Fraction => format!("{:.0}% in", value * 100.0),
            Unit::Bipolar => format!("{:+.0}%", value * 100.0),
            Unit::Hz if self.name.starts_with("Filter") => {
                let hz = xyn_sampler::cutoff_hz(f64::from(value));
                if hz >= 1000.0 {
                    format!("{:.1} kHz", hz / 1000.0)
                } else {
                    format!("{hz:.0} Hz")
                }
            }
            Unit::Hz => format!("{value:.2} Hz"),
            Unit::Note => note_name(value.round() as u8),
            Unit::Level if value <= 0.0 => "Off".to_owned(),
            Unit::Level => format!("{:.0} dB", 20.0 * value.log10()),
            Unit::None => format!("{value}"),
        }
    }
}

/// A MIDI key as the piano roll names it: key 60 is C5.
pub fn note_name(key: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!("{}{}", NAMES[usize::from(key % 12)], key / 12)
}

/// One envelope's settings, in milliseconds and fractions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnvSettings {
    pub on: bool,
    pub delay: f32,
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    pub tension: [f32; 3],
    pub amount: f32,
}

impl EnvSettings {
    fn volume() -> Self {
        Self {
            on: true,
            delay: 0.0,
            attack: 0.0,
            hold: 0.0,
            decay: 0.0,
            sustain: 1.0,
            release: 10.0,
            tension: [0.0; 3],
            amount: 1.0,
        }
    }

    fn modulation() -> Self {
        Self {
            on: false,
            delay: 0.0,
            attack: 0.0,
            hold: 0.0,
            decay: 500.0,
            sustain: 0.5,
            release: 300.0,
            tension: [0.0; 3],
            amount: 0.0,
        }
    }

    fn envelope(&self) -> Envelope {
        let ms = |v: f32| Duration::from_secs_f32(v.max(0.0) / 1000.0);
        Envelope {
            delay: ms(self.delay),
            attack: ms(self.attack),
            hold: ms(self.hold),
            decay: ms(self.decay),
            sustain: self.sustain,
            release: ms(self.release),
            attack_tension: self.tension[0],
            decay_tension: self.tension[1],
            release_tension: self.tension[2],
        }
    }

    fn state(&self) -> Value {
        json!({
            "delay_ms": self.delay.round() as u64, "attack_ms": self.attack.round() as u64,
            "hold_ms": self.hold.round() as u64, "decay_ms": self.decay.round() as u64,
            "sustain": self.sustain, "release_ms": self.release.round() as u64,
            "attack_tension": self.tension[0], "decay_tension": self.tension[1],
            "release_tension": self.tension[2],
        })
    }
}

/// One LFO's settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LfoSettings {
    pub on: bool,
    pub shape: u8,
    pub amount: f32,
    pub speed: f32,
    pub delay: f32,
    pub attack: f32,
}

impl Default for LfoSettings {
    fn default() -> Self {
        Self {
            on: false,
            shape: 0,
            amount: 0.5,
            speed: 4.0,
            delay: 0.0,
            attack: 0.0,
        }
    }
}

impl LfoSettings {
    fn lfo(&self) -> Lfo {
        Lfo {
            enabled: self.on,
            amount: self.amount,
            shape: [
                LfoShape::Sine,
                LfoShape::Triangle,
                LfoShape::Saw,
                LfoShape::Pulse,
            ][usize::from(self.shape.min(3))],
            rate_hz: self.speed,
            delay: Duration::from_secs_f32(self.delay / 1000.0),
            attack: Duration::from_secs_f32(self.attack / 1000.0),
        }
    }

    fn state(&self) -> Value {
        json!({
            "amount": self.amount,
            "shape": (["sine", "triangle", "saw", "pulse"][usize::from(self.shape.min(3))]),
            "rate_hz": self.speed, "delay_ms": self.delay.round() as u64,
            "attack_ms": self.attack.round() as u64,
        })
    }
}

/// Every setting of the window. Trims, loop points and the start offset are fractions of the sample, so they
/// keep their place when the sample is stretched.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub declick: u8,
    pub stretch_mode: u8,
    pub stretch_pitch: f32,
    pub stretch_mul: f32,
    pub stretch_time: f32,
    pub remove_dc: bool,
    pub normalize: bool,
    pub reverse: bool,
    pub polarity: bool,
    pub swap_stereo: bool,
    pub fade_in: f32,
    pub fade_out: f32,
    pub crossfade: f32,
    pub trim_silence: f32,
    pub length: f32,
    pub trim: (f32, f32),
    pub loop_on: bool,
    pub loop_points: (f32, f32),
    pub ping_pong: bool,
    pub start_offset: f32,
    pub root: f32,
    pub coarse: f32,
    pub fine: f32,
    pub envelopes: [EnvSettings; 5],
    pub lfos: [LfoSettings; 5],
    pub filter: u8,
    pub cutoff: f32,
    pub resonance: f32,
    pub pitch_range: f32,
}

impl Default for Settings {
    fn default() -> Self {
        let mut envelopes = [EnvSettings::modulation(); 5];
        envelopes[Target::Volume.index()] = EnvSettings::volume();
        Self {
            declick: 0,
            stretch_mode: 0,
            stretch_pitch: 0.0,
            stretch_mul: 1.0,
            stretch_time: 0.0,
            remove_dc: false,
            normalize: false,
            reverse: false,
            polarity: false,
            swap_stereo: false,
            fade_in: 0.0,
            fade_out: 0.0,
            crossfade: 0.0,
            trim_silence: 0.0,
            length: 1.0,
            trim: (0.0, 1.0),
            loop_on: false,
            loop_points: (0.25, 0.75),
            ping_pong: false,
            start_offset: 0.0,
            root: 60.0,
            coarse: 0.0,
            fine: 0.0,
            envelopes,
            lfos: [LfoSettings::default(); 5],
            filter: 0,
            cutoff: 1.0,
            resonance: 0.0,
            pitch_range: 12.0,
        }
    }
}

impl Settings {
    /// A control's value, for the chosen target where it has one.
    pub fn get(&self, control: Control, target: Target) -> f32 {
        use Control as C;
        let env = &self.envelopes[target.index()];
        let lfo = &self.lfos[target.index()];
        let flag = |b: bool| if b { 1.0 } else { 0.0 };
        match control {
            C::Declick => f32::from(self.declick),
            C::StretchMode => f32::from(self.stretch_mode),
            C::StretchPitch => self.stretch_pitch,
            C::StretchMul => self.stretch_mul,
            C::StretchTime => self.stretch_time,
            C::RemoveDc => flag(self.remove_dc),
            C::Normalize => flag(self.normalize),
            C::Reverse => flag(self.reverse),
            C::Polarity => flag(self.polarity),
            C::SwapStereo => flag(self.swap_stereo),
            C::FadeIn => self.fade_in,
            C::FadeOut => self.fade_out,
            C::Crossfade => self.crossfade,
            C::TrimSilence => self.trim_silence,
            C::Length => self.length,
            C::LoopOn => flag(self.loop_on),
            C::PingPong => flag(self.ping_pong),
            C::StartOffset => self.start_offset,
            C::Root => self.root,
            C::Coarse => self.coarse,
            C::Fine => self.fine,
            C::EnvOn => flag(env.on),
            C::Delay => env.delay,
            C::Attack => env.attack,
            C::Hold => env.hold,
            C::Decay => env.decay,
            C::Sustain => env.sustain,
            C::Release => env.release,
            C::AttackTension => env.tension[0],
            C::DecayTension => env.tension[1],
            C::ReleaseTension => env.tension[2],
            C::EnvAmount => env.amount,
            C::LfoOn => flag(lfo.on),
            C::LfoShape => f32::from(lfo.shape),
            C::LfoAmount => lfo.amount,
            C::LfoSpeed => lfo.speed,
            C::LfoDelay => lfo.delay,
            C::LfoAttack => lfo.attack,
            C::FilterKind => f32::from(self.filter),
            C::Cutoff => self.cutoff,
            C::Resonance => self.resonance,
            C::PitchRange => self.pitch_range,
        }
    }

    /// Set a control, clamped to its range. The volume envelope cannot be switched off and has no amount.
    pub fn set(&mut self, control: Control, target: Target, value: f32) {
        use Control as C;
        let value = control.spec().clamp(value);
        let on = value >= 0.5;
        let index = value.round() as u8;
        let volume = target == Target::Volume;
        let env = &mut self.envelopes[target.index()];
        let lfo = &mut self.lfos[target.index()];
        match control {
            C::Declick => self.declick = index,
            C::StretchMode => self.stretch_mode = index,
            C::StretchPitch => self.stretch_pitch = value,
            C::StretchMul => self.stretch_mul = value,
            C::StretchTime => self.stretch_time = if value < 1.0 { 0.0 } else { value },
            C::RemoveDc => self.remove_dc = on,
            C::Normalize => self.normalize = on,
            C::Reverse => self.reverse = on,
            C::Polarity => self.polarity = on,
            C::SwapStereo => self.swap_stereo = on,
            C::FadeIn => self.fade_in = value,
            C::FadeOut => self.fade_out = value,
            C::Crossfade => self.crossfade = value,
            C::TrimSilence => self.trim_silence = value,
            C::Length => self.length = value,
            C::LoopOn => self.loop_on = on,
            C::PingPong => self.ping_pong = on,
            C::StartOffset => self.start_offset = value,
            C::Root => self.root = value,
            C::Coarse => self.coarse = value,
            C::Fine => self.fine = value,
            C::EnvOn => env.on = on || volume,
            C::Delay => env.delay = value,
            C::Attack => env.attack = value,
            C::Hold => env.hold = value,
            C::Decay => env.decay = value,
            C::Sustain => env.sustain = value,
            C::Release => env.release = value,
            C::AttackTension => env.tension[0] = value,
            C::DecayTension => env.tension[1] = value,
            C::ReleaseTension => env.tension[2] = value,
            C::EnvAmount if volume => {}
            C::EnvAmount => env.amount = value,
            C::LfoOn => lfo.on = on,
            C::LfoShape => lfo.shape = index,
            C::LfoAmount => lfo.amount = value,
            C::LfoSpeed => lfo.speed = value,
            C::LfoDelay => lfo.delay = value,
            C::LfoAttack => lfo.attack = value,
            C::FilterKind => self.filter = index,
            C::Cutoff => self.cutoff = value,
            C::Resonance => self.resonance = value,
            C::PitchRange => self.pitch_range = value,
        }
    }

    /// The control's default, for the chosen target.
    pub fn default_of(control: Control, target: Target) -> f32 {
        Self::default().get(control, target)
    }

    /// The loop points kept inside the trim, start before end, whatever order the markers were dragged in.
    pub fn loop_span(&self) -> (f32, f32) {
        let (t0, t1) = (self.trim.0.min(self.trim.1), self.trim.0.max(self.trim.1));
        let start = self.loop_points.0.max(t0).min(t1);
        let end = self.loop_points.1.max(start).min(t1);
        (start, end)
    }

    fn frames(&self, frames: usize) -> ((usize, usize), Option<(usize, usize)>) {
        let at = |f: f32| ((f * frames as f32).round() as usize).min(frames);
        let start = at(self.trim.0).min(frames - 1);
        let end = at(self.trim.1).clamp(start + 1, frames);
        let points = self.loop_on.then(|| {
            let ls = at(self.loop_points.0).clamp(start, end - 1);
            let le = at(self.loop_points.1).clamp(ls + 1, end);
            (ls, le)
        });
        ((start, end), points)
    }

    fn effects(&self) -> SourceEffects {
        let ms = |v: f32| Duration::from_secs_f32(v.max(0.0) / 1000.0);
        SourceEffects {
            remove_dc: self.remove_dc,
            swap_stereo: self.swap_stereo,
            reverse_polarity: self.polarity,
            stretch: TimeStretch {
                mode: if self.stretch_mode == 1 {
                    StretchMode::Stretch
                } else {
                    StretchMode::Resample
                },
                pitch_cents: self.stretch_pitch,
                multiplier: self.stretch_mul,
                time: (self.stretch_time >= 1.0).then(|| ms(self.stretch_time)),
            },
            normalize: self.normalize,
            fade_in: ms(self.fade_in),
            fade_out: ms(self.fade_out),
            loop_crossfade: if self.loop_on {
                ms(self.crossfade)
            } else {
                Duration::ZERO
            },
            trim_silence: self.trim_silence,
            length: self.length,
        }
    }

    fn target(&self, target: Target) -> ModTarget {
        let env = &self.envelopes[target.index()];
        ModTarget {
            envelope: ModEnvelope {
                enabled: env.on,
                amount: env.amount,
                shape: env.envelope(),
            },
            lfo: self.lfos[target.index()].lfo(),
        }
    }

    /// The sampler zone these settings make of a sample.
    pub fn zone(&self, sample: &Sample) -> SamplerZone {
        let mut zone = SamplerZone::new(Arc::clone(&sample.pcm), sample.channels, sample.rate);
        let ((start, end), points) = self.frames(sample.frames());
        zone.trim = start..end;
        zone.root_key = self.root as u8;
        zone.coarse_semitones = self.coarse as i16;
        zone.fine_cents = self.fine;
        zone.reverse = self.reverse;
        zone.mode = TriggerMode::Gated;
        zone.loop_points = points.map(|(s, e)| s..e);
        zone.loop_mode = if self.ping_pong && points.is_some() {
            LoopMode::PingPong
        } else {
            LoopMode::Forward
        };
        zone.declick = [
            Declick::Generic,
            Declick::Transient,
            Declick::Smooth,
            Declick::Off,
        ][usize::from(self.declick.min(3))];
        zone.start_offset = self.start_offset;
        zone.envelope = self.envelopes[Target::Volume.index()].envelope();
        zone.effects = self.effects();
        zone.modulation = Modulation {
            volume_lfo: self.lfos[Target::Volume.index()].lfo(),
            pan: self.target(Target::Pan),
            pitch: self.target(Target::Pitch),
            mod_x: self.target(Target::ModX),
            mod_y: self.target(Target::ModY),
            pitch_range_semitones: self.pitch_range,
        };
        zone.filter = Filter {
            kind: [
                FilterKind::Off,
                FilterKind::LowPass,
                FilterKind::LowPass24,
                FilterKind::HighPass,
                FilterKind::BandPass,
                FilterKind::Notch,
            ][usize::from(self.filter.min(5))],
            cutoff: self.cutoff,
            resonance: self.resonance,
        };
        zone
    }

    /// The zone as the Xyn Sampler plug-in's state holds it (`crates/xyn-plugin-wrap/src/state.rs`).
    pub fn state(&self, sample: &Sample) -> Value {
        let ((start, end), points) = self.frames(sample.frames());
        let target = |t: Target| {
            let env = &self.envelopes[t.index()];
            let lfo = &self.lfos[t.index()];
            let mut out = json!({});
            if env.on {
                let mut shape = env.state();
                shape["amount"] = json!(env.amount);
                out["envelope"] = shape;
            }
            if lfo.on {
                out["lfo"] = lfo.state();
            }
            out
        };
        let mut effects = json!({
            "remove_dc": self.remove_dc, "swap_stereo": self.swap_stereo,
            "reverse_polarity": self.polarity, "normalize": self.normalize,
            "fade_in_ms": self.fade_in.round() as u64, "fade_out_ms": self.fade_out.round() as u64,
            "loop_crossfade_ms": if self.loop_on { self.crossfade.round() as u64 } else { 0 },
            "trim_silence": self.trim_silence, "length": self.length,
        });
        if self.stretch_pitch != 0.0 || self.stretch_mul != 1.0 || self.stretch_time >= 1.0 {
            effects["stretch"] = json!({
                "mode": if self.stretch_mode == 1 { "stretch" } else { "resample" },
                "pitch_cents": self.stretch_pitch, "multiplier": self.stretch_mul,
                "time_ms": (self.stretch_time >= 1.0).then(|| self.stretch_time.round() as u64),
            });
        }
        let volume_lfo = &self.lfos[Target::Volume.index()];
        let mut modulation = json!({
            "pan": target(Target::Pan), "pitch": target(Target::Pitch),
            "mod_x": target(Target::ModX), "mod_y": target(Target::ModY),
            "pitch_range_semitones": self.pitch_range,
        });
        if volume_lfo.on {
            modulation["volume_lfo"] = volume_lfo.state();
        }
        json!({
            "asset": sample.path, "sha256": sample.sha256,
            "root_key": self.root as u8, "coarse_semitones": self.coarse as i16,
            "fine_cents": self.fine, "trim": [start, end], "reverse": self.reverse,
            "gated": true, "loop_points": points.map(|(s, e)| [s, e]), "ping_pong": self.ping_pong && points.is_some(),
            "start_offset": self.start_offset,
            "declick": (["generic", "transient", "smooth", "off"][usize::from(self.declick.min(3))]),
            "envelope": self.envelopes[Target::Volume.index()].state(),
            "effects": effects, "modulation": modulation,
            "filter": {
                "kind": (["off", "low_pass", "low_pass_24", "high_pass", "band_pass", "notch"][usize::from(self.filter.min(5))]),
                "cutoff": self.cutoff, "resonance": self.resonance,
            },
        })
    }
}

impl EnvSettings {
    fn read(&mut self, state: &Value) {
        let ms = |key: &str, now: f32| state[key].as_f64().map_or(now, |v| v as f32);
        self.delay = ms("delay_ms", self.delay);
        self.attack = ms("attack_ms", self.attack);
        self.hold = ms("hold_ms", self.hold);
        self.decay = ms("decay_ms", self.decay);
        self.sustain = ms("sustain", self.sustain);
        self.release = ms("release_ms", self.release);
        for (i, key) in ["attack_tension", "decay_tension", "release_tension"]
            .iter()
            .enumerate()
        {
            self.tension[i] = ms(key, self.tension[i]);
        }
    }
}

impl LfoSettings {
    fn read(&mut self, state: &Value) {
        let number = |key: &str, now: f32| state[key].as_f64().map_or(now, |v| v as f32);
        self.on = true;
        self.amount = number("amount", self.amount);
        self.speed = number("rate_hz", self.speed);
        self.delay = number("delay_ms", self.delay);
        self.attack = number("attack_ms", self.attack);
        if let Some(at) = ["sine", "triangle", "saw", "pulse"]
            .iter()
            .position(|name| state["shape"] == *name)
        {
            self.shape = at as u8;
        }
    }
}

impl Settings {
    /// The settings a saved zone (the plug-in's shape, as `instrument.set` keeps it) holds, for a sample `frames`
    /// long. What the zone leaves out keeps the window's default, as it does the plug-in's.
    pub fn from_state(zone: &Value, frames: usize) -> Self {
        let mut s = Self::default();
        let number = |v: &Value, now: f32| v.as_f64().map_or(now, |v| v as f32);
        let fraction = |v: &Value| {
            v.as_u64()
                .map(|f| (f as f32 / frames.max(1) as f32).min(1.0))
        };
        s.root = number(&zone["root_key"], s.root);
        s.coarse = number(&zone["coarse_semitones"], s.coarse);
        s.fine = number(&zone["fine_cents"], s.fine);
        if let (Some(a), Some(b)) = (fraction(&zone["trim"][0]), fraction(&zone["trim"][1])) {
            s.trim = (a, b);
        }
        s.reverse = zone["reverse"].as_bool().unwrap_or(false);
        if let (Some(a), Some(b)) = (
            fraction(&zone["loop_points"][0]),
            fraction(&zone["loop_points"][1]),
        ) {
            s.loop_on = true;
            s.loop_points = (a, b);
        }
        s.ping_pong = zone["ping_pong"].as_bool().unwrap_or(false);
        s.start_offset = number(&zone["start_offset"], s.start_offset);
        if let Some(at) = ["generic", "transient", "smooth", "off"]
            .iter()
            .position(|name| zone["declick"] == *name)
        {
            s.declick = at as u8;
        }
        if zone["envelope"].is_object() {
            s.envelopes[Target::Volume.index()].read(&zone["envelope"]);
        }
        let fx = &zone["effects"];
        let flag = |key: &str| fx[key].as_bool().unwrap_or(false);
        s.remove_dc = flag("remove_dc");
        s.swap_stereo = flag("swap_stereo");
        s.polarity = flag("reverse_polarity");
        s.normalize = flag("normalize");
        s.fade_in = number(&fx["fade_in_ms"], s.fade_in);
        s.fade_out = number(&fx["fade_out_ms"], s.fade_out);
        s.crossfade = number(&fx["loop_crossfade_ms"], s.crossfade);
        s.trim_silence = number(&fx["trim_silence"], s.trim_silence);
        s.length = number(&fx["length"], s.length);
        let stretch = &fx["stretch"];
        s.stretch_mode = u8::from(stretch["mode"] == "stretch");
        s.stretch_pitch = number(&stretch["pitch_cents"], s.stretch_pitch);
        s.stretch_mul = number(&stretch["multiplier"], s.stretch_mul);
        s.stretch_time = number(&stretch["time_ms"], s.stretch_time);
        let modulation = &zone["modulation"];
        if modulation["volume_lfo"].is_object() {
            s.lfos[Target::Volume.index()].read(&modulation["volume_lfo"]);
        }
        s.pitch_range = number(&modulation["pitch_range_semitones"], s.pitch_range);
        for (target, key) in [
            (Target::Pan, "pan"),
            (Target::Pitch, "pitch"),
            (Target::ModX, "mod_x"),
            (Target::ModY, "mod_y"),
        ] {
            let held = &modulation[key];
            if held["envelope"].is_object() {
                let env = &mut s.envelopes[target.index()];
                env.on = true;
                env.read(&held["envelope"]);
                env.amount = number(&held["envelope"]["amount"], env.amount);
            }
            if held["lfo"].is_object() {
                s.lfos[target.index()].read(&held["lfo"]);
            }
        }
        let filter = &zone["filter"];
        if let Some(at) = [
            "off",
            "low_pass",
            "low_pass_24",
            "high_pass",
            "band_pass",
            "notch",
        ]
        .iter()
        .position(|name| filter["kind"] == *name)
        {
            s.filter = at as u8;
        }
        s.cutoff = number(&filter["cutoff"], s.cutoff);
        s.resonance = number(&filter["resonance"], s.resonance);
        s
    }
}

/// The zone fields the window sets; the rest of a saved zone is kept as it is.
const WINDOW_FIELDS: &[&str] = &[
    "sha256",
    "root_key",
    "coarse_semitones",
    "fine_cents",
    "trim",
    "reverse",
    "gated",
    "loop_points",
    "ping_pong",
    "start_offset",
    "declick",
    "envelope",
    "effects",
    "modulation",
    "filter",
];

/// A sample registered in the project, decoded.
#[derive(Debug, Clone)]
pub struct Sample {
    pub name: String,
    pub path: PathBuf,
    pub sha256: String,
    pub pcm: Arc<[f32]>,
    pub channels: Channels,
    pub rate: u32,
}

impl Sample {
    pub fn frames(&self) -> usize {
        self.pcm.len() / self.channels.count()
    }

    /// Decode a registered asset, checking it against its hash. Mono and stereo only, at most 10 minutes.
    pub fn load(path: PathBuf, sha256: &str) -> Result<Self, String> {
        let mut hash = [0u8; 32];
        if sha256.len() != 64 {
            return Err("the asset's hash is not SHA-256".to_owned());
        }
        for (i, byte) in hash.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&sha256[i * 2..i * 2 + 2], 16)
                .map_err(|_| "the asset's hash is not hex".to_owned())?;
        }
        let file = File::open(asset_file(&path, projects_root().as_deref()))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut pcm = Vec::new();
        let info =
            xyn_media::decode_verified_file(file, xyn_media::AssetHash(hash), |spec, block| {
                if !matches!(spec.channels, 1 | 2) {
                    return Err(std::io::Error::other("only mono and stereo samples"));
                }
                if pcm.len() + block.len() > 2 * 48_000 * 600 {
                    return Err(std::io::Error::other(
                        "samples over 10 minutes are not loaded",
                    ));
                }
                pcm.extend_from_slice(block);
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        if pcm.is_empty() {
            return Err("the sample is empty".to_owned());
        }
        Ok(Self {
            name: path
                .file_name()
                .map_or_else(|| "Sample".to_owned(), |n| n.to_string_lossy().into_owned()),
            path,
            sha256: sha256.to_owned(),
            pcm: pcm.into(),
            channels: if info.spec.channels == 2 {
                Channels::Stereo
            } else {
                Channels::Mono
            },
            rate: info.spec.sample_rate,
        })
    }
}

/// Where the daemon keeps projects (`DaemonConfig::from_environment`): registered asset paths are relative to it.
pub fn projects_root() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join("XynOS/Projects"))
}

/// An asset's file: its registered path, under the projects root unless it is already absolute.
pub fn asset_file(path: &Path, root: Option<&Path>) -> PathBuf {
    match root {
        Some(root) if path.is_relative() => root.join(path),
        _ => path.to_owned(),
    }
}

/// The audio assets of the project, as (sha256, path), in path order. Paths are relative to the projects root, as
/// the session resolves them: an asset a portable save copied into a `.xyn` bundle (no `rootRelative`) lives inside
/// the bundle the project was opened from.
pub fn audio_assets(project: &Value) -> Vec<(String, PathBuf)> {
    assets_in(project, |bundle| {
        projects_root().is_some_and(|root| asset_file(bundle, Some(&root)).is_dir())
    })
}

/// [`audio_assets`], with `is_bundle` saying whether a `.xyn` project path is a bundle directory (a bare checkpoint
/// file of that name keeps its assets where they are registered).
fn assets_in(project: &Value, is_bundle: impl Fn(&Path) -> bool) -> Vec<(String, PathBuf)> {
    let bundle = project["projectPath"]
        .as_str()
        .filter(|path| path.ends_with(".xyn") && is_bundle(Path::new(path)));
    let mut out: Vec<(String, PathBuf)> = project["assets"]
        .as_object()
        .map(|assets| {
            assets
                .iter()
                .filter_map(|(sha, asset)| {
                    let path = asset["path"].as_str()?;
                    let rooted = asset["rootRelative"].as_bool().unwrap_or(false);
                    let path = match bundle {
                        Some(bundle) if !rooted => Path::new(bundle).join(path),
                        _ => PathBuf::from(path),
                    };
                    Some((sha.clone(), path))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// The sample drawn as the voices read it, and the note the sampler plays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Preview {
    /// Lowest and highest value per column of the sample with its effects but the stretch (mono mix).
    pub wave: Vec<(f32, f32)>,
    /// The part that plays (after silence trimming and length) and the start offset, as fractions of the
    /// source.
    pub trim: (f32, f32),
    pub start: f32,
    /// The rendered note (left plus right over two), per column.
    pub note: Vec<(f32, f32)>,
    /// Seconds the baked, trimmed sample lasts.
    pub seconds: f32,
    /// Why there is no picture, when the settings are refused.
    pub error: Option<String>,
}

const COLUMNS: usize = 520;

fn peaks(values: impl ExactSizeIterator<Item = f32> + Clone, columns: usize) -> Vec<(f32, f32)> {
    let total = values.len().max(1);
    let all: Vec<f32> = values.collect();
    (0..columns)
        .map(|c| {
            let from = c * total / columns;
            let to = ((c + 1) * total / columns).max(from + 1).min(all.len());
            all.get(from..to)
                .map(|part| {
                    part.iter()
                        .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)))
                })
                .filter(|(lo, _)| *lo != f32::MAX)
                .unwrap_or((0.0, 0.0))
        })
        .collect()
}

impl Preview {
    pub fn of(settings: &Settings, sample: &Sample) -> Self {
        let zone = settings.zone(sample);
        // The picture is the source with the effects that keep its length, so markers (fractions of the source)
        // line up with it; the stretch only changes what the note below plays.
        let mut unstretched = zone.clone();
        unstretched.effects.stretch = TimeStretch::default();
        let picture = match xyn_sampler::precompute(&unstretched) {
            Ok(baked) => baked,
            Err(why) => {
                return Self {
                    error: Some(why.to_owned()),
                    ..Self::default()
                };
            }
        };
        // What the voices read, baked once here so the sampler below does not bake it again.
        let baked = if zone.effects.stretch == TimeStretch::default() {
            picture.clone()
        } else {
            match xyn_sampler::precompute(&zone) {
                Ok(baked) => baked,
                Err(why) => {
                    return Self {
                        error: Some(why.to_owned()),
                        ..Self::default()
                    };
                }
            }
        };
        let ch = picture.channels.count();
        let frames = picture.samples.len() / ch;
        let mono = picture
            .samples
            .chunks(ch)
            .map(|f| f.iter().sum::<f32>() / ch as f32);
        let fraction = |f: usize| f as f32 / frames as f32;
        let trim_len = picture.trim.len().max(1);
        let start_frame = (settings.start_offset * trim_len as f32) as usize;
        let start = if picture.reverse {
            fraction(picture.trim.end - start_frame.min(trim_len))
        } else {
            fraction(picture.trim.start + start_frame)
        };
        let mut preview = Self {
            wave: peaks(mono, COLUMNS),
            trim: (fraction(picture.trim.start), fraction(picture.trim.end)),
            start,
            seconds: baked.trim.len() as f32 / baked.sample_rate as f32,
            ..Self::default()
        };
        let config = SamplerConfig {
            sample_rate: PREVIEW_RATE,
            voice_count: 2,
            ..SamplerConfig::default()
        };
        let mut sampler = match Sampler::new(config, vec![baked]) {
            Ok(sampler) => sampler,
            Err(error) => {
                preview.error = Some(error.to_string());
                return preview;
            }
        };
        let total = (PREVIEW_TOTAL * f64::from(PREVIEW_RATE)) as usize;
        let release = (PREVIEW_HOLD * f64::from(PREVIEW_RATE)) as usize;
        let key = settings.root as u8;
        let mut out = vec![[0.0f32; 2]; total];
        let events = [
            Event {
                offset: 0,
                message: Message::NoteOn {
                    channel: 0,
                    key,
                    velocity: 127,
                },
            },
            Event {
                offset: release,
                message: Message::NoteOff { channel: 0, key },
            },
        ];
        if let Err(error) = sampler.process(&mut out, &events) {
            preview.error = Some(error.to_string());
            return preview;
        }
        preview.note = peaks(out.iter().map(|f| (f[0] + f[1]) * 0.5), COLUMNS);
        preview
    }
}

/// A marker on the waveform, dragged sideways.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    TrimStart,
    TrimEnd,
    LoopStart,
    LoopEnd,
}

impl Marker {
    pub fn words(self) -> &'static str {
        match self {
            Self::TrimStart => "Sample start",
            Self::TrimEnd => "Sample end",
            Self::LoopStart => "Loop start",
            Self::LoopEnd => "Loop end",
        }
    }
}

/// What a point of the window is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Title,
    Close,
    Tab(Tab),
    Target(Target),
    Control(Control),
    Marker(Marker),
    /// The waveform itself, away from its markers.
    Wave,
    /// The note picture: what the sampler plays.
    Note,
    PrevSample,
    NextSample,
    TuneLoop,
}

/// The channel settings window of one instrument track.
#[derive(Debug, Clone)]
pub struct Channel {
    /// The track's id and name.
    pub track: String,
    pub name: String,
    pub tab: Tab,
    pub target: Target,
    pub settings: Settings,
    pub sample: Option<Sample>,
    /// The project asset chosen (its hash), loaded or not, so browsing goes on past one that will not load.
    pub asset: Option<String>,
    /// A knob held on a control whose picture is slow to make: the pictures wait for its release.
    pub stale: bool,
    /// The track's whole sampler definition as the project holds it, as this window last saved or read it. The
    /// window edits its first zone; the other zones, and the fields it has no controls for, are kept.
    pub saved: Option<Value>,
    /// Why the sample could not be loaded, or that the project has none.
    pub problem: Option<String>,
    pub preview: Preview,
}

impl Channel {
    /// Open the window for a track, with the project's first audio asset as its sample.
    pub fn open(mixer: &Mixer, track: &str) -> Self {
        let name = mixer
            .strips()
            .iter()
            .find(|strip| strip.id == track)
            .map_or_else(|| track.to_owned(), |strip| strip.held.name.clone());
        let mut channel = Self {
            track: track.to_owned(),
            name,
            tab: Tab::Sample,
            target: Target::Volume,
            settings: Settings::default(),
            sample: None,
            asset: None,
            stale: false,
            saved: None,
            problem: None,
            preview: Preview::default(),
        };
        let definition = &mixer.project()["tracks"][track]["sampler"];
        let held = &definition["zones"][0];
        let assets = audio_assets(mixer.project());
        match held["sha256"].as_str() {
            Some(sha) => {
                // The sound the project keeps for the track: its sample and its settings.
                let at = assets.iter().position(|(have, _)| have == sha);
                channel.asset = Some(sha.to_owned());
                match at {
                    Some(at) => channel.load(&assets[at].0, &assets[at].1),
                    None => {
                        channel.problem =
                            Some(format!("The track's sample {sha} is not in the project"));
                    }
                }
                if let Some(sample) = &channel.sample {
                    channel.settings = Settings::from_state(held, sample.frames());
                }
                channel.saved = Some(definition.clone());
                channel.refresh();
            }
            None => channel.pick_from(&assets, 0),
        }
        channel
    }

    /// Load the project's audio asset `step` places from the current one (wrapping round).
    pub fn pick(&mut self, mixer: &Mixer, step: isize) {
        self.pick_from(&audio_assets(mixer.project()), step);
    }

    fn pick_from(&mut self, assets: &[(String, PathBuf)], step: isize) {
        if assets.is_empty() {
            self.sample = None;
            self.asset = None;
            self.problem = Some(
                "The project has no audio files yet: add a sample to the project to load it here."
                    .to_owned(),
            );
            self.preview = Preview::default();
            return;
        }
        let now = self
            .asset
            .as_ref()
            .and_then(|chosen| assets.iter().position(|(sha, _)| sha == chosen));
        let index = match now {
            None => 0,
            Some(at) => (at as isize + step).rem_euclid(assets.len() as isize) as usize,
        };
        let (sha, path) = &assets[index];
        self.asset = Some(sha.clone());
        self.load(sha, path);
        self.refresh();
    }

    fn load(&mut self, sha: &str, path: &Path) {
        match Sample::load(path.to_owned(), sha) {
            Ok(sample) => {
                self.sample = Some(sample);
                self.problem = None;
            }
            Err(why) => {
                self.sample = None;
                self.problem = Some(why);
            }
        }
    }

    /// Work the pictures out again from the settings.
    pub fn refresh(&mut self) {
        self.stale = false;
        self.preview = match &self.sample {
            Some(sample) => Preview::of(&self.settings, sample),
            None => Preview::default(),
        };
    }

    pub fn value(&self, control: Control) -> f32 {
        self.settings.get(control, self.target)
    }

    pub fn set(&mut self, control: Control, value: f32) {
        let before = self.settings.clone();
        self.settings.set(control, self.target, value);
        if self.settings != before {
            self.refresh();
        }
    }

    /// A knob turned by dragging: as `set`, but the time stretch, which can take a while to work out on a long
    /// sample, waits for `settle` (the knob let go) before the pictures and the note are made again.
    pub fn drag(&mut self, control: Control, value: f32) {
        if !matches!(
            control,
            Control::StretchPitch | Control::StretchMul | Control::StretchTime
        ) {
            return self.set(control, value);
        }
        let before = self.settings.clone();
        self.settings.set(control, self.target, value);
        self.stale |= self.settings != before;
    }

    /// The knob let go: make the pictures a held knob put off.
    pub fn settle(&mut self) {
        if self.stale {
            self.refresh();
        }
    }

    /// Click a toggle or choice: on/off, or the next option (`back` for the one before).
    pub fn press(&mut self, control: Control, back: bool) {
        let spec = control.spec();
        let now = self.value(control);
        let next = match spec.kind {
            Kind::Toggle => 1.0 - now,
            Kind::Choice(options) => {
                let n = options.len() as f32;
                (now + if back { n - 1.0 } else { 1.0 }) % n
            }
            Kind::Knob => return,
        };
        self.set(control, next);
    }

    /// Move a marker to a fraction of the sample.
    pub fn drag_marker(&mut self, marker: Marker, at: f32) {
        // Markers are fractions of the source, drawn and hit in the source's order (reverse plays it backwards
        // but keeps the picture). min/max rather than clamp: the bounds may meet after the trim moves.
        let at = at.clamp(0.0, 1.0);
        let s = &mut self.settings;
        let gap = 0.002;
        match marker {
            Marker::TrimStart => s.trim.0 = at.min(s.trim.1 - gap).max(0.0),
            Marker::TrimEnd => s.trim.1 = at.max(s.trim.0 + gap).min(1.0),
            Marker::LoopStart => {
                s.loop_on = true;
                let (_, end) = s.loop_span();
                s.loop_points.0 = at.min(end - gap).max(s.trim.0);
            }
            Marker::LoopEnd => {
                s.loop_on = true;
                let (start, _) = s.loop_span();
                s.loop_points.1 = at.max(start + gap).min(s.trim.1);
            }
        }
        s.loop_points = s.loop_span();
        self.refresh();
    }

    /// Tune the loop end to the best seam near where it is (the loop tuner).
    pub fn tune_loop(&mut self) -> Option<String> {
        let sample = self.sample.as_ref()?;
        let frames = sample.frames();
        let ((_, _), points) = self.settings.frames(frames);
        let Some((start, end)) = points else {
            return Some(
                "Set loop points first: drag the loop markers or switch LOOP on.".to_owned(),
            );
        };
        let search = (sample.rate as usize / 50).max(16);
        let tuned = xyn_sampler::tune_loop(&sample.pcm, sample.channels, start..end, search);
        let moved = tuned.end as i64 - end as i64;
        self.settings.loop_points.1 = tuned.end as f32 / frames as f32;
        self.refresh();
        Some(format!(
            "Loop end moved {moved:+} samples to the closest seam."
        ))
    }

    /// The sampler state the engine would load for this channel.
    pub fn state(&self) -> Option<Value> {
        Some(self.settings.state(self.sample.as_ref()?))
    }

    /// The zone as `instrument.set` takes it: the plug-in's zone, naming its sound by the asset's hash alone (the
    /// engine finds the file from the hash when it loads the sampler).
    pub fn model_zone(&self) -> Option<Value> {
        let sample = self.sample.as_ref()?;
        let mut zone = self.settings.state(sample);
        // What the window has at its defaults is left out, as the plug-in takes an absent field for its default:
        // a zone without the sampler's extras also exports to WAV.
        let plain = Settings::default().state(sample);
        let fields = zone.as_object_mut()?;
        fields.remove("asset");
        for key in ["start_offset", "declick", "effects", "modulation", "filter"] {
            if fields.get(key) == plain.get(key) {
                fields.remove(key);
            }
        }
        fields.retain(|_, v| !v.is_null() && *v != Value::Bool(false));
        Some(zone)
    }

    /// The `instrument.set` arguments for the window's sound, when it differs from what was last saved.
    pub fn unsaved(&self) -> Option<Value> {
        let edited = self.model_zone()?;
        let mut definition = self
            .saved
            .clone()
            .filter(|held| held["zones"].as_array().is_some_and(|z| !z.is_empty()))
            .unwrap_or_else(|| json!({"zones": [{}]}));
        let first = definition["zones"][0].as_object_mut()?;
        // The first zone keeps what the window has no controls for (key and velocity ranges, gain, pan, choke group,
        // a one-shot playback when there is no loop); the window's own fields are replaced, absent ones included.
        let one_shot = self.saved.is_some()
            && !first.get("gated").is_some_and(|g| g == true)
            && !self.settings.loop_on;
        for key in WINDOW_FIELDS {
            first.remove(*key);
        }
        for (key, value) in edited.as_object()? {
            first.insert(key.clone(), value.clone());
        }
        if one_shot {
            first.remove("gated");
        }
        (self.saved.as_ref() != Some(&definition))
            .then(|| json!({"trackId": self.track, "sampler": definition}))
    }

    /// The project took `args` (from [`Channel::unsaved`]).
    pub fn saved(&mut self, args: &Value) {
        self.saved = Some(args["sampler"].clone());
    }

    /// How many zones the track's sampler has; the window shows and edits the first.
    pub fn zones(&self) -> usize {
        self.saved
            .as_ref()
            .and_then(|held| held["zones"].as_array())
            .map_or(1, Vec::len)
    }

    /// What the hint line says of a part of the window.
    pub fn hint(&self, hit: Hit) -> Hint {
        match hit {
            Hit::Title => {
                Hint::named(format!("{} channel settings", self.name)).does("drag to move")
            }
            Hit::Close => Hint::named("Close channel settings"),
            Hit::Tab(Tab::Sample) => {
                Hint::named("Sample page").does("sample, stretch, effects, loop, keyboard")
            }
            Hit::Tab(Tab::Envelope) => {
                Hint::named("Envelope page").does("envelopes, LFOs and the filter")
            }
            Hit::Target(target) => {
                let hint = Hint::named(format!("{} envelope and LFO", target.words()));
                if target == self.target {
                    hint.does("shown")
                } else {
                    hint.does("click to show")
                }
            }
            Hit::Control(control) => {
                let spec = control.spec();
                let name = if is_targeted(control) {
                    format!("{} {}", self.target.words(), spec.name.to_lowercase())
                } else {
                    spec.name.to_owned()
                };
                let hint = Hint::named(name).value(spec.words(self.value(control)));
                match spec.kind {
                    Kind::Knob => hint.does("drag or scroll; Ctrl for fine, double-click to reset"),
                    Kind::Toggle => hint.does("click to switch"),
                    Kind::Choice(_) => {
                        hint.does("click for next, right-click for previous, or scroll")
                    }
                }
            }
            Hit::Marker(marker) => {
                let (s, e) = match marker {
                    Marker::TrimStart | Marker::TrimEnd => self.settings.trim,
                    Marker::LoopStart | Marker::LoopEnd => self.settings.loop_span(),
                };
                let at = if matches!(marker, Marker::TrimStart | Marker::LoopStart) {
                    s
                } else {
                    e
                };
                Hint::named(marker.words())
                    .value(format!("{:.1}% in", at * 100.0))
                    .does("drag sideways")
            }
            Hit::Wave => match &self.sample {
                Some(sample) => Hint::named(sample.name.clone())
                    .value(format!("{:.2} s as it plays", self.preview.seconds))
                    .does("drag the markers: sample start and end, loop start and end"),
                None => Hint::named("No sample"),
            },
            Hit::Note => Hint::named("The note the sampler plays")
                .value(format!(
                    "{} held {PREVIEW_HOLD} s",
                    note_name(self.settings.root as u8)
                ))
                .does("worked out by the sampler itself after each change"),
            Hit::PrevSample => Hint::named("Previous sample in the project"),
            Hit::NextSample => Hint::named("Next sample in the project"),
            Hit::TuneLoop => {
                Hint::named("Tune loop").does("moves the loop end to the smoothest seam nearby")
            }
        }
    }
}

fn is_targeted(control: Control) -> bool {
    use Control as C;
    matches!(
        control,
        C::EnvOn
            | C::Delay
            | C::Attack
            | C::Hold
            | C::Decay
            | C::Sustain
            | C::Release
            | C::AttackTension
            | C::DecayTension
            | C::ReleaseTension
            | C::EnvAmount
            | C::LfoOn
            | C::LfoShape
            | C::LfoAmount
            | C::LfoSpeed
            | C::LfoDelay
            | C::LfoAttack
    )
}

// ----- Layout -------------------------------------------------------------------------------------------------

const WAVE: Rect = Rect {
    x: 16.0,
    y: BODY + 30.0,
    w: WIDTH - 32.0,
    h: 110.0,
};
const NOTE: Rect = Rect {
    x: 16.0,
    y: BODY + 146.0,
    w: WIDTH - 32.0,
    h: 36.0,
};
const GRAPH: Rect = Rect {
    x: 16.0,
    y: BODY + 34.0,
    w: WIDTH - 32.0,
    h: 96.0,
};

/// A group of controls under a heading.
struct Group {
    title: &'static str,
    x: f32,
    y: f32,
    w: f32,
    controls: &'static [Control],
}

const CELL: f32 = 44.0;
const GROUP_H: f32 = 76.0;

fn groups(tab: Tab) -> Vec<Group> {
    use Control as C;
    let top = BODY + 196.0;
    let row = |n: f32| top + n * (GROUP_H + 8.0);
    match tab {
        Tab::Sample => vec![
            Group {
                title: "DECLICKING",
                x: 16.0,
                y: row(0.0),
                w: 96.0,
                controls: &[C::Declick],
            },
            Group {
                title: "TIME STRETCHING",
                x: 120.0,
                y: row(0.0),
                w: 240.0,
                controls: &[
                    C::StretchMode,
                    C::StretchPitch,
                    C::StretchMul,
                    C::StretchTime,
                ],
            },
            Group {
                title: "KEYBOARD",
                x: 368.0,
                y: row(0.0),
                w: 176.0,
                controls: &[C::Root, C::Coarse, C::Fine],
            },
            Group {
                title: "PRECOMPUTED EFFECTS",
                x: 16.0,
                y: row(1.0),
                w: 528.0,
                controls: &[
                    C::RemoveDc,
                    C::Normalize,
                    C::Reverse,
                    C::Polarity,
                    C::SwapStereo,
                    C::FadeIn,
                    C::FadeOut,
                    C::TrimSilence,
                    C::Length,
                ],
            },
            Group {
                title: "LOOP AND START",
                x: 16.0,
                y: row(2.0),
                w: 528.0,
                controls: &[C::LoopOn, C::PingPong, C::Crossfade, C::StartOffset],
            },
        ],
        Tab::Envelope => vec![
            Group {
                title: "ENVELOPE",
                x: 16.0,
                y: row(-0.6),
                w: 528.0,
                controls: &[
                    C::EnvOn,
                    C::EnvAmount,
                    C::Delay,
                    C::Attack,
                    C::Hold,
                    C::Decay,
                    C::Sustain,
                    C::Release,
                ],
            },
            Group {
                title: "TENSION",
                x: 16.0,
                y: row(0.4),
                w: 156.0,
                controls: &[C::AttackTension, C::DecayTension, C::ReleaseTension],
            },
            Group {
                title: "LFO",
                x: 180.0,
                y: row(0.4),
                w: 364.0,
                controls: &[
                    C::LfoOn,
                    C::LfoShape,
                    C::LfoAmount,
                    C::LfoSpeed,
                    C::LfoDelay,
                    C::LfoAttack,
                ],
            },
            Group {
                title: "FILTER",
                x: 16.0,
                y: row(1.4),
                w: 260.0,
                controls: &[C::FilterKind, C::Cutoff, C::Resonance],
            },
            Group {
                title: "PITCH",
                x: 284.0,
                y: row(1.4),
                w: 100.0,
                controls: &[C::PitchRange],
            },
        ],
    }
}

fn control_rects(tab: Tab) -> Vec<(Control, Rect)> {
    let mut out = Vec::new();
    for group in groups(tab) {
        let mut x = group.x + 8.0;
        for &control in group.controls {
            let wide = if matches!(control.spec().kind, Kind::Choice(_)) {
                84.0
            } else {
                CELL
            };
            out.push((control, Rect::new(x, group.y + 18.0, wide, GROUP_H - 22.0)));
            x += wide + 4.0;
        }
    }
    out
}

fn tab_rect(tab: Tab) -> Rect {
    match tab {
        Tab::Sample => Rect::new(12.0, TITLE + 3.0, 96.0, TABS - 6.0),
        Tab::Envelope => Rect::new(112.0, TITLE + 3.0, 150.0, TABS - 6.0),
    }
}

fn target_rect(index: usize) -> Rect {
    Rect::new(16.0 + index as f32 * 76.0, BODY + 4.0, 72.0, 22.0)
}

const CLOSE: Rect = Rect {
    x: WIDTH - 24.0,
    y: 4.0,
    w: 18.0,
    h: 18.0,
};
const PREV: Rect = Rect {
    x: 16.0,
    y: BODY + 4.0,
    w: 20.0,
    h: 20.0,
};
const NEXT: Rect = Rect {
    x: 40.0,
    y: BODY + 4.0,
    w: 20.0,
    h: 20.0,
};
const TUNE: Rect = Rect {
    x: WIDTH - 104.0,
    y: BODY + 196.0 + 2.0 * (GROUP_H + 8.0) + 26.0,
    w: 80.0,
    h: 24.0,
};

impl Channel {
    /// What a point (in the window's own coordinates) is on.
    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if CLOSE.holds(x, y) {
            return Some(Hit::Close);
        }
        if y < TITLE {
            return Some(Hit::Title);
        }
        for tab in [Tab::Sample, Tab::Envelope] {
            if tab_rect(tab).holds(x, y) {
                return Some(Hit::Tab(tab));
            }
        }
        for (control, rect) in control_rects(self.tab) {
            if rect.holds(x, y) {
                return Some(Hit::Control(control));
            }
        }
        match self.tab {
            Tab::Sample => {
                if PREV.holds(x, y) {
                    return Some(Hit::PrevSample);
                }
                if NEXT.holds(x, y) {
                    return Some(Hit::NextSample);
                }
                if TUNE.holds(x, y) {
                    return Some(Hit::TuneLoop);
                }
                if WAVE.grown(4.0).holds(x, y) {
                    // Trim markers are taken in the top half (their labels' side) and loop markers in the bottom
                    // half, so each can be picked when they meet. Of a start and end on one spot, the side of
                    // the press chooses: right for the end, left for the start.
                    let s = &self.settings;
                    let ((start, from), (end, to)) = if y < WAVE.y + WAVE.h / 2.0 || !s.loop_on {
                        ((Marker::TrimStart, s.trim.0), (Marker::TrimEnd, s.trim.1))
                    } else {
                        let (ls, le) = s.loop_span();
                        ((Marker::LoopStart, ls), (Marker::LoopEnd, le))
                    };
                    let gap = |f: f32| (WAVE.x + f * WAVE.w - x).abs();
                    let marker = match (gap(from) <= 5.0, gap(to) <= 5.0) {
                        (true, true) if x >= WAVE.x + to * WAVE.w => Some(end),
                        (true, true) if x <= WAVE.x + from * WAVE.w => Some(start),
                        (true, true) => Some(if gap(from) < gap(to) { start } else { end }),
                        (true, false) => Some(start),
                        (false, true) => Some(end),
                        (false, false) => None,
                    };
                    return Some(marker.map_or(Hit::Wave, Hit::Marker));
                }
                if NOTE.holds(x, y) {
                    return Some(Hit::Note);
                }
            }
            Tab::Envelope => {
                for (index, target) in Target::ALL.iter().enumerate() {
                    if target_rect(index).holds(x, y) {
                        return Some(Hit::Target(*target));
                    }
                }
            }
        }
        None
    }

    /// Where a control is drawn on its page, in the window's coordinates.
    pub fn control_rect(&self, control: Control) -> Option<Rect> {
        control_rects(self.tab)
            .into_iter()
            .find(|(c, _)| *c == control)
            .map(|(_, rect)| rect)
    }

    /// The fraction of the waveform at window x.
    pub fn wave_at(&self, x: f32) -> f32 {
        ((x - WAVE.x) / WAVE.w).clamp(0.0, 1.0)
    }

    /// The window drawn as shapes, its corner at (0, 0).
    pub fn shapes(&self, hovered: Option<Hit>) -> Vec<Shape> {
        let design = Design::get();
        let mut out = Vec::new();
        let fill = |out: &mut Vec<Shape>, rect: Rect, radius: f32, colour: Colour| {
            out.push(Shape::Fill {
                rect,
                radius,
                colour,
            });
        };
        let text = |out: &mut Vec<Shape>,
                    words: &str,
                    size: f32,
                    colour: Colour,
                    at: (f32, f32),
                    anchor: Anchor| {
            out.push(Shape::Text {
                text: words.to_owned(),
                face: Face::Label600,
                size,
                colour,
                at,
                anchor,
                up: false,
            });
        };
        // Body, title bar and its close key.
        fill(
            &mut out,
            Rect::new(0.0, 0.0, WIDTH, HEIGHT),
            4.0,
            design.border,
        );
        fill(
            &mut out,
            Rect::new(1.0, 1.0, WIDTH - 2.0, HEIGHT - 2.0),
            3.0,
            design.panel,
        );
        fill(
            &mut out,
            Rect::new(1.0, 1.0, WIDTH - 2.0, TITLE - 1.0),
            3.0,
            design.raised,
        );
        text(
            &mut out,
            &format!("{} · CHANNEL SETTINGS", self.name.to_uppercase()),
            12.0,
            design.text,
            (12.0, TITLE / 2.0),
            Anchor::Start,
        );
        let close = if hovered == Some(Hit::Close) {
            design.record
        } else {
            design.text_secondary
        };
        out.push(Shape::Line {
            points: vec![
                (CLOSE.x + 5.0, CLOSE.y + 5.0),
                (CLOSE.x + 13.0, CLOSE.y + 13.0),
            ],
            width: 1.6,
            colour: close,
        });
        out.push(Shape::Line {
            points: vec![
                (CLOSE.x + 13.0, CLOSE.y + 5.0),
                (CLOSE.x + 5.0, CLOSE.y + 13.0),
            ],
            width: 1.6,
            colour: close,
        });
        for (tab, words) in [
            (Tab::Sample, "SAMPLE"),
            (Tab::Envelope, "ENVELOPE / FILTER"),
        ] {
            let rect = tab_rect(tab);
            let on = self.tab == tab;
            fill(
                &mut out,
                rect,
                3.0,
                if on { design.accent } else { design.well },
            );
            text(
                &mut out,
                words,
                11.0,
                if on {
                    design.on_accent
                } else {
                    design.text_secondary
                },
                (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0),
                Anchor::Middle,
            );
        }

        for group in groups(self.tab) {
            fill(
                &mut out,
                Rect::new(group.x, group.y, group.w, GROUP_H),
                3.0,
                design.well,
            );
            text(
                &mut out,
                group.title,
                10.0,
                design.text_muted,
                (group.x + 8.0, group.y + 9.0),
                Anchor::Start,
            );
        }
        match self.tab {
            Tab::Sample => self.sample_page(&mut out, design, hovered),
            Tab::Envelope => self.envelope_page(&mut out, design),
        }

        for (control, rect) in control_rects(self.tab) {
            self.control(
                &mut out,
                design,
                control,
                rect,
                hovered == Some(Hit::Control(control)),
            );
        }

        let note = match (&self.problem, &self.preview.error) {
            (Some(problem), _) => problem.clone(),
            (None, Some(error)) => format!("The sampler refuses these settings: {error}"),
            (None, None) if self.unsaved().is_none() && self.zones() > 1 => format!(
                "Saved with the project. This edits the first of the track's {} zones; the others are kept.",
                self.zones()
            ),
            (None, None) if self.unsaved().is_none() => {
                "Saved with the project: the track plays this sound.".to_owned()
            }
            (None, None) if self.saved.is_none() => {
                "Not the track's sound yet: change anything here to save it with the project."
                    .to_owned()
            }
            (None, None) => {
                "Not saved: the project refused the latest change (see the bar).".to_owned()
            }
        };
        text(
            &mut out,
            &note,
            11.0,
            design.text_muted,
            (16.0, HEIGHT - 14.0),
            Anchor::Start,
        );
        out
    }

    fn sample_page(&self, out: &mut Vec<Shape>, design: &Design, hovered: Option<Hit>) {
        let arrow = |out: &mut Vec<Shape>, rect: Rect, left: bool, lit: bool| {
            out.push(Shape::Fill {
                rect,
                radius: 3.0,
                colour: if lit { design.hover } else { design.well },
            });
            let (cx, cy) = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
            let points = if left {
                [(cx + 3.0, cy - 5.0), (cx + 3.0, cy + 5.0), (cx - 4.0, cy)]
            } else {
                [(cx - 3.0, cy - 5.0), (cx - 3.0, cy + 5.0), (cx + 4.0, cy)]
            };
            out.push(Shape::Triangle {
                points,
                colour: design.text_secondary,
            });
        };
        arrow(out, PREV, true, hovered == Some(Hit::PrevSample));
        arrow(out, NEXT, false, hovered == Some(Hit::NextSample));
        let label = match &self.sample {
            Some(sample) => format!(
                "{}   {} Hz · {} · {:.2} s",
                sample.name,
                sample.rate,
                if sample.channels == Channels::Stereo {
                    "stereo"
                } else {
                    "mono"
                },
                sample.frames() as f32 / sample.rate as f32
            ),
            None => "No sample".to_owned(),
        };
        out.push(Shape::Text {
            text: label,
            face: Face::Label600,
            size: 12.0,
            colour: design.text,
            at: (68.0, PREV.y + PREV.h / 2.0),
            anchor: Anchor::Start,
            up: false,
        });

        // The waveform as the voices read it, with the trimmed-off parts dimmed.
        out.push(Shape::Fill {
            rect: WAVE,
            radius: 3.0,
            colour: design.base,
        });
        let p = &self.preview;
        let mid = WAVE.y + WAVE.h / 2.0;
        let half = WAVE.h / 2.0 - 4.0;
        let column = WAVE.w / COLUMNS as f32;
        for (i, (lo, hi)) in p.wave.iter().enumerate() {
            let f = i as f32 / COLUMNS as f32;
            let inside = f >= p.trim.0 && f < p.trim.1;
            let colour = if inside {
                design.accent
            } else {
                design.text_muted.dimmed(0.5)
            };
            let x = WAVE.x + i as f32 * column;
            let (top, bottom) = (
                mid - hi.clamp(-1.0, 1.0) * half,
                mid - lo.clamp(-1.0, 1.0) * half,
            );
            out.push(Shape::Fill {
                rect: Rect::new(x, top, column.max(1.0), (bottom - top).max(1.0)),
                radius: 0.0,
                colour,
            });
        }
        let line = |out: &mut Vec<Shape>, f: f32, colour: Colour, label: &str, low: bool| {
            let x = WAVE.x + f.clamp(0.0, 1.0) * WAVE.w;
            out.push(Shape::Line {
                points: vec![(x, WAVE.y), (x, WAVE.y + WAVE.h)],
                width: 1.5,
                colour,
            });
            out.push(Shape::Text {
                text: label.to_owned(),
                face: Face::Label700,
                size: 9.0,
                colour,
                at: (
                    x + 3.0,
                    if low {
                        WAVE.y + WAVE.h - 7.0
                    } else {
                        WAVE.y + 7.0
                    },
                ),
                anchor: Anchor::Start,
                up: false,
            });
        };
        if self.sample.is_some() && p.error.is_none() {
            let s = &self.settings;
            line(out, s.trim.0, design.text, "S", false);
            line(out, s.trim.1, design.text, "E", false);
            if s.loop_on {
                let (ls, le) = s.loop_span();
                line(out, ls, design.play, "L", true);
                line(out, le, design.play, "L", true);
            }
            if self.settings.start_offset > 0.0 {
                line(out, p.start, design.info, "O", false);
            }
        }

        // The note the sampler plays.
        out.push(Shape::Fill {
            rect: NOTE,
            radius: 3.0,
            colour: design.base,
        });
        let mid = NOTE.y + NOTE.h / 2.0;
        let half = NOTE.h / 2.0 - 2.0;
        let column = NOTE.w / COLUMNS as f32;
        for (i, (lo, hi)) in p.note.iter().enumerate() {
            let x = NOTE.x + i as f32 * column;
            let (top, bottom) = (
                mid - hi.clamp(-1.0, 1.0) * half,
                mid - lo.clamp(-1.0, 1.0) * half,
            );
            out.push(Shape::Fill {
                rect: Rect::new(x, top, column.max(1.0), (bottom - top).max(1.0)),
                radius: 0.0,
                colour: design.text_secondary,
            });
        }
        let off = NOTE.x + (PREVIEW_HOLD / PREVIEW_TOTAL) as f32 * NOTE.w;
        out.push(Shape::Line {
            points: vec![(off, NOTE.y), (off, NOTE.y + NOTE.h)],
            width: 1.0,
            colour: design.text_muted,
        });
        out.push(Shape::Text {
            text: "NOTE OFF".to_owned(),
            face: Face::Label700,
            size: 9.0,
            colour: design.text_muted,
            at: (off + 3.0, NOTE.y + 7.0),
            anchor: Anchor::Start,
            up: false,
        });

        let lit = hovered == Some(Hit::TuneLoop);
        out.push(Shape::Fill {
            rect: TUNE,
            radius: 3.0,
            colour: if lit { design.hover } else { design.raised },
        });
        out.push(Shape::Text {
            text: "TUNE LOOP".to_owned(),
            face: Face::Label700,
            size: 10.0,
            colour: design.text,
            at: (TUNE.x + TUNE.w / 2.0, TUNE.y + TUNE.h / 2.0),
            anchor: Anchor::Middle,
            up: false,
        });
    }

    fn envelope_page(&self, out: &mut Vec<Shape>, design: &Design) {
        for (index, target) in Target::ALL.iter().enumerate() {
            let rect = target_rect(index);
            let on = *target == self.target;
            let env = &self.settings.envelopes[target.index()];
            let lfo = &self.settings.lfos[target.index()];
            out.push(Shape::Fill {
                rect,
                radius: 3.0,
                colour: if on { design.accent } else { design.well },
            });
            out.push(Shape::Text {
                text: target.short().to_owned(),
                face: Face::Label700,
                size: 10.0,
                colour: if on {
                    design.on_accent
                } else {
                    design.text_secondary
                },
                at: (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0),
                anchor: Anchor::Middle,
                up: false,
            });
            // A dot when something drives this target.
            if (env.on && *target != Target::Volume) || lfo.on {
                out.push(Shape::Disc {
                    centre: (rect.x + rect.w - 7.0, rect.y + 6.0),
                    radius: 2.5,
                    colour: design.play,
                });
            }
        }
        // The chosen envelope's curve over five seconds, the note released at 60%.
        out.push(Shape::Fill {
            rect: GRAPH,
            radius: 3.0,
            colour: design.base,
        });
        let env = self.settings.envelopes[self.target.index()];
        let lfo = self.settings.lfos[self.target.index()];
        let span_ms = 5000.0_f64;
        let release_at = 0.6;
        let points: Vec<(f32, f32)> = (0..=200)
            .map(|i| {
                let t = i as f64 / 200.0;
                let ms = t * span_ms;
                let level = envelope_level(&env, ms, release_at * span_ms);
                (
                    GRAPH.x + t as f32 * GRAPH.w,
                    GRAPH.y + GRAPH.h - 6.0 - level as f32 * (GRAPH.h - 12.0),
                )
            })
            .collect();
        let live = env.on || self.target == Target::Volume;
        out.push(Shape::Line {
            points,
            width: 1.8,
            colour: if live {
                design.accent
            } else {
                design.text_muted.dimmed(0.5)
            },
        });
        if lfo.on {
            let lfo = lfo.lfo();
            let points: Vec<(f32, f32)> = (0..=400)
                .map(|i| {
                    let t = i as f64 / 400.0 * span_ms / 1000.0;
                    let value = lfo_value(&lfo, t);
                    (
                        GRAPH.x + i as f32 / 400.0 * GRAPH.w,
                        GRAPH.y + GRAPH.h / 2.0 - value as f32 * (GRAPH.h / 2.0 - 6.0),
                    )
                })
                .collect();
            out.push(Shape::Line {
                points,
                width: 1.2,
                colour: design.play,
            });
        }
        let off = GRAPH.x + release_at as f32 * GRAPH.w;
        out.push(Shape::Line {
            points: vec![(off, GRAPH.y), (off, GRAPH.y + GRAPH.h)],
            width: 1.0,
            colour: design.text_muted,
        });
        out.push(Shape::Text {
            text: "NOTE OFF · 5 s SHOWN".to_owned(),
            face: Face::Label700,
            size: 9.0,
            colour: design.text_muted,
            at: (off + 3.0, GRAPH.y + 7.0),
            anchor: Anchor::Start,
            up: false,
        });
    }

    fn control(
        &self,
        out: &mut Vec<Shape>,
        design: &Design,
        control: Control,
        rect: Rect,
        hovered: bool,
    ) {
        let spec = control.spec();
        let value = self.value(control);
        let disabled = control == Control::EnvAmount && self.target == Target::Volume
            || control == Control::EnvOn && self.target == Target::Volume;
        let label_colour = if hovered {
            design.text
        } else {
            design.text_secondary
        };
        let label_at = (rect.x + rect.w / 2.0, rect.y + rect.h - 6.0);
        match spec.kind {
            Kind::Knob => {
                let at = (rect.x + (rect.w - KNOB) / 2.0, rect.y + 2.0);
                // A knob whose rest is the middle of its travel draws its arc from the top.
                let rest = spec.position(Settings::default_of(control, Target::Volume));
                let from_top = spec.min < 0.0 || (rest - 0.5).abs() < 0.01;
                knob(
                    out,
                    design,
                    at,
                    spec.position(value),
                    if disabled {
                        design.text_muted
                    } else {
                        design.accent
                    },
                    from_top,
                );
            }
            Kind::Toggle => {
                let side = 22.0;
                let to = Rect::new(rect.x + (rect.w - side) / 2.0, rect.y + 6.0, side, side);
                let cell = if disabled {
                    4.0
                } else if value >= 0.5 {
                    2.0
                } else {
                    0.0
                };
                let (_, high) = Sheet::Keys.size();
                let s = high as f32;
                out.push(Shape::Sprite {
                    sheet: Sheet::Keys,
                    from: Rect::new(cell * s, 0.0, s, s),
                    to,
                });
            }
            Kind::Choice(options) => {
                let r = Rect::new(rect.x, rect.y + 6.0, rect.w, 22.0);
                out.push(Shape::Fill {
                    rect: r,
                    radius: 3.0,
                    colour: if hovered {
                        design.hover
                    } else {
                        design.control
                    },
                });
                let words = options[(value.round() as usize).min(options.len() - 1)];
                out.push(Shape::Text {
                    text: words.to_owned(),
                    face: Face::Label700,
                    size: 10.0,
                    colour: design.text,
                    at: (r.x + r.w / 2.0, r.y + r.h / 2.0),
                    anchor: Anchor::Middle,
                    up: false,
                });
            }
        }
        out.push(Shape::Text {
            text: spec.label.to_owned(),
            face: Face::Label600,
            size: 9.0,
            colour: if disabled {
                design.text_muted
            } else {
                label_colour
            },
            at: label_at,
            anchor: Anchor::Middle,
            up: false,
        });
    }
}

/// Level of an envelope at `ms`, released at `release_ms`, as the sampler shapes it (for the graph).
fn envelope_level(env: &EnvSettings, ms: f64, release_ms: f64) -> f64 {
    let bend = |x: f64, t: f32| {
        if t == 0.0 {
            x
        } else {
            x.clamp(0.0, 1.0)
                .powf(4f64.powf(f64::from(t.clamp(-1.0, 1.0))))
        }
    };
    let held = |ms: f64| {
        let (delay, attack, hold, decay) = (
            f64::from(env.delay),
            f64::from(env.attack),
            f64::from(env.hold),
            f64::from(env.decay),
        );
        let sustain = f64::from(env.sustain);
        if ms < delay {
            return 0.0;
        }
        let t = ms - delay;
        if t < attack {
            return bend(t / attack, env.tension[0]);
        }
        let t = t - attack;
        if t < hold {
            return 1.0;
        }
        let t = t - hold;
        if t < decay {
            return 1.0 - (1.0 - sustain) * bend(t / decay, env.tension[1]);
        }
        sustain
    };
    if ms < release_ms {
        return held(ms);
    }
    let release = f64::from(env.release).max(1.0);
    let since = ms - release_ms;
    if since >= release {
        return 0.0;
    }
    held(release_ms) * (1.0 - bend(since / release, env.tension[2]))
}

/// An LFO's value at `seconds` after a note starts, as the sampler shapes it (for the graph).
fn lfo_value(lfo: &Lfo, seconds: f64) -> f64 {
    let delay = lfo.delay.as_secs_f64();
    if seconds < delay {
        return 0.0;
    }
    let t = seconds - delay;
    let attack = lfo.attack.as_secs_f64();
    let ramp = if attack == 0.0 {
        1.0
    } else {
        (t / attack).min(1.0)
    };
    let phase = (t * f64::from(lfo.rate_hz)).fract();
    let wave = match lfo.shape {
        LfoShape::Sine => (std::f64::consts::TAU * phase).sin(),
        LfoShape::Triangle if phase < 0.25 => 4.0 * phase,
        LfoShape::Triangle if phase < 0.75 => 2.0 - 4.0 * phase,
        LfoShape::Triangle => 4.0 * phase - 4.0,
        LfoShape::Saw => 2.0 * phase - 1.0,
        LfoShape::Pulse if phase < 0.5 => 1.0,
        LfoShape::Pulse => -1.0,
    };
    wave * ramp * f64::from(lfo.amount)
}

/// The mockup's knob at 28 px: a track from seven o'clock round to five, an arc to where it points, the rendered
/// body and a pointer. A bipolar knob's arc starts at the top.
fn knob(
    out: &mut Vec<Shape>,
    design: &Design,
    (x, y): (f32, f32),
    value: f32,
    colour: Colour,
    from_top: bool,
) {
    let half = KNOB / 2.0;
    let centre = (x + half, y + half);
    let width = 2.0;
    let radius = half - width / 2.0 - 0.5;
    let angle = -135.0 + 270.0 * value.clamp(0.0, 1.0);
    out.push(Shape::Arc {
        centre,
        radius,
        from: -135.0,
        to: 135.0,
        width,
        colour: design.well.dimmed(0.6),
    });
    let start = if from_top { 0.0 } else { -135.0 };
    if (angle - start).abs() >= 0.5 {
        out.push(Shape::Arc {
            centre,
            radius,
            from: angle.min(start),
            to: angle.max(start),
            width,
            colour,
        });
    }
    let (wide, high) = Sheet::KnobBody.size();
    let inset = 4.0;
    out.push(Shape::Sprite {
        sheet: Sheet::KnobBody,
        from: Rect::new(0.0, 0.0, wide as f32, high as f32),
        to: Rect::new(x + inset, y + inset, KNOB - 2.0 * inset, KNOB - 2.0 * inset),
    });
    let turn = angle.to_radians();
    let reach = half - inset;
    let point = |r: f32| (centre.0 + r * turn.sin(), centre.1 - r * turn.cos());
    out.push(Shape::Line {
        points: vec![point(reach * 0.25), point(reach * 0.8)],
        width: 1.6,
        colour: design.text,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Sample {
        let pcm: Vec<f32> = (0..48_000)
            .map(|i| ((i as f32) * 0.05).sin() * 0.5)
            .collect();
        Sample {
            name: "tone.wav".to_owned(),
            path: PathBuf::from("/tmp/tone.wav"),
            sha256: "0".repeat(64),
            pcm: pcm.into(),
            channels: Channels::Mono,
            rate: 48_000,
        }
    }

    #[test]
    fn every_control_reads_back_what_it_was_set_to() {
        use Control as C;
        let all = [
            C::Declick,
            C::StretchMode,
            C::StretchPitch,
            C::StretchMul,
            C::StretchTime,
            C::RemoveDc,
            C::Normalize,
            C::Reverse,
            C::Polarity,
            C::SwapStereo,
            C::FadeIn,
            C::FadeOut,
            C::Crossfade,
            C::TrimSilence,
            C::Length,
            C::LoopOn,
            C::PingPong,
            C::StartOffset,
            C::Root,
            C::Coarse,
            C::Fine,
            C::EnvOn,
            C::Delay,
            C::Attack,
            C::Hold,
            C::Decay,
            C::Sustain,
            C::Release,
            C::AttackTension,
            C::DecayTension,
            C::ReleaseTension,
            C::EnvAmount,
            C::LfoOn,
            C::LfoShape,
            C::LfoAmount,
            C::LfoSpeed,
            C::LfoDelay,
            C::LfoAttack,
            C::FilterKind,
            C::Cutoff,
            C::Resonance,
            C::PitchRange,
        ];
        for control in all {
            let spec = control.spec();
            let mut settings = Settings::default();
            let value = spec.clamp(spec.value_at(0.75));
            settings.set(control, Target::Pan, value);
            assert_eq!(settings.get(control, Target::Pan), value, "{control:?}");
            // The knob's travel and its value agree.
            if spec.kind == Kind::Knob {
                let back = spec.value_at(spec.position(value));
                assert!(
                    (back - value).abs() <= (spec.max - spec.min) * 1e-4,
                    "{control:?}"
                );
            }
            // Each control is on one of the pages.
            let placed = [Tab::Sample, Tab::Envelope]
                .iter()
                .any(|tab| control_rects(*tab).iter().any(|(c, _)| *c == control));
            assert!(placed, "{control:?} is on no page");
        }
    }

    #[test]
    fn the_volume_envelope_cannot_be_switched_off() {
        let mut settings = Settings::default();
        settings.set(Control::EnvOn, Target::Volume, 0.0);
        assert!(settings.envelopes[0].on);
        settings.set(Control::EnvAmount, Target::Volume, -1.0);
        assert_eq!(settings.envelopes[0].amount, 1.0);
    }

    #[test]
    fn the_preview_follows_the_settings() {
        let sample = sample();
        let mut settings = Settings::default();
        let plain = Preview::of(&settings, &sample);
        assert_eq!(plain.error, None);
        assert_eq!(plain.wave.len(), COLUMNS);
        assert!(
            plain.note.iter().any(|(_, hi)| *hi > 0.3),
            "the note sounds"
        );

        settings.normalize = true;
        let loud = Preview::of(&settings, &sample);
        let peak = |p: &Preview| p.wave.iter().fold(0.0f32, |m, (_, hi)| m.max(*hi));
        assert!(peak(&loud) > 0.99 && peak(&plain) < 0.51);

        settings.stretch_mul = 2.0;
        let long = Preview::of(&settings, &sample);
        assert!((long.seconds - 2.0).abs() < 0.01, "{}", long.seconds);

        // A slow attack shows in the note.
        let mut settings = Settings::default();
        settings.envelopes[0].attack = 1000.0;
        let slow = Preview::of(&settings, &sample);
        let early = slow.note[..10].iter().fold(0.0f32, |m, (_, hi)| m.max(*hi));
        assert!(early < 0.05, "{early}");
    }

    #[test]
    fn the_state_has_the_plug_ins_field_names() {
        let mut settings = Settings {
            loop_on: true,
            ping_pong: true,
            stretch_mul: 1.5,
            ..Settings::default()
        };
        settings.lfos[Target::Volume.index()].on = true;
        settings.envelopes[Target::ModX.index()].on = true;
        let state = settings.state(&sample());
        let keys: Vec<&str> = state
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        for key in [
            "asset",
            "sha256",
            "root_key",
            "trim",
            "loop_points",
            "ping_pong",
            "start_offset",
            "declick",
            "envelope",
            "effects",
            "modulation",
            "filter",
            "gated",
        ] {
            assert!(keys.contains(&key), "{key}");
        }
        assert_eq!(state["trim"], json!([0, 48_000]));
        assert_eq!(state["loop_points"], json!([12_000, 36_000]));
        assert_eq!(state["effects"]["stretch"]["mode"], "resample");
        assert_eq!(state["modulation"]["mod_x"]["envelope"]["decay_ms"], 500);
        assert_eq!(state["modulation"]["volume_lfo"]["shape"], "sine");
    }

    #[test]
    fn markers_and_pages_are_found_where_they_are_drawn() {
        let mut channel = Channel {
            track: "t".to_owned(),
            name: "Kick".to_owned(),
            tab: Tab::Sample,
            target: Target::Volume,
            settings: Settings::default(),
            sample: Some(sample()),
            asset: None,
            stale: false,
            saved: None,
            problem: None,
            preview: Preview::default(),
        };
        channel.refresh();
        assert_eq!(
            channel.hit(WAVE.x + 1.0, WAVE.y + 50.0),
            Some(Hit::Marker(Marker::TrimStart))
        );
        assert_eq!(
            channel.hit(WAVE.x + WAVE.w / 3.0, WAVE.y + 50.0),
            Some(Hit::Wave)
        );
        channel.drag_marker(Marker::LoopEnd, 0.5);
        assert!(channel.settings.loop_on);
        assert_eq!(
            channel.hit(WAVE.x + WAVE.w / 2.0, WAVE.y + WAVE.h - 10.0),
            Some(Hit::Marker(Marker::LoopEnd))
        );
        assert!(channel.tune_loop().unwrap().starts_with("Loop end moved"));
        assert_eq!(channel.hit(CLOSE.x + 4.0, CLOSE.y + 4.0), Some(Hit::Close));
        let (control, rect) = control_rects(Tab::Sample)[0];
        assert_eq!(
            channel.hit(rect.x + 2.0, rect.y + 2.0),
            Some(Hit::Control(control))
        );
        channel.press(Control::Declick, false);
        assert_eq!(channel.settings.declick, 1);
        channel.press(Control::Declick, true);
        channel.press(Control::Declick, true);
        assert_eq!(channel.settings.declick, 3);
        assert!(!channel.shapes(None).is_empty());
        channel.tab = Tab::Envelope;
        assert_eq!(
            channel.hit(target_rect(2).x + 2.0, target_rect(2).y + 2.0),
            Some(Hit::Target(Target::ModX))
        );
        assert!(!channel.shapes(None).is_empty());
        let hint = channel.hint(Hit::Control(Control::Attack));
        assert_eq!(hint.name, "Volume envelope attack");
        assert_eq!(hint.value.as_deref(), Some("0 ms"));
        let zone = channel.model_zone().unwrap();
        assert!(zone.get("asset").is_none());
        assert_eq!(zone["sha256"], "0".repeat(64));
    }

    fn channel() -> Channel {
        let mut channel = Channel {
            track: "t".to_owned(),
            name: "Kick".to_owned(),
            tab: Tab::Sample,
            target: Target::Volume,
            settings: Settings::default(),
            sample: Some(sample()),
            asset: None,
            stale: false,
            saved: None,
            problem: None,
            preview: Preview::default(),
        };
        channel.refresh();
        channel
    }

    #[test]
    fn a_saved_zone_reads_back_as_the_same_settings() {
        let mut channel = channel();
        let mut s = Settings {
            declick: 2,
            stretch_mode: 1,
            stretch_pitch: 300.0,
            stretch_mul: 1.5,
            normalize: true,
            reverse: true,
            fade_in: 12.0,
            crossfade: 30.0,
            length: 0.5,
            trim: (0.25, 0.75),
            loop_on: true,
            loop_points: (0.375, 0.625),
            ping_pong: true,
            start_offset: 0.25,
            root: 48.0,
            coarse: -3.0,
            fine: 12.0,
            filter: 2,
            cutoff: 0.5,
            resonance: 0.25,
            pitch_range: 24.0,
            ..Settings::default()
        };
        s.envelopes[Target::Volume.index()].attack = 40.0;
        s.envelopes[Target::Volume.index()].tension = [0.5, -0.25, 0.0];
        s.envelopes[Target::ModX.index()].on = true;
        s.envelopes[Target::ModX.index()].amount = -0.5;
        s.lfos[Target::Volume.index()].on = true;
        s.lfos[Target::Pan.index()].on = true;
        s.lfos[Target::Pan.index()].shape = 3;
        channel.settings = s.clone();
        let zone = channel.model_zone().unwrap();
        let model: xyn_protocol::InstrumentZone =
            serde_json::from_value(zone.clone()).expect("instrument.set takes the zone");
        assert_eq!(model.validate(), Ok(()));
        assert_eq!(Settings::from_state(&zone, 48_000), s);
    }

    #[test]
    fn a_plain_zone_has_none_of_the_samplers_extras() {
        let channel = channel();
        let zone = channel.model_zone().unwrap();
        let model: xyn_protocol::InstrumentZone = serde_json::from_value(zone.clone()).unwrap();
        assert_eq!(model.plugin_only_field(), None, "{zone}");
        assert_eq!(Settings::from_state(&zone, 48_000), Settings::default());
        let args = channel.unsaved().unwrap();
        assert_eq!(args["trackId"], "t");
        let mut channel = channel;
        channel.saved(&args);
        assert!(channel.unsaved().is_none());
        channel.set(Control::Cutoff, 0.5);
        assert!(channel.unsaved().is_some());
    }

    #[test]
    fn an_edit_keeps_the_other_zones_and_the_fields_the_window_lacks() {
        let mut channel = channel();
        let kick = json!({"sha256": "0".repeat(64), "keys": [36, 36], "velocities": [1, 100],
            "gain": 0.5, "pan": -0.25, "choke_group": 2, "root_key": 36});
        let snare = json!({"sha256": "1".repeat(64), "keys": [38, 38]});
        channel.saved = Some(json!({"zones": [kick, snare.clone()]}));
        channel.settings =
            Settings::from_state(&channel.saved.as_ref().unwrap()["zones"][0], 48_000);
        channel.set(Control::Fine, 12.0);
        let args = channel.unsaved().expect("the fine tune is new");
        let zones = args["sampler"]["zones"].as_array().unwrap();
        assert_eq!(zones.len(), 2);
        assert_eq!(zones[1], snare);
        let first = &zones[0];
        for (key, want) in [
            ("keys", json!([36, 36])),
            ("velocities", json!([1, 100])),
            ("gain", json!(0.5)),
            ("pan", json!(-0.25)),
            ("choke_group", json!(2)),
            ("root_key", json!(36)),
            ("fine_cents", json!(12.0)),
        ] {
            assert_eq!(first[key], want, "{key}");
        }
        assert!(
            first.get("gated").is_none(),
            "a one-shot zone stays one-shot"
        );
        let definition: xyn_protocol::SamplerDefinition =
            serde_json::from_value(args["sampler"].clone()).unwrap();
        assert_eq!(definition.validate(), Ok(()));
        channel.saved(&args);
        assert!(channel.unsaved().is_none());
        assert_eq!(channel.zones(), 2);
    }

    #[test]
    fn loop_markers_survive_a_trim_dragged_across_them() {
        let mut channel = channel();
        channel.drag_marker(Marker::LoopStart, 0.3);
        channel.drag_marker(Marker::LoopEnd, 0.4);
        // The sample end dragged in past both loop points, then the loop markers dragged: once a panic.
        channel.drag_marker(Marker::TrimEnd, 0.1);
        channel.drag_marker(Marker::LoopStart, 0.05);
        channel.drag_marker(Marker::LoopEnd, 0.9);
        channel.drag_marker(Marker::TrimStart, 0.95);
        channel.drag_marker(Marker::LoopEnd, 0.0);
        let s = &channel.settings;
        let (ls, le) = s.loop_span();
        assert!(s.trim.0 <= ls && ls <= le && le <= s.trim.1, "{s:?}");
        assert_eq!(s.loop_points, (ls, le));
        assert!(channel.preview.error.is_none());
    }

    #[test]
    fn markers_on_one_spot_can_each_be_picked() {
        let mut channel = channel();
        channel.press(Control::LoopOn, false);
        assert!(channel.settings.loop_on);
        channel.drag_marker(Marker::TrimStart, 0.8);
        let (ls, le) = channel.settings.loop_span();
        assert_eq!((ls, le), (0.8, 0.8));
        let x = WAVE.x + 0.8 * WAVE.w;
        let (top, bottom) = (WAVE.y + 10.0, WAVE.y + WAVE.h - 10.0);
        assert_eq!(
            channel.hit(x - 2.0, top),
            Some(Hit::Marker(Marker::TrimStart))
        );
        assert_eq!(
            channel.hit(x + 2.0, bottom),
            Some(Hit::Marker(Marker::LoopEnd))
        );
        assert_eq!(
            channel.hit(x - 2.0, bottom),
            Some(Hit::Marker(Marker::LoopStart))
        );
        // The loop end, picked, moves out again.
        channel.drag_marker(Marker::TrimEnd, 1.0);
        channel.drag_marker(Marker::LoopEnd, 0.9);
        assert_eq!(channel.settings.loop_span(), (0.8, 0.9));
    }

    #[test]
    fn markers_keep_their_place_when_the_sample_is_reversed() {
        let mut channel = channel();
        channel.drag_marker(Marker::TrimStart, 0.2);
        channel.press(Control::Reverse, false);
        assert!(channel.settings.reverse);
        let x = WAVE.x + 0.2 * WAVE.w;
        assert_eq!(
            channel.hit(x, WAVE.y + 50.0),
            Some(Hit::Marker(Marker::TrimStart))
        );
        assert!((channel.wave_at(x) - 0.2).abs() < 1e-6);
    }

    #[test]
    fn stretch_knobs_wait_for_release_and_the_picture_keeps_the_source() {
        let mut channel = channel();
        let before = channel.preview.clone();
        channel.drag(Control::StretchMul, 2.0);
        assert!(channel.stale);
        assert_eq!(
            channel.preview, before,
            "nothing made while the knob is held"
        );
        channel.settle();
        assert!(!channel.stale);
        assert!((channel.preview.seconds - 2.0).abs() < 0.01);
        // The waveform is still the source's: a stretch only changes the note.
        assert_eq!(channel.preview.wave, before.wave);
        channel.drag(Control::Cutoff, 0.5);
        assert!(!channel.stale, "other knobs work at once");
    }

    #[test]
    fn browsing_goes_on_past_a_sample_that_will_not_load() {
        let mut channel = channel();
        let assets = vec![
            ("a".repeat(64), PathBuf::from("/nowhere/a.wav")),
            ("b".repeat(64), PathBuf::from("/nowhere/b.wav")),
            ("c".repeat(64), PathBuf::from("/nowhere/c.wav")),
        ];
        channel.pick_from(&assets, 0);
        assert!(channel.sample.is_none() && channel.problem.is_some());
        channel.pick_from(&assets, 1);
        assert_eq!(channel.asset, Some("b".repeat(64)));
        channel.pick_from(&assets, 1);
        assert_eq!(channel.asset, Some("c".repeat(64)));
        channel.pick_from(&assets, -1);
        assert_eq!(channel.asset, Some("b".repeat(64)));
    }

    #[test]
    fn assets_copied_into_a_bundle_are_found_inside_it() {
        let hash = "a".repeat(64);
        let linked = "b".repeat(64);
        let project = json!({
            "projectPath": "Song.xyn",
            "assets": {
                hash.clone(): {"path": format!("assets/{hash}"), "sampleRate": 48_000, "frames": 10},
                linked.clone(): {"path": "kicks/808.wav", "rootRelative": true, "sampleRate": 48_000, "frames": 10},
            },
        });
        let assets = assets_in(&project, |_| true);
        let inside = PathBuf::from(format!("Song.xyn/assets/{hash}"));
        let registered = PathBuf::from(format!("assets/{hash}"));
        assert!(assets.contains(&(hash.clone(), inside)));
        assert!(assets.contains(&(linked, PathBuf::from("kicks/808.wav"))));
        // A bare checkpoint file named .xyn, and a plain project, keep their assets where they are registered.
        let bare = assets_in(&project, |_| false);
        assert!(bare.contains(&(hash.clone(), registered.clone())));
        let mut plain = project.clone();
        plain["projectPath"] = json!("Song");
        assert!(assets_in(&plain, |_| true).contains(&(hash, registered)));
    }

    #[test]
    fn asset_paths_are_found_under_the_projects_root() {
        let root = Path::new("/home/me/XynOS/Projects");
        assert_eq!(
            asset_file(Path::new("song/audio/kick.wav"), Some(root)),
            root.join("song/audio/kick.wav")
        );
        assert_eq!(
            asset_file(Path::new("/srv/kick.wav"), Some(root)),
            PathBuf::from("/srv/kick.wav")
        );
    }

    #[test]
    fn every_control_fits_inside_its_group_and_the_window() {
        for tab in [Tab::Sample, Tab::Envelope] {
            for group in groups(tab) {
                let inside: Vec<_> = control_rects(tab)
                    .into_iter()
                    .filter(|(c, _)| group.controls.contains(c))
                    .collect();
                for (control, rect) in inside {
                    assert!(
                        rect.x + rect.w <= group.x + group.w + 0.5,
                        "{control:?} overflows {}",
                        group.title
                    );
                }
                assert!(
                    group.x + group.w <= WIDTH && group.y + GROUP_H <= HEIGHT - 24.0,
                    "{}",
                    group.title
                );
            }
        }
    }
}
