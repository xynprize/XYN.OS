//! Preallocated stereo sampler for real-time and offline engines.

pub mod click;
mod effects;
mod filter;
mod modulation;
mod slices;
mod voice;
mod zone;

use std::{error::Error, fmt, time::Duration};

use voice::{Gate, Slot, Voice};
use zone::{PreparedZone, duration_frames};

pub use effects::{SourceEffects, StretchMode, TimeStretch, precompute, tune_loop};
pub use filter::{Filter, FilterKind, cutoff_hz};
pub use modulation::{Lfo, LfoShape, ModEnvelope, ModTarget, Modulation};
pub use slices::{DEFAULT_SLICE_KEY, slices_to_zones};
pub use zone::{Channels, Declick, Envelope, Interpolation, LoopMode, SamplerZone, TriggerMode};

#[derive(Clone, Copy, Debug)]
pub struct SamplerConfig {
    pub sample_rate: u32,
    pub voice_count: usize,
    pub interpolation: Interpolation,
    /// Linear boundary fade, rounded to output frames and at least two frames.
    pub declick: Duration,
}

impl Default for SamplerConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            voice_count: 32,
            interpolation: Interpolation::CubicHermite,
            declick: Duration::from_millis(1),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    InvalidConfig,
    InvalidZone { index: usize, reason: &'static str },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfig => f.write_str("invalid sampler configuration"),
            Self::InvalidZone { index, reason } => {
                write!(f, "invalid sampler zone {index}: {reason}")
            }
        }
    }
}

impl Error for ConfigError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    NoteOn { channel: u8, key: u8, velocity: u8 },
    NoteOff { channel: u8, key: u8 },
    Sustain { channel: u8, down: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    /// Zero-based frame within the output block.
    pub offset: usize,
    pub message: Message,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessError {
    InvalidOffset { event: usize },
    InvalidMessage { event: usize },
}

impl fmt::Display for ProcessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOffset { event } => {
                write!(f, "invalid sampler event offset at index {event}")
            }
            Self::InvalidMessage { event } => {
                write!(f, "invalid sampler MIDI message at index {event}")
            }
        }
    }
}

impl Error for ProcessError {}

#[derive(Debug)]
pub struct Sampler {
    zones: Vec<PreparedZone>,
    voices: Vec<Slot>,
    interpolation: Interpolation,
    declick: u64,
    sustain: [bool; 16],
    next_note: u64,
    clock: u64,
}

impl Sampler {
    /// Prepare O(zones × 128 + voices) state off the audio thread. Holds
    /// shared PCM in place and allocates no sample buffers.
    pub fn new(config: SamplerConfig, zones: Vec<SamplerZone>) -> Result<Self, ConfigError> {
        if config.sample_rate == 0 || config.voice_count == 0 || config.declick.is_zero() {
            return Err(ConfigError::InvalidConfig);
        }
        let declick = duration_frames(config.declick, config.sample_rate)
            .ok_or(ConfigError::InvalidConfig)?
            .max(2);
        let zones = zones
            .into_iter()
            .enumerate()
            .map(|(index, zone)| {
                PreparedZone::new(zone, config.sample_rate, declick)
                    .map_err(|reason| ConfigError::InvalidZone { index, reason })
            })
            .collect::<Result<_, _>>()?;
        let mut voices = Vec::new();
        voices
            .try_reserve_exact(config.voice_count)
            .map_err(|_| ConfigError::InvalidConfig)?;
        voices.resize_with(config.voice_count, Slot::default);
        Ok(Self {
            zones,
            voices,
            interpolation: config.interpolation,
            declick,
            sustain: [false; 16],
            next_note: 0,
            clock: 0,
        })
    }

    /// Overwrite a stereo block. Sorted events run before their frame, with
    /// simultaneous events applied in slice order. Invalid events leave both
    /// the output and the sampler unchanged.
    ///
    /// Each voice costs O(1) per output frame. A block of F frames costs
    /// O(F × V + E + E_off × V + E_on × (Z + V + M × V)), where V is
    /// pool size, Z is zone count and M is matching layers capped by V.
    /// O(1) auxiliary space, with no allocation, locks or syscalls.
    pub fn process(
        &mut self,
        output: &mut [[f32; 2]],
        events: &[Event],
    ) -> Result<(), ProcessError> {
        validate_events(output.len(), events)?;
        let mut events = events.iter().peekable();
        for (offset, frame) in output.iter_mut().enumerate() {
            while let Some(event) = events.next_if(|event| event.offset == offset) {
                self.apply(event.message);
            }
            let mut mixed = [0.0; 2];
            for voice in &mut self.voices {
                let next = voice.next(&self.zones, self.declick, self.interpolation);
                mixed[0] += next[0];
                mixed[1] += next[1];
            }
            *frame =
                mixed.map(|value| value.clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32);
            self.clock = self.clock.saturating_add(1);
        }
        Ok(())
    }

    /// Apply a message before rendering the next frame. The same voice work
    /// as one event in `process`, with constant auxiliary space.
    pub fn send(&mut self, message: Message) -> Result<(), ProcessError> {
        if !valid_message(message) {
            return Err(ProcessError::InvalidMessage { event: 0 });
        }
        self.apply(message);
        Ok(())
    }

    /// Clear voices and MIDI state in O(voices) without reallocating the pool.
    pub fn reset(&mut self) {
        self.voices.fill_with(Slot::default);
        self.sustain = [false; 16];
        self.next_note = 0;
        self.clock = 0;
    }

    fn apply(&mut self, message: Message) {
        match message {
            Message::NoteOn {
                channel,
                key,
                velocity: 0,
            }
            | Message::NoteOff { channel, key } => {
                self.note_off(channel, key);
            }
            Message::NoteOn {
                channel,
                key,
                velocity,
            } => self.note_on(channel, key, velocity),
            Message::Sustain { channel, down } => self.sustain(channel, down),
        }
    }

    fn note_on(&mut self, channel: u8, key: u8, velocity: u8) {
        let note = self.next_note;
        self.next_note = self.next_note.saturating_add(1);
        let layers = self.voices.len();
        let matching = self
            .zones
            .iter()
            .enumerate()
            .filter(|(_, zone)| zone.matches(key, velocity))
            .take(layers);
        let mut groups = [false; 256];
        for (_, zone) in matching.clone() {
            if let Some(group) = zone.zone.choke_group {
                groups[usize::from(group)] = true;
            }
        }
        for slot in &mut self.voices {
            if slot.voice.as_ref().is_some_and(|voice| {
                voice.channel == channel
                    && self.zones[voice.zone]
                        .zone
                        .choke_group
                        .is_some_and(|group| groups[usize::from(group)])
            }) {
                slot.stop(self.declick);
            }
        }
        for (index, _) in matching {
            let slot = self
                .voices
                .iter_mut()
                .min_by_key(|slot| slot.rank())
                .expect("voice pool is nonempty");
            slot.stop(self.declick);
            let start = self.zones[index].start;
            slot.voice = Some(Voice::new(index, channel, key, note, velocity, start));
        }
    }

    fn note_off(&mut self, channel: u8, key: u8) {
        let held = |voice: &Voice| {
            voice.channel == channel && voice.key == key && matches!(voice.gate, Gate::Held)
        };
        let oldest = self
            .voices
            .iter()
            .filter_map(|slot| slot.voice.as_ref())
            .filter(|voice| held(voice))
            .filter(|voice| self.zones[voice.zone].zone.mode == TriggerMode::Gated)
            .map(|voice| voice.note)
            .min();
        let Some(oldest) = oldest else {
            return;
        };
        for voice in self
            .voices
            .iter_mut()
            .filter_map(|slot| slot.voice.as_mut())
            .filter(|voice| held(voice))
        {
            let zone = &self.zones[voice.zone];
            if voice.note == oldest && zone.zone.mode == TriggerMode::Gated {
                if self.sustain[usize::from(channel)] {
                    voice.gate = Gate::Sustained;
                } else {
                    voice.release(zone, self.declick, self.clock);
                }
            }
        }
    }

    fn sustain(&mut self, channel: u8, down: bool) {
        self.sustain[usize::from(channel)] = down;
        if !down {
            for voice in self
                .voices
                .iter_mut()
                .filter_map(|slot| slot.voice.as_mut())
            {
                if voice.channel == channel && matches!(voice.gate, Gate::Sustained) {
                    voice.release(&self.zones[voice.zone], self.declick, self.clock);
                }
            }
        }
    }
}

fn validate_events(frames: usize, events: &[Event]) -> Result<(), ProcessError> {
    let mut previous = 0;
    for (index, event) in events.iter().enumerate() {
        if event.offset < previous || event.offset >= frames {
            return Err(ProcessError::InvalidOffset { event: index });
        }
        previous = event.offset;
        if !valid_message(event.message) {
            return Err(ProcessError::InvalidMessage { event: index });
        }
    }
    Ok(())
}

fn valid_message(message: Message) -> bool {
    match message {
        Message::NoteOn {
            channel,
            key,
            velocity,
        } => channel < 16 && key <= 127 && velocity <= 127,
        Message::NoteOff { channel, key } => channel < 16 && key <= 127,
        Message::Sustain { channel, .. } => channel < 16,
    }
}
