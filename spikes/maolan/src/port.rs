//! Engine-neutral backend port. Every engine spike implements [`EngineBackend`]; nothing above
//! this module knows which engine is running (dependency inversion, ADR 008).

use serde::{Deserialize, Serialize};
use std::{fmt, path::PathBuf, time::Duration};
use uuid::Uuid;
use xyn_model::GainDb;

/// Audio device request. `device` is backend-specific (an ALSA PCM name or `jack`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceSpec {
    pub device: String,
    pub input_device: Option<String>,
    pub sample_rate_hz: u32,
    pub period_frames: usize,
    pub nperiods: usize,
    /// Hardware capture channel that record and round-trip scenarios read (0-based).
    #[serde(default)]
    pub input_port: usize,
}

/// What the backend actually opened, which can differ from the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub sample_rate_hz: u32,
    pub period_frames: usize,
    pub input_channels: usize,
    pub output_channels: usize,
}

/// A track as the Xyn model describes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackSpec {
    pub id: Uuid,
    pub name: String,
    pub inputs: usize,
    pub outputs: usize,
}

/// An audio clip placed on a track, in samples at the device rate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipSpec {
    pub id: Uuid,
    pub source: PathBuf,
    pub start: usize,
    pub length: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Play,
    Stop,
    Record,
}

/// A take the engine wrote while recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordedTake {
    pub track: Uuid,
    pub path: PathBuf,
    pub start: usize,
    pub length: usize,
}

/// Backend failures, mapped one-to-one onto Control API error codes by the dispatcher.
#[derive(Debug, Clone, PartialEq)]
pub enum BackendError {
    NotFound(String),
    Rejected(String),
    Timeout(&'static str),
    Unsupported(&'static str),
    Disconnected,
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(what) => write!(f, "not found: {what}"),
            Self::Rejected(why) => write!(f, "engine rejected request: {why}"),
            Self::Timeout(what) => write!(f, "timed out waiting for {what}"),
            Self::Unsupported(what) => write!(f, "unsupported by this backend: {what}"),
            Self::Disconnected => write!(f, "engine disconnected"),
        }
    }
}

impl std::error::Error for BackendError {}

pub type BackendResult<T> = Result<T, BackendError>;

/// The engine port. Calls return only after the engine confirmed the change (or failed), so the
/// dispatcher can report `applied` truthfully (contracts/control-api.md).
#[allow(async_fn_in_trait)] // Static dispatch only; no Send bound needed in the spike.
pub trait EngineBackend {
    /// Short identifier recorded in evidence, e.g. `maolan-engine 0.4.29`.
    fn identity(&self) -> String;
    async fn open_device(&mut self, spec: &DeviceSpec) -> BackendResult<DeviceInfo>;
    async fn create_track(&mut self, spec: &TrackSpec) -> BackendResult<()>;
    async fn remove_track(&mut self, id: Uuid) -> BackendResult<()>;
    async fn place_clip(&mut self, track: Uuid, clip: &ClipSpec) -> BackendResult<()>;
    async fn set_gain(&mut self, track: Uuid, gain: GainDb) -> BackendResult<()>;
    /// Route the track's first two outputs to the device's first two outputs.
    async fn route_to_device(&mut self, track: Uuid) -> BackendResult<()>;
    /// Route the device's first input to the track's first input.
    async fn route_from_device(&mut self, track: Uuid) -> BackendResult<()>;
    async fn set_armed(&mut self, track: Uuid, armed: bool) -> BackendResult<()>;
    async fn seek(&mut self, sample: usize) -> BackendResult<()>;
    async fn transport(&mut self, command: Transport) -> BackendResult<()>;
    /// Takes written since the last call.
    fn drain_takes(&mut self) -> Vec<RecordedTake>;
    /// Track IDs the engine reports it holds right now.
    async fn engine_tracks(&mut self) -> BackendResult<Vec<Uuid>>;
    async fn render(
        &mut self,
        track: Uuid,
        out: &std::path::Path,
        start: usize,
        length: usize,
    ) -> BackendResult<PathBuf>;
    /// Device round trip in frames from an in-engine MLS/MTDM measurement, if the backend has one.
    async fn measure_round_trip(&mut self, within: Duration) -> BackendResult<f64>;
    async fn xruns(&mut self) -> u64;
    async fn shutdown(self) -> BackendResult<()>;
}
