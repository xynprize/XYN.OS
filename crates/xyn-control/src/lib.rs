//! Local control plane. Only the engine's preallocated queue endpoints belong on the audio thread.

mod checkpoint;
mod events;
mod history;
mod id;
mod journal;
pub mod libraries;
mod manifests;
pub mod mcp;
mod preview;
mod project;
pub mod rt;
mod session;
pub mod storage;
pub mod unix;

pub use id::fresh_id;
pub use libraries::PluginLocation;
pub use project::render::{PatternEvent, PlacedPattern, placed_patterns};
pub use session::{
    EngineControl, FinishedMidiTake, FinishedTake, MeterTrack, ProjectContext, RecordedNote,
    Session, WaveEncoding,
};
pub use xyn_plugin_scan::Format as PluginFormat;
