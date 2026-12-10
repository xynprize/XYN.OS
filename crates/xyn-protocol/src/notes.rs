use serde::{Deserialize, Serialize};

pub const MAX_NOTES_PER_EDIT: usize = 512;
pub const MAX_PROJECT_NOTES: usize = 65_536;
pub const MAX_NOTE_PAGE: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Note {
    pub note_id: String,
    pub start_tick: u32,
    pub length_ticks: u32,
    pub pitch: u8,
    pub velocity: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoteAdd {
    pub pattern_id: String,
    pub notes: Vec<Note>,
}

macro_rules! note_edits {
    ($($name:ident { $($field:ident: $ty:ty),* $(,)? }),+ $(,)?) => {$(
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name {
            pub pattern_id: String,
            pub note_ids: Vec<String>,
            $(pub $field: $ty,)*
        }
    )+};
}

note_edits! {
    NoteRemove {},
    NoteMove { tick_delta: i32, pitch_delta: i16 },
    NoteResize { length_ticks: u32, anchor: Option<ResizeAnchor> },
    NoteSetVelocity { velocity: u8 },
    NoteQuantize { grid_ticks: u32, strength: u8, mode: Option<QuantizeMode> },
    NoteTranspose { semitones: i16 },
    NoteDuplicate { tick_delta: i32, new_note_ids: Vec<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ResizeAnchor {
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuantizeMode {
    Start,
    StartAndEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PatternCopyMode {
    Linked,
    Independent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatternDuplicate {
    pub clip_id: String,
    pub new_clip_id: String,
    pub new_pattern_id: Option<String>,
    pub track_id: Option<String>,
    pub start_tick: u32,
    pub mode: PatternCopyMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NotesInRange {
    pub pattern_id: String,
    pub start_tick: u32,
    pub end_tick: u32,
    pub min_pitch: Option<u8>,
    pub max_pitch: Option<u8>,
    pub cursor: Option<usize>,
}
