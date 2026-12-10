use std::{
    fs::File,
    io::{self, Read},
    path::PathBuf,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use xyn_media::{AssetHash, decode_verified_file};
use xyn_sampler::{
    Channels, Declick, Envelope, Filter, FilterKind, Lfo, LfoShape, LoopMode, ModEnvelope,
    ModTarget, Modulation, Sampler, SamplerConfig, SamplerZone, SourceEffects, StretchMode,
    TimeStretch, TriggerMode,
};

const VERSION: u32 = 1;
const MAX_STATE: usize = 1024 * 1024;
const MAX_ZONES: usize = 128;
const MAX_AUDIO_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    zones: Vec<Zone>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Zone {
    asset: PathBuf,
    sha256: String,
    root_key: Option<u8>,
    keys: Option<[u8; 2]>,
    velocities: Option<[u8; 2]>,
    gain: Option<f32>,
    pan: Option<f32>,
    coarse_semitones: Option<i16>,
    fine_cents: Option<f32>,
    trim: Option<[usize; 2]>,
    #[serde(default)]
    reverse: bool,
    #[serde(default)]
    gated: bool,
    loop_points: Option<[usize; 2]>,
    choke_group: Option<u8>,
    envelope: Option<EnvelopeState>,
    /// Fraction 0..1 of the trimmed region where notes start.
    start_offset: Option<f32>,
    #[serde(default)]
    ping_pong: bool,
    declick: Option<DeclickState>,
    effects: Option<EffectsState>,
    modulation: Option<ModulationState>,
    filter: Option<FilterState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvelopeState {
    #[serde(default)]
    delay_ms: u64,
    attack_ms: u64,
    hold_ms: u64,
    decay_ms: u64,
    sustain: f32,
    release_ms: u64,
    #[serde(default)]
    attack_tension: f32,
    #[serde(default)]
    decay_tension: f32,
    #[serde(default)]
    release_tension: f32,
}

impl EnvelopeState {
    fn envelope(&self) -> Envelope {
        Envelope {
            delay: Duration::from_millis(self.delay_ms),
            attack: Duration::from_millis(self.attack_ms),
            hold: Duration::from_millis(self.hold_ms),
            decay: Duration::from_millis(self.decay_ms),
            sustain: self.sustain,
            release: Duration::from_millis(self.release_ms),
            attack_tension: self.attack_tension,
            decay_tension: self.decay_tension,
            release_tension: self.release_tension,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DeclickState {
    Generic,
    Transient,
    Smooth,
    Off,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct EffectsState {
    remove_dc: bool,
    swap_stereo: bool,
    reverse_polarity: bool,
    normalize: bool,
    fade_in_ms: u64,
    fade_out_ms: u64,
    loop_crossfade_ms: u64,
    trim_silence: f32,
    length: Option<f32>,
    stretch: Option<StretchState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StretchState {
    /// `resample` or `stretch`.
    mode: String,
    #[serde(default)]
    pitch_cents: f32,
    multiplier: Option<f32>,
    time_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct ModulationState {
    volume_lfo: Option<LfoState>,
    pan: Option<TargetState>,
    pitch: Option<TargetState>,
    mod_x: Option<TargetState>,
    mod_y: Option<TargetState>,
    pitch_range_semitones: Option<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct TargetState {
    envelope: Option<ModEnvelopeState>,
    lfo: Option<LfoState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModEnvelopeState {
    amount: f32,
    #[serde(flatten)]
    shape: EnvelopeState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LfoState {
    amount: f32,
    /// `sine`, `triangle`, `saw` or `pulse`.
    shape: String,
    rate_hz: f32,
    #[serde(default)]
    delay_ms: u64,
    #[serde(default)]
    attack_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FilterState {
    /// `low_pass`, `low_pass_24`, `high_pass`, `band_pass` or `notch`.
    kind: String,
    cutoff: f32,
    #[serde(default)]
    resonance: f32,
}

impl LfoState {
    fn lfo(&self) -> io::Result<Lfo> {
        let shape = match self.shape.as_str() {
            "sine" => LfoShape::Sine,
            "triangle" => LfoShape::Triangle,
            "saw" => LfoShape::Saw,
            "pulse" => LfoShape::Pulse,
            _ => return Err(bad("unknown LFO shape")),
        };
        Ok(Lfo {
            enabled: true,
            amount: self.amount,
            shape,
            rate_hz: self.rate_hz,
            delay: Duration::from_millis(self.delay_ms),
            attack: Duration::from_millis(self.attack_ms),
        })
    }
}

impl TargetState {
    fn target(&self) -> io::Result<ModTarget> {
        Ok(ModTarget {
            envelope: self
                .envelope
                .as_ref()
                .map_or_else(ModEnvelope::default, |e| ModEnvelope {
                    enabled: true,
                    amount: e.amount,
                    shape: e.shape.envelope(),
                }),
            lfo: self
                .lfo
                .as_ref()
                .map(LfoState::lfo)
                .transpose()?
                .unwrap_or_default(),
        })
    }
}

impl ModulationState {
    fn modulation(&self) -> io::Result<Modulation> {
        let target = |t: &Option<TargetState>| {
            t.as_ref()
                .map(TargetState::target)
                .transpose()
                .map(Option::unwrap_or_default)
        };
        let defaults = Modulation::default();
        Ok(Modulation {
            volume_lfo: self
                .volume_lfo
                .as_ref()
                .map(LfoState::lfo)
                .transpose()?
                .unwrap_or_default(),
            pan: target(&self.pan)?,
            pitch: target(&self.pitch)?,
            mod_x: target(&self.mod_x)?,
            mod_y: target(&self.mod_y)?,
            pitch_range_semitones: self
                .pitch_range_semitones
                .unwrap_or(defaults.pitch_range_semitones),
        })
    }
}

impl EffectsState {
    fn effects(&self) -> io::Result<SourceEffects> {
        let stretch = match &self.stretch {
            None => TimeStretch::default(),
            Some(stretch) => TimeStretch {
                mode: match stretch.mode.as_str() {
                    "resample" => StretchMode::Resample,
                    "stretch" => StretchMode::Stretch,
                    _ => return Err(bad("unknown stretch mode")),
                },
                pitch_cents: stretch.pitch_cents,
                multiplier: stretch.multiplier.unwrap_or(1.0),
                time: stretch.time_ms.map(Duration::from_millis),
            },
        };
        Ok(SourceEffects {
            remove_dc: self.remove_dc,
            swap_stereo: self.swap_stereo,
            reverse_polarity: self.reverse_polarity,
            stretch,
            normalize: self.normalize,
            fade_in: Duration::from_millis(self.fade_in_ms),
            fade_out: Duration::from_millis(self.fade_out_ms),
            loop_crossfade: Duration::from_millis(self.loop_crossfade_ms),
            trim_silence: self.trim_silence,
            length: self.length.unwrap_or(1.0),
        })
    }
}

impl FilterState {
    fn filter(&self) -> io::Result<Filter> {
        let kind = match self.kind.as_str() {
            "off" => FilterKind::Off,
            "low_pass" => FilterKind::LowPass,
            "low_pass_24" => FilterKind::LowPass24,
            "high_pass" => FilterKind::HighPass,
            "band_pass" => FilterKind::BandPass,
            "notch" => FilterKind::Notch,
            _ => return Err(bad("unknown filter kind")),
        };
        Ok(Filter {
            kind,
            cutoff: self.cutoff,
            resonance: self.resonance,
        })
    }
}

#[derive(Debug)]
pub(crate) struct State {
    document: Document,
    zones: Vec<SamplerZone>,
}

fn bad(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

impl Default for State {
    fn default() -> Self {
        Self {
            document: Document {
                version: VERSION,
                zones: Vec::new(),
            },
            zones: Vec::new(),
        }
    }
}

impl State {
    /// Decode and validate on the control thread. O(encoded bytes + decoded
    /// samples + zones × 128). A failed load cannot replace the old state.
    pub(crate) fn load(input: impl Read, rate: u32) -> io::Result<Self> {
        let mut bytes = Vec::new();
        input.take((MAX_STATE + 1) as u64).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_STATE {
            return Err(bad("sampler state exceeds 1 MiB"));
        }
        let document: Document = serde_json::from_slice(&bytes)?;
        if document.version != VERSION || document.zones.len() > MAX_ZONES {
            return Err(bad("unsupported sampler state version or zone count"));
        }

        if serde_json::to_vec(&document)?.len() > MAX_STATE {
            return Err(bad("serialized sampler state exceeds 1 MiB"));
        }
        let mut budget = MAX_AUDIO_BYTES / size_of::<f32>();
        let zones = document
            .zones
            .iter()
            .map(|zone| zone.prepare(&mut budget))
            .collect::<io::Result<_>>()?;
        let state = Self { document, zones };
        state.sampler(rate)?;
        Ok(state)
    }

    pub(crate) fn save(&self, output: impl io::Write) -> io::Result<()> {
        serde_json::to_writer(output, &self.document)?;
        Ok(())
    }

    pub(crate) fn sampler(&self, rate: u32) -> io::Result<Sampler> {
        Sampler::new(
            SamplerConfig {
                sample_rate: rate,
                ..SamplerConfig::default()
            },
            self.zones.clone(),
        )
        .map_err(|err| bad(err.to_string()))
    }
}

impl Zone {
    fn prepare(&self, budget: &mut usize) -> io::Result<SamplerZone> {
        let hash = self.sha256.as_bytes();
        if !self.asset.is_absolute() || hash.len() != 64 || !hash.iter().all(u8::is_ascii_hexdigit)
        {
            return Err(bad("asset requires an absolute path and SHA-256"));
        }
        let mut expected = [0; 32];
        for (index, byte) in expected.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&self.sha256[index * 2..index * 2 + 2], 16)
                .map_err(|_| bad("invalid SHA-256"))?;
        }

        use rustix::fs::{Mode, OFlags, open};
        let file = File::from(open(
            &self.asset,
            OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > MAX_AUDIO_BYTES as u64 {
            return Err(bad("asset must be a regular file at most 256 MiB"));
        }

        let mut pcm = Vec::new();
        let info = decode_verified_file(file, AssetHash(expected), |spec, block| {
            if !matches!(spec.channels, 1 | 2) || block.len() > *budget {
                return Err(bad("asset exceeds sampler channel or PCM limits"));
            }
            *budget -= block.len();
            pcm.try_reserve(block.len())?;
            pcm.extend_from_slice(block);
            Ok(())
        })
        .map_err(|error| bad(error.to_string()))?;

        let channels = match info.spec.channels {
            1 => Channels::Mono,
            2 => Channels::Stereo,
            _ => return Err(bad("sampler asset must be mono or stereo")),
        };
        let mut zone = SamplerZone::new(pcm.into(), channels, info.spec.sample_rate);
        zone.root_key = self.root_key.unwrap_or(zone.root_key);
        if let Some([start, end]) = self.keys {
            zone.keys = start..=end;
        }
        if let Some([start, end]) = self.velocities {
            zone.velocities = start..=end;
        }
        if let Some([start, end]) = self.trim {
            zone.trim = start..end;
        }
        zone.gain = self.gain.unwrap_or(zone.gain);
        zone.pan = self.pan.unwrap_or(zone.pan);
        zone.coarse_semitones = self.coarse_semitones.unwrap_or_default();
        zone.fine_cents = self.fine_cents.unwrap_or_default();
        zone.reverse = self.reverse;
        if self.gated {
            zone.mode = TriggerMode::Gated;
        }
        zone.loop_points = self.loop_points.map(|[start, end]| start..end);
        zone.choke_group = self.choke_group;
        if let Some(env) = &self.envelope {
            zone.envelope = env.envelope();
        }
        zone.start_offset = self.start_offset.unwrap_or_default();
        if self.ping_pong {
            zone.loop_mode = LoopMode::PingPong;
        }
        zone.declick = match self.declick {
            None | Some(DeclickState::Generic) => Declick::Generic,
            Some(DeclickState::Transient) => Declick::Transient,
            Some(DeclickState::Smooth) => Declick::Smooth,
            Some(DeclickState::Off) => Declick::Off,
        };
        if let Some(effects) = &self.effects {
            zone.effects = effects.effects()?;
        }
        if let Some(modulation) = &self.modulation {
            zone.modulation = modulation.modulation()?;
        }
        if let Some(filter) = &self.filter {
            zone.filter = filter.filter()?;
        }
        Ok(zone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_settings_round_trip_into_sampler_types() {
        let zone: Zone = serde_json::from_value(serde_json::json!({
            "asset": "/a.wav", "sha256": "0".repeat(64),
            "gated": true, "loop_points": [10, 20], "ping_pong": true,
            "start_offset": 0.25, "declick": "transient",
            "envelope": {"delay_ms": 5, "attack_ms": 1, "hold_ms": 0, "decay_ms": 10,
                         "sustain": 0.5, "release_ms": 30, "attack_tension": 0.5},
            "effects": {"normalize": true, "loop_crossfade_ms": 8, "length": 0.5,
                        "stretch": {"mode": "stretch", "pitch_cents": -300, "multiplier": 2.0}},
            "modulation": {"pitch_range_semitones": 24,
                           "mod_x": {"envelope": {"amount": -0.5, "attack_ms": 0, "hold_ms": 0,
                                     "decay_ms": 100, "sustain": 0.0, "release_ms": 10}},
                           "volume_lfo": {"amount": 0.3, "shape": "triangle", "rate_hz": 6}},
            "filter": {"kind": "low_pass_24", "cutoff": 0.4, "resonance": 0.2}
        }))
        .unwrap();
        let effects = zone.effects.as_ref().unwrap().effects().unwrap();
        assert!(effects.normalize);
        assert_eq!(effects.stretch.mode, StretchMode::Stretch);
        assert_eq!(effects.length, 0.5);
        let modulation = zone.modulation.as_ref().unwrap().modulation().unwrap();
        assert!(modulation.mod_x.envelope.enabled);
        assert_eq!(modulation.mod_x.envelope.amount, -0.5);
        assert_eq!(modulation.volume_lfo.shape, LfoShape::Triangle);
        assert!(!modulation.pan.lfo.enabled);
        let filter = zone.filter.as_ref().unwrap().filter().unwrap();
        assert_eq!(filter.kind, FilterKind::LowPass24);
        assert_eq!(
            zone.envelope.as_ref().unwrap().envelope().delay,
            Duration::from_millis(5)
        );
        // Saved again, it reads back the same.
        let again: Zone = serde_json::from_str(&serde_json::to_string(&zone).unwrap()).unwrap();
        assert_eq!(
            serde_json::to_value(&again).unwrap(),
            serde_json::to_value(&zone).unwrap()
        );
    }

    #[test]
    fn unknown_settings_are_refused() {
        let bad_shape = serde_json::json!({"amount": 1.0, "shape": "wobble", "rate_hz": 1.0});
        let lfo: LfoState = serde_json::from_value(bad_shape).unwrap();
        assert!(lfo.lfo().is_err());
        assert!(
            serde_json::from_value::<EffectsState>(serde_json::json!({"bitcrush": true})).is_err()
        );
    }
}
