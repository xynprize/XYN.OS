use serde::{Deserialize, Serialize};

pub const MIN_TEMPO_BPM: f64 = 20.0;
pub const MAX_TEMPO_BPM: f64 = 400.0;

/// An engine or client tempo inside the supported range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Tempo(f64);

impl Default for Tempo {
    fn default() -> Self {
        Self(120.0)
    }
}

impl TryFrom<f64> for Tempo {
    type Error = &'static str;

    fn try_from(bpm: f64) -> Result<Self, Self::Error> {
        if (MIN_TEMPO_BPM..=MAX_TEMPO_BPM).contains(&bpm) {
            Ok(Self(bpm))
        } else {
            Err("expected a finite tempo from 20 to 400 BPM")
        }
    }
}

impl From<Tempo> for f64 {
    fn from(tempo: Tempo) -> Self {
        tempo.0
    }
}

/// What the transport plays, as in FL Studio: the playlist (song), or one pattern looped on
/// one instrument track (pattern). `transport.setPlayMode`; not saved, not undone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase", deny_unknown_fields)]
pub enum PlayMode {
    #[default]
    Song,
    #[serde(rename_all = "camelCase")]
    Pattern {
        pattern_id: String,
        track_id: String,
    },
}

impl PlayMode {
    pub fn is_song(&self) -> bool {
        *self == Self::Song
    }
}

/// An acknowledged transport action. Position is in project ticks at the fixed PPQ.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransportCommand {
    Play,
    Stop,
    Record,
    Seek(u32),
    SetTempo(Tempo),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransportMode {
    #[default]
    Stopped,
    Playing,
    Recording,
}

/// State at the engine's most recent successful transport acknowledgment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransportState {
    pub mode: TransportMode,
    pub position_ticks: u32,
    pub bpm: Tempo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransportSeek {
    #[serde(
        default,
        deserialize_with = "optional_tick",
        skip_serializing_if = "Option::is_none"
    )]
    pub tick: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransportSetTempo {
    pub bpm: Tempo,
}

fn optional_tick<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u32>, D::Error> {
    let tick = f64::deserialize(deserializer)?;
    if !(0.0..=f64::from(u32::MAX)).contains(&tick) || tick.fract() != 0.0 {
        return Err(serde::de::Error::custom(
            "expected a whole tick from 0 through 4294967295",
        ));
    }
    Ok(Some(tick as u32))
}
