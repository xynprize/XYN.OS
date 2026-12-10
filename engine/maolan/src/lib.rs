//! XynOS engine adapter for `maolan-engine` 0.4.29 (ADR 004).
//!
//! [`MaolanEngine`] implements `xyn_control::EngineControl`, so a `xyn_control::Session` (and
//! the daemon built on it) can drive a real audio engine. First slice: audio tracks, gain, mute,
//! arm, the master's gain and mute, registered audio assets, audio clips (place, trim, split),
//! transport (play, stop, seek, tempo), project restore, and transactions. Everything else is
//! refused with `Unsupported`, so clients see the gap instead of a silent success.
//!
//! This crate is its own Cargo workspace, outside the main one: Maolan needs ALSA and JACK
//! headers, which Codex Cloud does not have. Build it with `nix build .#xyn-engine-maolan`.

mod adapter;
pub mod backend;
pub mod maolan;
pub mod settings;
mod source;
mod state;

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;

pub use adapter::Adapter;
pub use backend::{
    Backend, BackendError, DeviceConfig, DeviceInfo, RecordedMidi, RecordedTake, RecordingStop,
    SILENT_INPUT,
};
pub use maolan::{MAOLAN_VERSION, MaolanBackend, MidiInput};

/// The adapter over one in-process Maolan engine.
pub type MaolanEngine = Adapter<MaolanBackend>;

impl MaolanEngine {
    /// Start Maolan on `device`, keeping its own session files (recordings, peaks) in
    /// `engine_dir`. `asset_root` is the project store root registered asset paths are
    /// relative to.
    pub fn start(
        device: DeviceConfig,
        engine_dir: &std::path::Path,
        asset_root: impl Into<std::path::PathBuf>,
    ) -> Result<Self, BackendError> {
        Ok(
            Adapter::new(MaolanBackend::start(device, engine_dir)?, asset_root)
                .with_wav_dir(engine_dir),
        )
    }
}
