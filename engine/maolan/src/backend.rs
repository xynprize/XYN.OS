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
    /// Capture PCM, the source recordings come from. Maolan 0.4.29's ALSA backend always opens
    /// capture. `None` (the default) starts on ALSA's silent `null` PCM, so no microphone is
    /// opened until the user asks for one ([`Backend::want_input`], on the first armed or
    /// monitored track); then the engine restarts capturing from `device`, or, if that has no
    /// capture side (an HDMI output, a VM without a microphone), stays silent and recording is
    /// refused with the reason. `Some("null")` never opens a capture device; any other name is
    /// the user's explicit choice, opened at start, and must open or the engine does not start.
    pub input_device: Option<String>,
    pub sample_rate_hz: u32,
    pub period_frames: usize,
    pub nperiods: usize,
    /// Record from the silent input as if it were a real one (takes of silence). Only for
    /// tests on the `null` device, where no capture device exists.
    pub record_silent_input: bool,
    /// Raw MIDI devices (`/dev/snd/midiC1D0`) to open as inputs once the audio device is open.
    /// One that will not open is reported by `MaolanBackend::midi_inputs` and does not stop the
    /// engine.
    pub midi_inputs: Vec<String>,
}

impl Default for DeviceConfig {
    /// PipeWire's ALSA PCM at 48 kHz, the XynOS clock (docs/05-audio.md).
    fn default() -> Self {
        Self {
            device: "pipewire".into(),
            input_device: None,
            sample_rate_hz: 48_000,
            period_frames: 1024,
            nperiods: 2,
            record_silent_input: false,
            midi_inputs: Vec::new(),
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
    /// Whether a real capture device is open. `false` on the silent `null` PCM: recording is
    /// refused rather than writing silence.
    pub capture: bool,
}

/// The ALSA PCM that captures nothing.
pub const SILENT_INPUT: &str = "null";

/// A take the engine wrote when recording stopped, before Xyn imports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedTake {
    /// Engine track name.
    pub track: String,
    /// Absolute path of the 32-bit float WAV the engine wrote.
    pub path: PathBuf,
    /// Timeline sample of the first frame. The engine already moved it back by the device's
    /// input and output latency, so the take lines up with what was heard.
    pub start: u64,
    pub frames: u64,
    pub channels: u16,
}

/// What a stop ended: the transport position, the takes written, and the takes the engine
/// failed to write (its own words), which are lost.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordingStop {
    pub sample: u64,
    pub takes: Vec<RecordedTake>,
    /// MIDI takes: armed instrument tracks that heard notes while recording.
    pub midi_takes: Vec<RecordedMidi>,
    pub failures: Vec<String>,
}

/// A MIDI take the engine wrote when recording stopped: a Standard MIDI File of what the
/// track's MIDI input played, from `start`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedMidi {
    /// Engine track name.
    pub track: String,
    pub path: PathBuf,
    /// Timeline sample where recording started.
    pub start: u64,
}

/// What a clip plays: an audio source, or a Standard MIDI File into the track's instrument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ClipKind {
    Audio,
    Midi,
}

/// One clip as the engine loads it, in samples at the device rate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipLoad {
    pub clip_id: String,
    pub kind: ClipKind,
    /// Absolute path of the source file (a WAV, or a pattern's MIDI file).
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
    /// Connect the track's first two outputs to the device's first two outputs, and the
    /// device's first two inputs (one mono input to both) to the track's inputs, which an armed
    /// track records from. The engine keeps inputs silent unless input monitoring is on.
    fn route_to_output(&mut self, name: &str) -> BackendResult<()>;
    fn set_level(&mut self, name: &str, db: f32) -> BackendResult<()>;
    fn set_balance(&mut self, name: &str, balance: f32) -> BackendResult<()>;
    fn toggle_phase(&mut self, name: &str) -> BackendResult<()>;
    fn set_swap(&mut self, name: &str, swap: bool) -> BackendResult<()>;
    fn set_stereo_width(&mut self, name: &str, width: f32) -> BackendResult<()>;
    fn toggle_mute(&mut self, name: &str) -> BackendResult<()>;
    fn toggle_arm(&mut self, name: &str) -> BackendResult<()>;
    /// Toggle hearing the track's live input (both input lanes) through its strip.
    fn toggle_input_monitor(&mut self, name: &str) -> BackendResult<()>;
    /// Record-enable: while the transport rolls, armed tracks capture their inputs. Turning it
    /// on while rolling starts the takes at the current position (punch in).
    fn set_record_enabled(&mut self, on: bool) -> BackendResult<()>;
    /// Append a clip to the track's clip list.
    fn add_clip(&mut self, track: &str, clip: &ClipLoad) -> BackendResult<()>;
    /// A track with one MIDI input and a stereo output for an instrument plug-in, and no audio
    /// input (so no audio passthrough).
    fn add_instrument_track(&mut self, name: &str) -> BackendResult<()>;
    /// Load the Xyn Sampler on an instrument track, wire MIDI in and stereo out, and restore
    /// `state` (its JSON state). On a refusal part-way the track holds no instrument.
    fn load_instrument(&mut self, track: &str, state: &[u8]) -> BackendResult<()>;
    fn unload_instrument(&mut self, track: &str) -> BackendResult<()>;
    /// Loop playback between two samples, or `None` for no loop.
    fn set_loop(&mut self, range: Option<(u64, u64)>) -> BackendResult<()>;
    /// Remove the clip at `index` in the track's clip list; later clips move down by one.
    /// `index` counts the track's clips of `kind` (Maolan keeps audio and MIDI clips apart).
    fn remove_clip(&mut self, track: &str, kind: ClipKind, index: usize) -> BackendResult<()>;
    fn play(&mut self) -> BackendResult<()>;
    /// Stop and return the transport position in samples. [`BackendError::Stalled`] if the
    /// engine cannot stop because its audio device stopped taking audio.
    fn stop(&mut self) -> BackendResult<u64>;
    /// Stop while record-enabled, collect the takes the engine writes as it stops, then turn
    /// record-enable off. The engine adds each take to its track's clip list (last); the
    /// caller removes it, because Xyn places the take itself. Errors as [`Backend::stop`].
    fn stop_recording(&mut self) -> BackendResult<RecordingStop>;
    fn seek(&mut self, sample: u64) -> BackendResult<()>;
    fn set_tempo(&mut self, bpm: f64) -> BackendResult<()>;
    fn track_names(&mut self) -> BackendResult<Vec<String>>;
    /// Whether the next [`Backend::restart`] should capture from the default input (`on`) or
    /// stay on the silent one. Returns whether that changes what a restart opens: `false` when
    /// it was already asked, or when the configuration names the input itself.
    fn want_input(&mut self, on: bool) -> bool;
    /// The MIDI input devices that are open, which [`Backend::route_midi_input`] can route.
    fn midi_input_devices(&self) -> Vec<String>;
    /// Route (or stop routing) an open MIDI input device to the track's MIDI input, which its
    /// instrument plays and, when armed, records.
    fn route_midi_input(&mut self, device: &str, track: &str, on: bool) -> BackendResult<()>;
    /// Toggle the track's instrument hearing its live MIDI input. Off (the engine's default),
    /// the engine records the input but keeps it from the instrument while clips play.
    fn toggle_midi_monitor(&mut self, track: &str) -> BackendResult<()>;
    /// Whether a restart would open the default audio input already (asked by
    /// [`Backend::want_input`], or named by the configuration).
    fn wants_input(&self) -> bool;
    /// Replace the engine with a fresh one on the same device: no tracks, master at 0 dB,
    /// unmuted, transport stopped at zero. Works when the old engine's audio cycle is stuck.
    fn restart(&mut self) -> BackendResult<()>;
}
