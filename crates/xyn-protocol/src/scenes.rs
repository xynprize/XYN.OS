use serde::{Deserialize, Serialize};

pub const MAX_SCENES: usize = 128;
pub const MAX_CAPTURE_CLIPS: usize = 32;

macro_rules! args {
    ($($name:ident { $($field:ident: $ty:ty),* $(,)? }),+ $(,)?) => {$(
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name { $(pub $field: $ty,)* }
    )+};
}

args! {
    SceneCreate { scene_id: String, name: String },
    SceneRemove { scene_id: String },
    SceneRename { scene_id: String, name: String },
    SceneReorder { scene_id: String, index: usize },
    SlotSet { scene_id: String, track_id: String, content: SlotContent },
    SlotClear { scene_id: String, track_id: String },
    LaunchSlot { scene_id: String, track_id: String, quantum: Quantum, at_tick: Option<u32> },
    LaunchScene { scene_id: String, quantum: Quantum, at_tick: Option<u32> },
    StopTrack { track_id: String, quantum: Quantum, at_tick: Option<u32> },
    StopAll { quantum: Quantum, at_tick: Option<u32> },
    BackToArrangement { track_id: Option<String>, at_tick: Option<u32> },
    SessionGet { at_tick: Option<u32> },
    SessionCapture { since_tick: u32, until_tick: Option<u32>, clip_ids: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SlotContent {
    Pattern { pattern_id: String },
    AudioClip { clip_id: String },
    Stop,
    NoChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quantum {
    None,
    Beat,
    Bar,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SessionTarget {
    Pattern { pattern_id: String },
    AudioClip { clip_id: String },
    Stop,
    Arrangement,
}

impl SlotContent {
    pub fn launch_target(&self) -> Option<SessionTarget> {
        Some(match self {
            Self::Pattern { pattern_id } => SessionTarget::Pattern {
                pattern_id: pattern_id.clone(),
            },
            Self::AudioClip { clip_id } => SessionTarget::AudioClip {
                clip_id: clip_id.clone(),
            },
            Self::Stop => SessionTarget::Stop,
            Self::NoChange => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchPlan {
    pub tick: u32,
    pub sample: u64,
    pub sample_rate: u32,
    pub changes: Vec<LaunchChange>,
}

/// At the boundary, replace any earlier plan for this track and atomically stop
/// its current source before selecting the new target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchChange {
    pub track_id: String,
    pub target: SessionTarget,
}
