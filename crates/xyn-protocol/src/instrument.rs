//! What an instrument track sounds like: the Xyn Sampler definition saved with the project.
//!
//! The zone shape is the Xyn Sampler plug-in's own state document (`xyn-plugin-wrap`'s
//! `state.rs`): the same snake_case fields and nesting, so the sampler window, the project and
//! the plug-in share one shape. One difference: a zone names its sound by `sha256`, a registered
//! asset hash, and has no `asset` path. The project never stores machine paths; the live engine
//! and the export resolve each hash through the asset store, as they do for audio clips.
//!
//! The model checks what it can (hash form, key and velocity ranges, plain numeric ranges).
//! The plug-in validates the rest when it loads, so a bad advanced value comes back from the
//! engine as a load failure.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Zones per instrument, the Xyn Sampler plug-in's own state limit.
pub const MAX_INSTRUMENT_ZONES: usize = 128;

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

fn is_zero_ms(value: &u64) -> bool {
    *value == 0
}

/// Volume envelope, every stage given (the plug-in's `EnvelopeState`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneEnvelope {
    #[serde(default, skip_serializing_if = "is_zero_ms")]
    pub delay_ms: u64,
    pub attack_ms: u64,
    pub hold_ms: u64,
    pub decay_ms: u64,
    /// Linear level from 0 to 1.
    pub sustain: f32,
    pub release_ms: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub attack_tension: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub decay_tension: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub release_tension: f32,
}

impl ZoneEnvelope {
    /// Only the five stages, which the export's envelope also has.
    pub fn is_plain(&self) -> bool {
        self.delay_ms == 0
            && self.attack_tension == 0.0
            && self.decay_tension == 0.0
            && self.release_tension == 0.0
    }
}

/// One sample mapped over a key and velocity range. An absent field keeps the plug-in's
/// default: root key 60, every key, velocities 1 to 127, unity gain, centred, one-shot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstrumentZone {
    /// Registered asset hash (64 lowercase hex).
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_key: Option<u8>,
    /// Inclusive key range, 0 to 127.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<[u8; 2]>,
    /// Inclusive velocity range, 0 to 127.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocities: Option<[u8; 2]>,
    /// Linear amplitude gain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gain: Option<f32>,
    /// Stereo balance from -1 (left) to 1 (right).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coarse_semitones: Option<i16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fine_cents: Option<f32>,
    /// Half-open source frame interval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim: Option<[usize; 2]>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse: bool,
    /// The note-off starts the release (loops need this); otherwise the sample plays out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gated: bool,
    /// Half-open source frame interval; gated zones only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_points: Option<[usize; 2]>,
    /// Zones in one group choke older notes on the same MIDI channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choke_group: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<ZoneEnvelope>,
    /// Fraction 0 to 1 of the trimmed region where notes start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_offset: Option<f32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ping_pong: bool,
    /// The plug-in's declick mode (`generic`, `transient`, `smooth` or `off`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declick: Option<Value>,
    /// The plug-in's sample effects, time stretch included; validated by the plug-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<Value>,
    /// The plug-in's LFOs and modulation targets; validated by the plug-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modulation: Option<Value>,
    /// The plug-in's zone filter; validated by the plug-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Value>,
}

impl InstrumentZone {
    /// The whole sample on every key, rooted at middle C, gated. The export's pattern
    /// rendering used exactly this before instruments were saved.
    pub fn whole(sha256: impl Into<String>) -> Self {
        Self {
            sha256: sha256.into(),
            root_key: None,
            keys: None,
            velocities: None,
            gain: None,
            pan: None,
            coarse_semitones: None,
            fine_cents: None,
            trim: None,
            reverse: false,
            gated: true,
            loop_points: None,
            choke_group: None,
            envelope: None,
            start_offset: None,
            ping_pong: false,
            declick: None,
            effects: None,
            modulation: None,
            filter: None,
        }
    }

    /// The first field set that only the plug-in plays (the WAV export does not yet).
    pub fn plugin_only_field(&self) -> Option<&'static str> {
        [
            ("start_offset", self.start_offset.is_some()),
            ("ping_pong", self.ping_pong),
            ("declick", self.declick.is_some()),
            ("effects", self.effects.is_some()),
            ("modulation", self.modulation.is_some()),
            ("filter", self.filter.is_some()),
            (
                "an envelope delay or tension",
                self.envelope.is_some_and(|env| !env.is_plain()),
            ),
        ]
        .into_iter()
        .find_map(|(field, set)| set.then_some(field))
    }

    /// Ranges and values that every consumer accepts. Asset existence and frame bounds are
    /// checked where the asset store is known; advanced fields by the plug-in.
    pub fn validate(&self) -> Result<(), &'static str> {
        let hash = self.sha256.as_bytes();
        if hash.len() != 64
            || !hash
                .iter()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
        {
            return Err("zone sha256 must be a 64-character lowercase SHA-256");
        }
        let range = |[low, high]: [u8; 2]| low <= high && high <= 127;
        if self.root_key.is_some_and(|key| key > 127)
            || !self.keys.is_none_or(range)
            || !self.velocities.is_none_or(range)
        {
            return Err("zone keys and velocities must be ordered ranges in 0–127");
        }
        if self
            .gain
            .is_some_and(|gain| !gain.is_finite() || gain < 0.0)
        {
            return Err("zone gain must be a finite non-negative linear gain");
        }
        if self.pan.is_some_and(|pan| !(-1.0..=1.0).contains(&pan)) {
            return Err("zone pan must be from -1 to 1");
        }
        if self
            .coarse_semitones
            .is_some_and(|semi| !(-48..=48).contains(&semi))
        {
            return Err("zone coarse tuning must be from -48 to 48 semitones");
        }
        if self
            .fine_cents
            .is_some_and(|cents| !(-100.0..=100.0).contains(&cents))
        {
            return Err("zone fine tuning must be from -100 to 100 cents");
        }
        if self.trim.is_some_and(|[start, end]| start >= end) {
            return Err("zone trim must be a non-empty frame interval");
        }
        if let Some([start, end]) = self.loop_points {
            if start >= end {
                return Err("zone loop must be a non-empty frame interval");
            }
            if !self.gated {
                return Err("zone loops require a gated zone");
            }
        }
        if self
            .envelope
            .is_some_and(|env| !(0.0..=1.0).contains(&env.sustain))
        {
            return Err("zone envelope sustain must be from 0 to 1");
        }
        if self
            .start_offset
            .is_some_and(|offset| !(0.0..=1.0).contains(&offset))
        {
            return Err("zone start offset must be from 0 to 1");
        }
        if !self.declick.as_ref().is_none_or(Value::is_string)
            || [&self.effects, &self.modulation, &self.filter]
                .iter()
                .any(|field| !field.as_ref().is_none_or(Value::is_object))
        {
            return Err("zone declick must be a name, and effects, modulation and filter objects");
        }
        Ok(())
    }
}

/// An instrument track's sampler: its zones, in priority order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SamplerDefinition {
    pub zones: Vec<InstrumentZone>,
}

impl SamplerDefinition {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.zones.is_empty() || self.zones.len() > MAX_INSTRUMENT_ZONES {
            return Err("a sampler needs 1–128 zones");
        }
        self.zones.iter().try_for_each(InstrumentZone::validate)
    }

    /// Every registered asset the definition plays, in zone order (may repeat).
    pub fn assets(&self) -> impl Iterator<Item = &str> {
        self.zones.iter().map(|zone| zone.sha256.as_str())
    }
}

/// `instrument.set`: replace an instrument track's whole sampler definition, or clear it with
/// `sampler: null`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstrumentSet {
    pub track_id: String,
    /// Required: an explicit `null` clears, an omitted field is refused.
    #[serde(deserialize_with = "required_nullable")]
    pub sampler: Option<SamplerDefinition>,
}

fn required_nullable<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SamplerDefinition>, D::Error> {
    Option::deserialize(deserializer)
}

/// `instrument.setSample`: the one-zone default over one registered asset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InstrumentSetSample {
    pub track_id: String,
    pub asset: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn a_bare_zone_takes_the_plugin_defaults_and_round_trips() {
        let zone: InstrumentZone = serde_json::from_value(json!({"sha256":HASH})).unwrap();
        assert!(!zone.gated && zone.keys.is_none());
        assert_eq!(serde_json::to_value(&zone).unwrap(), json!({"sha256":HASH}));
        let full = json!({"sha256":HASH,"root_key":36,"keys":[36,36],"gated":true,
            "envelope":{"delay_ms":5,"attack_ms":1,"hold_ms":0,"decay_ms":0,"sustain":1.0,
                "release_ms":10,"attack_tension":0.5},
            "start_offset":0.25,"ping_pong":true,"declick":"smooth",
            "effects":{"normalize":true},"filter":{"kind":"low_pass"}});
        let zone: InstrumentZone = serde_json::from_value(full.clone()).unwrap();
        assert_eq!(serde_json::to_value(&zone).unwrap(), full);
        assert_eq!(zone.validate(), Ok(()));
        assert_eq!(zone.plugin_only_field(), Some("start_offset"));
        assert_eq!(InstrumentZone::whole(HASH).plugin_only_field(), None);
    }

    #[test]
    fn bad_zones_are_refused() {
        let base = InstrumentZone::whole(HASH);
        type Edit = Box<dyn Fn(&mut InstrumentZone)>;
        let cases: Vec<Edit> = vec![
            Box::new(|zone| zone.sha256 = "ABC".into()),
            Box::new(|zone| zone.sha256 = HASH.to_uppercase()),
            Box::new(|zone| zone.root_key = Some(128)),
            Box::new(|zone| zone.keys = Some([70, 60])),
            Box::new(|zone| zone.velocities = Some([0, 128])),
            Box::new(|zone| zone.pan = Some(1.5)),
            Box::new(|zone| zone.gain = Some(f32::NAN)),
            Box::new(|zone| zone.trim = Some([10, 10])),
            Box::new(|zone| zone.start_offset = Some(2.0)),
            Box::new(|zone| zone.declick = Some(json!(3))),
            Box::new(|zone| zone.effects = Some(json!([]))),
            Box::new(|zone| {
                zone.gated = false;
                zone.loop_points = Some([0, 10]);
            }),
        ];
        for (index, case) in cases.iter().enumerate() {
            let mut zone = base.clone();
            case(&mut zone);
            assert!(zone.validate().is_err(), "case {index}");
        }
        assert!(SamplerDefinition { zones: vec![] }.validate().is_err());
        assert!(
            serde_json::from_value::<InstrumentZone>(json!({"sha256":HASH,"asset":"/x"})).is_err()
        );
    }

    #[test]
    fn instrument_set_needs_an_explicit_sampler_or_null() {
        let track = "00000000-0000-4000-8000-000000000001";
        let clear: InstrumentSet =
            serde_json::from_value(json!({"trackId":track,"sampler":null})).unwrap();
        assert!(clear.sampler.is_none());
        assert!(serde_json::from_value::<InstrumentSet>(json!({"trackId":track})).is_err());
    }
}
