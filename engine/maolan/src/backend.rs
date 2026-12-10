//! The seam between the adapter's bookkeeping and the engine it drives.
//!
//! [`Backend`] is deliberately small: blocking calls that each return only after the engine
//! confirmed the change, or failed. The adapter (`crate::adapter`) decides *what* to send; a
//! backend only knows *how*. `crate::maolan::MaolanBackend` is the real one; the unit tests use
//! an in-memory fake, so every rule above this seam is tested without an audio device.

use std::{fmt, path::PathBuf};

/// Maolan's hardware output. Xyn's Master track maps onto it (level and mute).
pub const MASTER_OUTPUT: &str = "hw:out";

/// Audio device request. `device` is a backend name: an ALSA PCM such as `pipewire`, `default`
/// or `null`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceConfig {
    pub device: String,
    /// Capture PCM. Maolan 0.4.29's ALSA backend always opens capture, on `device` when this is
    /// `None`. Recording is not wired yet, so the default is ALSA's silent `null` PCM: starting
    /// the engine never opens a microphone, and playback-only outputs (HDMI) can be used.
    pub input_device: Option<String>,
    pub sample_rate_hz: u32,
    pub period_frames: usize,
    pub nperiods: usize,
}

impl Default for DeviceConfig {
    /// PipeWire's ALSA PCM at 48 kHz, the XynOS clock (docs/05-audio.md).
    fn default() -> Self {
        Self {
            device: "pipewire".into(),
            input_device: Some("null".into()),
            sample_rate_hz: 48_000,
            period_frames: 1024,
            nperiods: 2,
        }
    }
}

/// What the backend actually opened, which can differ from the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceInfo {
    pub sample_rate_hz: u32,
    pub period_frames: usize,
    pub input_channels: usize,
    pub output_channels: usize,
}

/// One audio clip as the engine loads it, in samples at the device rate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipLoad {
    pub clip_id: String,
    /// Absolute path of the source file.
    pub path: PathBuf,
    /// Timeline position of the clip's first sample.
    pub start: u64,
    /// First source sample played.
    pub offset: u64,
    pub length: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    /// The engine answered with a refusal. Nothing changed.
    Rejected(String),
    /// No answer in time. The request may still apply later, so the engine state is unknown.
    Timeout(&'static str),
    /// The engine still answers queries but holds transport requests, because its audio cycle
    /// is stuck: the output device stopped taking audio. `sample` is where the transport was.
    Stalled { sample: u64 },
    /// The engine task or its message channel is gone.
    Disconnected,
}

impl BackendError {
    /// After a timeout or a lost engine the adapter can no longer say what the engine holds.
    pub fn leaves_state_unknown(&self) -> bool {
        !matches!(self, Self::Rejected(_))
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(why) => write!(f, "engine refused the request: {why}"),
            Self::Timeout(what) => write!(f, "engine did not answer in time ({what})"),
            Self::Stalled { .. } => f.write_str("the audio device stopped taking audio"),
            Self::Disconnected => f.write_str("engine disconnected"),
        }
    }
}

impl std::error::Error for BackendError {}

pub type BackendResult<T> = Result<T, BackendError>;

/// Engine primitives, called only from the control thread. Track names are engine names chosen
/// by the adapter; [`MASTER_OUTPUT`] is accepted by [`Backend::set_level`] and
/// [`Backend::toggle_mute`].
pub trait Backend {
    /// Short identifier for logs and evidence, e.g. `maolan-engine 0.4.29`.
    fn identity(&self) -> String;
    fn device(&self) -> DeviceInfo;
    /// A stereo audio track (two inputs for clip lanes, two outputs). Confirmed by a query.
    fn add_track(&mut self, name: &str) -> BackendResult<()>;
    fn remove_track(&mut self, name: &str) -> BackendResult<()>;
    /// Connect the track's first two outputs to the device's first two outputs.
    fn route_to_output(&mut self, name: &str) -> BackendResult<()>;
    fn set_level(&mut self, name: &str, db: f32) -> BackendResult<()>;
    fn toggle_mute(&mut self, name: &str) -> BackendResult<()>;
    fn toggle_arm(&mut self, name: &str) -> BackendResult<()>;
    /// Append a clip to the track's clip list.
    fn add_clip(&mut self, track: &str, clip: &ClipLoad) -> BackendResult<()>;
    /// Remove the clip at `index` in the track's clip list; later clips move down by one.
    fn remove_clip(&mut self, track: &str, index: usize) -> BackendResult<()>;
    fn play(&mut self) -> BackendResult<()>;
    /// Stop and return the transport position in samples. [`BackendError::Stalled`] if the
    /// engine cannot stop because its audio device stopped taking audio.
    fn stop(&mut self) -> BackendResult<u64>;
    fn seek(&mut self, sample: u64) -> BackendResult<()>;
    fn set_tempo(&mut self, bpm: f64) -> BackendResult<()>;
    fn track_names(&mut self) -> BackendResult<Vec<String>>;
    /// Replace the engine with a fresh one on the same device: no tracks, master at 0 dB,
    /// unmuted, transport stopped at zero. Works when the old engine's audio cycle is stuck.
    fn restart(&mut self) -> BackendResult<()>;
}
