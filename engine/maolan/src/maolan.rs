//! The real backend: one in-process `maolan-engine` 0.4.29. The only module that names Maolan
//! types. Lifted from the D04 spike (`spikes/maolan/src/maolan.rs`) and made blocking.
//!
//! Maolan's client API is an async message bus. Requests are echoed back as
//! `Response(Ok(action))` and failures as `Response(Err(text))`, with no request ID. So the
//! backend sends one request at a time, treats an error seen before the matching echo as that
//! request's failure, and confirms track creation and removal with a query, because the spike
//! saw echoes for requests the engine had not carried out (SPIKE.md, finding F3).
//!
//! Threads: the engine's task and this backend's pump run on a small Tokio runtime the backend
//! owns. The control thread blocks on that runtime for each request, with a timeout. The pump
//! reads the engine's broadcast channel all the time, because Maolan *awaits* each send to a
//! client (a 32-slot channel): a client that stops reading stalls the whole engine loop.
//! Nothing here runs on an audio thread.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use maolan_engine::{
    clap::ClapPluginState,
    client::Client,
    kind::Kind,
    message::{Action, Event, Message, PluginGraphNode, QueryReply},
};
use tokio::{
    runtime::Runtime,
    sync::mpsc::{self, Receiver},
    task::JoinHandle,
    time::Instant,
};

use crate::backend::{
    Backend, BackendError, BackendResult, ClipKind, ClipLoad, DeviceConfig, DeviceInfo,
    MASTER_OUTPUT, RecordedMidi, RecordedTake, RecordingStop, SILENT_INPUT,
};

/// The Xyn Sampler's CLAP ID, and the instance ID the adapter gives it on every instrument
/// track (one instrument per track).
const SAMPLER_ID: &str = "org.xynos.sampler";
const SAMPLER_FILE: &str = "XynSampler.clap";
const INSTRUMENT: usize = 1;

/// How Maolan should find the sampler: `<file>::<id>` from the first `CLAP_PATH` directory
/// that holds the bundle (xynd's unit sets it), else the bare ID, which makes Maolan scan
/// every CLAP path. O(CLAP_PATH entries) stats.
fn sampler_spec() -> String {
    std::env::var_os("CLAP_PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(SAMPLER_FILE))
        .find(|file| file.is_file())
        .map_or_else(
            || SAMPLER_ID.to_owned(),
            |file| format!("{}::{SAMPLER_ID}", file.display()),
        )
}

fn kind_of(kind: ClipKind) -> Kind {
    match kind {
        ClipKind::Audio => Kind::Audio,
        ClipKind::Midi => Kind::MIDI,
    }
}

/// Pinned engine version (ADR 004), reported by [`Backend::identity`].
pub const MAOLAN_VERSION: &str = "maolan-engine 0.4.29";

/// Replies waiting for the control thread. Requests are sent one at a time and stale replies
/// are drained before each, so this only fills if the engine floods unsolicited responses.
const REPLY_CAPACITY: usize = 1024;
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
const QUIT_GRACE: Duration = Duration::from_millis(300);
/// Maolan holds Stop and edits, unlike Play, Pause, Quit and queries, until the audio cycle in
/// flight ends: a period, tens of milliseconds. If a held request is still unanswered after this
/// long, the adapter asks for the transport state, which Maolan answers at once. An answer means
/// the engine is idle and the request is stuck behind a cycle that does not end, because the
/// output device stopped taking audio. The control socket's clients wait 3 s for a reply, so the
/// check and a restart must fit well inside that.
const STALL_AFTER: Duration = Duration::from_secs(1);
/// At login, PipeWire's session manager adds the sound card a moment after the user services
/// start, and until then the `pipewire` PCM refuses its parameters (`snd_pcm_hw_params`:
/// ENOENT). A refused open is retried on a fresh engine for this long before it is reported.
const OPEN_PATIENCE: Duration = Duration::from_secs(20);
const OPEN_RETRY: Duration = Duration::from_millis(500);
/// How long a stop that ends a recording may take: Maolan writes the takes first.
const RECORDING_STOP_TIMEOUT: Duration = Duration::from_secs(120);
/// Maolan's hardware input, the source of every armed track.
const HARDWARE_INPUT: &str = "hw:in";

/// Counters the pump updates; readable from the control thread.
#[derive(Debug, Default)]
pub struct Counters {
    pub xruns: AtomicU64,
    /// Replies dropped because nobody was reading. Should stay zero.
    pub dropped_replies: AtomicU64,
}

#[derive(Debug)]
struct Link {
    client: Client,
    replies: Receiver<Message>,
    pump: JoinHandle<()>,
}

/// Drives one in-process Maolan engine.
#[derive(Debug)]
pub struct MaolanBackend {
    runtime: Runtime,
    link: Link,
    config: DeviceConfig,
    session_dir: PathBuf,
    device: DeviceInfo,
    /// Capture from the default input at the next prepare ([`Backend::want_input`]).
    input_wanted: bool,
    counters: Arc<Counters>,
    midi_inputs: Vec<MidiInput>,
}

/// A MIDI input the configuration asked for, and whether the engine opened it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiInput {
    pub device: String,
    /// Why it is not open, or `None` when it is.
    pub refused: Option<String>,
}

/// Forward responses and query replies to the control thread; keep counters from events;
/// drop everything else. Never blocks the engine: a full reply queue drops the reply.
async fn pump(mut rx: Receiver<Message>, tx: mpsc::Sender<Message>, counters: Arc<Counters>) {
    while let Some(message) = rx.recv().await {
        if let Message::Event(Event::AudioXruns { count }) = message {
            counters.xruns.store(count, Ordering::Relaxed);
            continue;
        }
        let reply = matches!(message, Message::Response(_) | Message::QueryReply(_));
        if reply && tx.try_send(message).is_err() {
            counters.dropped_replies.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl MaolanBackend {
    /// Start an engine whose recordings and peak files live under `session_dir`, and open the
    /// audio device. Blocks until the device is open or refused.
    pub fn start(config: DeviceConfig, session_dir: &Path) -> BackendResult<Self> {
        std::fs::create_dir_all(session_dir)
            .map_err(|err| BackendError::Rejected(format!("engine session directory: {err}")))?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("xyn-maolan")
            .enable_all()
            .build()
            .map_err(|err| BackendError::Rejected(format!("engine runtime: {err}")))?;
        let counters = Arc::new(Counters::default());
        let link = runtime.block_on(connect(Arc::clone(&counters)));
        let mut backend = Self {
            runtime,
            link,
            config,
            session_dir: session_dir.to_path_buf(),
            device: DeviceInfo {
                sample_rate_hz: 0,
                period_frames: 0,
                input_channels: 0,
                output_channels: 0,
                capture: false,
            },
            input_wanted: false,
            counters,
            midi_inputs: Vec::new(),
        };
        backend.prepare_patiently()?;
        Ok(backend)
    }

    pub fn counters(&self) -> &Counters {
        &self.counters
    }

    /// The counters, to read from another thread (the daemon's status file).
    pub fn shared_counters(&self) -> Arc<Counters> {
        Arc::clone(&self.counters)
    }

    /// The device as asked for.
    pub fn config(&self) -> &DeviceConfig {
        &self.config
    }

    /// The MIDI inputs the configuration named, each open or with the engine's refusal.
    pub fn midi_inputs(&self) -> &[MidiInput] {
        &self.midi_inputs
    }

    /// Open the configured MIDI inputs. A refusal is kept and logged, never fatal: a controller
    /// that was unplugged must not keep the engine from starting.
    fn open_midi_inputs(&mut self) {
        let wanted = self.config.midi_inputs.clone();
        self.midi_inputs = wanted
            .into_iter()
            .map(|device| {
                let refused = self
                    .request(
                        Action::OpenMidiInputDevice(device.clone()),
                        "MIDI input",
                        |a| matches!(a, Action::OpenMidiInputDevice(_)),
                    )
                    .err()
                    .map(|err| err.to_string());
                if let Some(why) = &refused {
                    tracing::warn!(%device, %why, "MIDI input not opened");
                }
                MidiInput { device, refused }
            })
            .collect();
    }

    /// [`Self::prepare`], retrying a refused open on a fresh engine until [`OPEN_PATIENCE`]
    /// runs out. Shared by start and restart.
    fn prepare_patiently(&mut self) -> BackendResult<()> {
        let deadline = std::time::Instant::now() + OPEN_PATIENCE;
        loop {
            match self.prepare() {
                Err(BackendError::Rejected(why)) if std::time::Instant::now() < deadline => {
                    tracing::warn!(device = %self.config.device, %why, "audio device not ready; retrying");
                    std::thread::sleep(OPEN_RETRY);
                    self.reconnect();
                }
                done => return done,
            }
        }
    }

    /// Session path, device, clip playback on. With the default input (`input_device` unset),
    /// the engine captures nothing until the user asked for an input; then a device whose
    /// capture side refuses to open is opened again on a fresh engine with the silent input:
    /// playback works, recording is refused. If that fails too, the output is the problem and
    /// the error is the first one.
    fn prepare(&mut self) -> BackendResult<()> {
        let input = match &self.config.input_device {
            Some(name) => Some(name.clone()),
            None if self.input_wanted => None,
            None => Some(SILENT_INPUT.to_owned()),
        };
        match self.prepare_with(input.clone()) {
            Err(BackendError::Rejected(why)) if input.is_none() => {
                self.reconnect();
                match self.prepare_with(Some(SILENT_INPUT.to_owned())) {
                    Ok(()) => {
                        tracing::warn!(
                            device = %self.config.device,
                            %why,
                            "the audio input did not open; recording is refused until engine.restart"
                        );
                        Ok(())
                    }
                    Err(_) => Err(BackendError::Rejected(why)),
                }
            }
            done => done,
        }
    }

    fn prepare_with(&mut self, input: Option<String>) -> BackendResult<()> {
        let path = self.session_dir.to_string_lossy().into_owned();
        self.request(Action::SetSessionPath(path), "session path", |a| {
            matches!(a, Action::SetSessionPath(_))
        })?;
        self.device = self.open_device(input)?;
        self.open_midi_inputs();
        self.request(Action::SetClipPlaybackEnabled(true), "clip playback", |a| {
            matches!(a, Action::SetClipPlaybackEnabled(_))
        })?;
        tracing::info!(device = %self.config.device, info = ?self.device, "{MAOLAN_VERSION} ready");
        Ok(())
    }

    fn open_device(&mut self, input: Option<String>) -> BackendResult<DeviceInfo> {
        let config = &self.config;
        // Maolan captures from the output device when no input is named.
        let capture = config.record_silent_input
            || input.as_deref().unwrap_or(&config.device) != SILENT_INPUT;
        // Maolan 0.4.29 reports the rate its *capture* PCM negotiated, and the silent `null`
        // capture accepts any rate. Ask the playback PCM first, the way Maolan's ALSA driver
        // does (nearest rate), so the engine never runs one clock while the output plays another.
        let playback = playback_rate(&config.device, config.sample_rate_hz)?;
        if playback != config.sample_rate_hz {
            return Err(BackendError::Rejected(format!(
                "the output device {} cannot play at {} Hz (nearest: {playback} Hz); \
                 start the engine at that rate",
                config.device, config.sample_rate_hz
            )));
        }
        let action = Action::OpenAudioDevice {
            device: config.device.clone(),
            input_device: input,
            sample_rate_hz: i32::try_from(config.sample_rate_hz)
                .map_err(|_| BackendError::Rejected("sample rate out of range".into()))?,
            bits: 32,
            exclusive: false,
            period_frames: config.period_frames,
            nperiods: config.nperiods,
            sync_mode: true,
            io_latency_calibration: None,
            actual_period_frames: 0,
            input_channels: 0,
            output_channels: 0,
            bytes_per_frame: 0,
            ring_buffer_multiplier: 0,
            auto_open_midi_devices: false,
        };
        let echo = self.request(action, "audio device", |a| {
            matches!(a, Action::OpenAudioDevice { .. })
        })?;
        let Action::OpenAudioDevice {
            sample_rate_hz,
            actual_period_frames,
            input_channels,
            output_channels,
            ..
        } = echo
        else {
            unreachable!("the echo matcher only accepts OpenAudioDevice");
        };
        let sample_rate_hz = u32::try_from(sample_rate_hz)
            .map_err(|_| BackendError::Rejected("device reported a negative rate".into()))?;
        if sample_rate_hz != playback {
            return Err(BackendError::Rejected(format!(
                "the engine clock runs at {sample_rate_hz} Hz but the output device plays at \
                 {playback} Hz"
            )));
        }
        Ok(DeviceInfo {
            sample_rate_hz,
            period_frames: actual_period_frames,
            input_channels,
            output_channels,
            capture: capture && input_channels > 0,
        })
    }

    /// Drop replies that arrived since the last request, so a stale error is never blamed on
    /// the next one.
    fn drain(&mut self) {
        while self.link.replies.try_recv().is_ok() {}
    }

    /// Send one request and wait for its echo. An error seen first is this request's failure.
    /// A request still unanswered after [`STALL_AFTER`] while the engine answers a transport
    /// query is [`BackendError::Stalled`].
    fn request(
        &mut self,
        action: Action,
        what: &'static str,
        is_echo: impl Fn(&Action) -> bool,
    ) -> BackendResult<Action> {
        self.exchange(action, what, is_echo, REPLY_TIMEOUT, None)
    }

    /// [`Self::request`], waiting up to `timeout`. With `seen`, every other response that
    /// arrives before the echo, error or not, is kept there instead of failing the request:
    /// the engine reports what a request caused (written takes, failed writes) that way.
    fn exchange(
        &mut self,
        action: Action,
        what: &'static str,
        is_echo: impl Fn(&Action) -> bool,
        timeout: Duration,
        mut seen: Option<&mut Vec<Result<Action, String>>>,
    ) -> BackendResult<Action> {
        self.drain();
        let Self { runtime, link, .. } = self;
        runtime.block_on(async {
            link.client
                .send(Message::Request(action))
                .await
                .map_err(|_| BackendError::Disconnected)?;
            let deadline = Instant::now() + timeout;
            let mut probe_at = Some(Instant::now() + STALL_AFTER);
            loop {
                let wake = probe_at.map_or(deadline, |at| at.min(deadline));
                match tokio::time::timeout_at(wake, link.replies.recv()).await {
                    // A busy engine answers the probe only after this request, so its echo
                    // comes first; an idle one answers at once.
                    Err(_) if probe_at.take().is_some() && Instant::now() < deadline => {
                        link.client
                            .send(Message::Request(Action::RequestTransportState))
                            .await
                            .map_err(|_| BackendError::Disconnected)?;
                    }
                    Err(_) => return Err(BackendError::Timeout(what)),
                    Ok(None) => return Err(BackendError::Disconnected),
                    Ok(Some(Message::Response(Ok(echo)))) if is_echo(&echo) => return Ok(echo),
                    Ok(Some(Message::Response(other))) if seen.is_some() => {
                        if let Some(seen) = seen.as_deref_mut() {
                            seen.push(other);
                        }
                    }
                    Ok(Some(Message::Response(Err(why)))) => {
                        return Err(BackendError::Rejected(why));
                    }
                    Ok(Some(Message::QueryReply(QueryReply::TransportState {
                        sample, ..
                    }))) if probe_at.is_none() => {
                        tracing::warn!(
                            what,
                            sample,
                            "held behind an audio cycle that does not end"
                        );
                        return Err(BackendError::Stalled {
                            sample: sample as u64,
                        });
                    }
                    Ok(Some(_)) => {}
                }
            }
        })
    }

    /// Plug-in loads and state restores are refused while the track is inside a process
    /// cycle ("currently processing audio"), which Maolan also reports between cycles of a
    /// running device. Retry those for a few periods; any other answer is final.
    fn request_between_cycles(
        &mut self,
        action: Action,
        what: &'static str,
        is_echo: impl Fn(&Action) -> bool,
    ) -> BackendResult<Action> {
        const ATTEMPTS: usize = 20;
        for _ in 1..ATTEMPTS {
            match self.request(action.clone(), what, &is_echo) {
                Err(BackendError::Rejected(why)) if why.contains("currently processing audio") => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                other => return other,
            }
        }
        self.request(action, what, is_echo)
    }

    fn query<T>(
        &mut self,
        action: Action,
        what: &'static str,
        pick: impl Fn(QueryReply) -> Option<T>,
    ) -> BackendResult<T> {
        self.drain();
        let Self { runtime, link, .. } = self;
        runtime.block_on(async {
            link.client
                .send(Message::Request(action))
                .await
                .map_err(|_| BackendError::Disconnected)?;
            let deadline = Instant::now() + REPLY_TIMEOUT;
            loop {
                match tokio::time::timeout_at(deadline, link.replies.recv()).await {
                    Err(_) => return Err(BackendError::Timeout(what)),
                    Ok(None) => return Err(BackendError::Disconnected),
                    Ok(Some(Message::QueryReply(reply))) => {
                        if let Some(value) = pick(reply) {
                            return Ok(value);
                        }
                    }
                    Ok(Some(_)) => {}
                }
            }
        })
    }

    fn connect(
        &mut self,
        from: &str,
        from_port: usize,
        to: &str,
        to_port: usize,
    ) -> BackendResult<()> {
        let action = Action::Connect {
            from_track: from.to_owned(),
            from_port,
            to_track: to.to_owned(),
            to_port,
            kind: Kind::Audio,
        };
        self.request(action, "connect", |a| matches!(a, Action::Connect { .. }))
            .map(drop)
    }

    /// The transport position in samples.
    fn transport_sample(&mut self) -> BackendResult<u64> {
        let sample = self.query(
            Action::RequestTransportState,
            "transport state",
            |r| match r {
                QueryReply::TransportState { sample, .. } => Some(sample),
                _ => None,
            },
        )?;
        Ok(sample as u64)
    }

    /// Replace the engine task with a fresh one. Quit reaches an engine whose audio cycle is
    /// stuck: Maolan handles it at once and raises the cycle's stop flag.
    fn reconnect(&mut self) {
        self.quit();
        self.link = self.runtime.block_on(connect(Arc::clone(&self.counters)));
        self.counters.xruns.store(0, Ordering::Relaxed);
    }

    /// Ask the engine task to quit and give it a moment to release the device.
    fn quit(&mut self) {
        let Self { runtime, link, .. } = self;
        runtime.block_on(async {
            let _ =
                tokio::time::timeout(QUIT_GRACE, link.client.send(Message::Request(Action::Quit)))
                    .await;
            tokio::time::sleep(QUIT_GRACE).await;
        });
        self.link.pump.abort();
    }
}

async fn connect(counters: Arc<Counters>) -> Link {
    // `Client::default` spawns the engine task on the current runtime.
    let client = Client::default();
    let rx = client.subscribe().await;
    let (tx, replies) = mpsc::channel(REPLY_CAPACITY);
    let pump = tokio::spawn(pump(rx, tx, counters));
    Link {
        client,
        replies,
        pump,
    }
}

impl Drop for MaolanBackend {
    fn drop(&mut self) {
        self.quit();
    }
}

fn usize_of(value: u64, what: &str) -> BackendResult<usize> {
    usize::try_from(value).map_err(|_| BackendError::Rejected(format!("{what} out of range")))
}

impl Backend for MaolanBackend {
    fn identity(&self) -> String {
        MAOLAN_VERSION.to_owned()
    }

    fn device(&self) -> DeviceInfo {
        self.device
    }

    fn add_track(&mut self, name: &str) -> BackendResult<()> {
        let action = Action::AddTrack {
            name: name.to_owned(),
            audio_ins: 2,
            midi_ins: 0,
            audio_outs: 2,
            midi_outs: 0,
            folder: false,
            mixosc_addr: None,
        };
        self.request(action, "add track", |a| {
            matches!(a, Action::AddTrack { .. })
        })?;
        // The echo alone is not proof (F3): confirm the engine lists the track.
        if self.track_names()?.iter().any(|listed| listed == name) {
            Ok(())
        } else {
            Err(BackendError::Rejected(format!(
                "engine echoed AddTrack but does not list {name}"
            )))
        }
    }

    fn remove_track(&mut self, name: &str) -> BackendResult<()> {
        self.request(Action::RemoveTrack(name.to_owned()), "remove track", |a| {
            matches!(a, Action::RemoveTrack(_))
        })?;
        if self.track_names()?.iter().any(|listed| listed == name) {
            Err(BackendError::Rejected(format!(
                "engine echoed RemoveTrack but still lists {name}"
            )))
        } else {
            Ok(())
        }
    }

    fn route_to_output(&mut self, name: &str) -> BackendResult<()> {
        for port in 0..self.device.output_channels.min(2) {
            self.connect(name, port, MASTER_OUTPUT, port)?;
        }
        if self.device.capture {
            // A mono interface feeds both lanes, so a take is always the track's two channels.
            let last = self.device.input_channels - 1;
            for port in 0..2 {
                self.connect(HARDWARE_INPUT, port.min(last), name, port)?;
            }
        }
        Ok(())
    }

    fn set_level(&mut self, name: &str, db: f32) -> BackendResult<()> {
        self.request(Action::TrackLevel(name.to_owned(), db), "level", |a| {
            matches!(a, Action::TrackLevel(..))
        })
        .map(drop)
    }

    fn set_balance(&mut self, name: &str, balance: f32) -> BackendResult<()> {
        self.request(
            Action::TrackBalance(name.to_owned(), balance),
            "balance",
            |a| matches!(a, Action::TrackBalance(..)),
        )
        .map(drop)
    }

    fn toggle_phase(&mut self, name: &str) -> BackendResult<()> {
        self.request(Action::TrackTogglePhase(name.to_owned()), "phase", |a| {
            matches!(a, Action::TrackTogglePhase(..))
        })
        .map(drop)
    }

    fn set_swap(&mut self, name: &str, swap: bool) -> BackendResult<()> {
        self.request(
            Action::TrackSwapChannels(name.to_owned(), swap),
            "swap",
            |a| matches!(a, Action::TrackSwapChannels(..)),
        )
        .map(drop)
    }

    fn set_stereo_width(&mut self, name: &str, width: f32) -> BackendResult<()> {
        self.request(
            Action::TrackStereoWidth(name.to_owned(), width),
            "stereo width",
            |a| matches!(a, Action::TrackStereoWidth(..)),
        )
        .map(drop)
    }

    fn toggle_mute(&mut self, name: &str) -> BackendResult<()> {
        self.request(Action::TrackToggleMute(name.to_owned()), "mute", |a| {
            matches!(a, Action::TrackToggleMute(_))
        })
        .map(drop)
    }

    fn toggle_arm(&mut self, name: &str) -> BackendResult<()> {
        self.request(Action::TrackToggleArm(name.to_owned()), "arm", |a| {
            matches!(a, Action::TrackToggleArm(_))
        })
        .map(drop)
    }

    fn toggle_input_monitor(&mut self, name: &str) -> BackendResult<()> {
        for lane in 0..2 {
            let action = Action::TrackToggleInputMonitor {
                track_name: name.to_owned(),
                lane,
            };
            self.request(action, "input monitor", |a| {
                matches!(a, Action::TrackToggleInputMonitor { lane: echoed, .. } if *echoed == lane)
            })?;
        }
        Ok(())
    }

    fn set_record_enabled(&mut self, on: bool) -> BackendResult<()> {
        self.request(Action::SetRecordEnabled(on), "record enable", |a| {
            matches!(a, Action::SetRecordEnabled(_))
        })
        .map(drop)
    }

    fn add_clip(&mut self, track: &str, clip: &ClipLoad) -> BackendResult<()> {
        let action = Action::AddClip {
            clip_id: clip.clip_id.clone(),
            name: clip.path.to_string_lossy().into_owned(),
            track_name: track.to_owned(),
            start: usize_of(clip.start, "clip start")?,
            length: usize_of(clip.length, "clip length")?,
            offset: usize_of(clip.offset, "clip offset")?,
            input_channel: 0,
            muted: false,
            reversed: false,
            gain_db: 0.0,
            peaks_file: None,
            kind: kind_of(clip.kind),
            fade_enabled: false,
            fade_in_samples: 0,
            fade_out_samples: 0,
            source_name: None,
            source_offset: None,
            source_length: None,
            preview_name: None,
            pitch_correction_points: vec![],
            pitch_correction_frame_likeness: None,
            pitch_correction_inertia_ms: None,
            pitch_correction_formant_compensation: None,
            pitch_correction_detector: Default::default(),
            pitch_correction_mode: Default::default(),
            plugin_graph_json: None,
        };
        self.request(action, "add clip", |a| matches!(a, Action::AddClip { .. }))
            .map(drop)
    }

    fn add_instrument_track(&mut self, name: &str) -> BackendResult<()> {
        let action = Action::AddTrack {
            name: name.to_owned(),
            audio_ins: 0,
            midi_ins: 1,
            audio_outs: 2,
            midi_outs: 0,
            folder: false,
            mixosc_addr: None,
        };
        self.request(action, "add instrument track", |a| {
            matches!(a, Action::AddTrack { .. })
        })?;
        if self.track_names()?.iter().any(|listed| listed == name) {
            Ok(())
        } else {
            Err(BackendError::Rejected(format!(
                "engine echoed AddTrack but does not list {name}"
            )))
        }
    }

    fn load_instrument(&mut self, track: &str, state: &[u8]) -> BackendResult<()> {
        let load = Action::TrackLoadClapPlugin {
            track_name: track.to_owned(),
            plugin_id: sampler_spec(),
            instance_id: Some(INSTRUMENT),
        };
        self.request_between_cycles(load, "load instrument", |a| {
            matches!(a, Action::TrackLoadClapPlugin { .. })
        })?;
        let sampler = PluginGraphNode::ClapPluginInstance(INSTRUMENT);
        let mut wire = || -> BackendResult<()> {
            self.request(
                Action::TrackConnectPluginMidi {
                    track_name: track.to_owned(),
                    from_node: PluginGraphNode::TrackInput,
                    from_port: 0,
                    to_node: sampler.clone(),
                    to_port: 0,
                },
                "wire instrument MIDI",
                |a| matches!(a, Action::TrackConnectPluginMidi { .. }),
            )?;
            for port in 0..2 {
                self.request(
                    Action::TrackConnectPluginAudio {
                        track_name: track.to_owned(),
                        from_node: sampler.clone(),
                        from_port: port,
                        to_node: PluginGraphNode::TrackOutput,
                        to_port: port,
                    },
                    "wire instrument audio",
                    |a| matches!(a, Action::TrackConnectPluginAudio { .. }),
                )?;
            }
            self.request_between_cycles(
                Action::TrackClapRestoreState {
                    track_name: track.to_owned(),
                    instance_id: INSTRUMENT,
                    state: ClapPluginState {
                        bytes: state.to_vec(),
                    },
                },
                "instrument state",
                |a| matches!(a, Action::TrackClapRestoreState { .. }),
            )
            .map(drop)
        };
        match wire() {
            Ok(()) => Ok(()),
            Err(err) if err.leaves_state_unknown() => Err(err),
            Err(err) => {
                // Leave no half-wired instrument behind.
                self.unload_instrument(track)?;
                Err(err)
            }
        }
    }

    fn unload_instrument(&mut self, track: &str) -> BackendResult<()> {
        let action = Action::TrackUnloadClapPluginInstance {
            track_name: track.to_owned(),
            instance_id: INSTRUMENT,
        };
        self.request(action, "unload instrument", |a| {
            matches!(a, Action::TrackUnloadClapPluginInstance { .. })
        })
        .map(drop)
    }

    fn set_loop(&mut self, range: Option<(u64, u64)>) -> BackendResult<()> {
        let range = range
            .map(|(start, end)| Ok((usize_of(start, "loop start")?, usize_of(end, "loop end")?)))
            .transpose()?;
        self.request(Action::SetLoopRange(range), "loop", |a| {
            matches!(a, Action::SetLoopRange(_))
        })
        .map(drop)
    }

    fn remove_clip(&mut self, track: &str, kind: ClipKind, index: usize) -> BackendResult<()> {
        let action = Action::RemoveClip {
            track_name: track.to_owned(),
            kind: kind_of(kind),
            clip_indices: vec![index],
        };
        self.request(action, "remove clip", |a| {
            matches!(a, Action::RemoveClip { .. })
        })
        .map(drop)
    }

    fn play(&mut self) -> BackendResult<()> {
        self.request(Action::Play, "play", |a| matches!(a, Action::Play))
            .map(drop)
    }

    fn stop(&mut self) -> BackendResult<u64> {
        self.request(Action::Stop, "stop", |a| matches!(a, Action::Stop))?;
        self.transport_sample()
    }

    fn stop_recording(&mut self) -> BackendResult<RecordingStop> {
        // Maolan writes every take before it answers the stop, so a long take holds the answer
        // for as long as the disk needs (a minute of stereo is 23 MB).
        let mut seen = Vec::new();
        self.exchange(
            Action::Stop,
            "stop",
            |a| matches!(a, Action::Stop),
            RECORDING_STOP_TIMEOUT,
            Some(&mut seen),
        )?;
        let sample = self.transport_sample()?;
        self.set_record_enabled(false)?;
        let mut stop = RecordingStop {
            sample,
            ..RecordingStop::default()
        };
        for reply in seen {
            match reply {
                Ok(Action::AddClip {
                    name,
                    track_name,
                    start,
                    kind: Kind::MIDI,
                    ..
                }) => stop.midi_takes.push(RecordedMidi {
                    track: track_name,
                    path: self.session_dir.join(name),
                    start: start as u64,
                }),
                Ok(Action::AddClip {
                    name,
                    track_name,
                    start,
                    length,
                    kind: Kind::Audio,
                    ..
                }) => stop.takes.push(RecordedTake {
                    track: track_name,
                    path: self.session_dir.join(name),
                    start: start as u64,
                    frames: length as u64,
                    // Tracks are created with two outputs, and the record tap has one channel
                    // per output.
                    channels: 2,
                }),
                Ok(_) => {}
                Err(why) => stop.failures.push(why),
            }
        }
        Ok(stop)
    }

    fn seek(&mut self, sample: u64) -> BackendResult<()> {
        let sample = usize_of(sample, "seek position")?;
        self.request(Action::TransportPosition(sample), "seek", |a| {
            matches!(a, Action::TransportPosition(_))
        })
        .map(drop)
    }

    fn set_tempo(&mut self, bpm: f64) -> BackendResult<()> {
        self.request(Action::SetTempo(bpm), "tempo", |a| {
            matches!(a, Action::SetTempo(_))
        })
        .map(drop)
    }

    fn track_names(&mut self) -> BackendResult<Vec<String>> {
        self.query(Action::RequestTrackList, "track list", |r| match r {
            QueryReply::TrackList(names) => Some(names),
            _ => None,
        })
    }

    fn midi_input_devices(&self) -> Vec<String> {
        self.midi_inputs
            .iter()
            .filter(|input| input.refused.is_none())
            .map(|input| input.device.clone())
            .collect()
    }

    fn route_midi_input(&mut self, device: &str, track: &str, on: bool) -> BackendResult<()> {
        let (from_track, to_track) = (format!("midi:hw:in:{device}"), track.to_owned());
        let (from_port, to_port, kind) = (0, 0, Kind::MIDI);
        if on {
            let action = Action::Connect {
                from_track,
                from_port,
                to_track,
                to_port,
                kind,
            };
            self.request(action, "route MIDI input", |a| {
                matches!(a, Action::Connect { .. })
            })
        } else {
            let action = Action::Disconnect {
                from_track,
                from_port,
                to_track,
                to_port,
                kind,
            };
            self.request(action, "unroute MIDI input", |a| {
                matches!(a, Action::Disconnect { .. })
            })
        }
        .map(drop)
    }

    fn toggle_midi_monitor(&mut self, track: &str) -> BackendResult<()> {
        let action = Action::TrackToggleMidiInputMonitor {
            track_name: track.to_owned(),
            lane: 0,
        };
        self.request(action, "MIDI input monitor", |a| {
            matches!(a, Action::TrackToggleMidiInputMonitor { .. })
        })
        .map(drop)
    }

    fn wants_input(&self) -> bool {
        self.config.input_device.is_some() || self.input_wanted
    }

    fn want_input(&mut self, on: bool) -> bool {
        if self.config.input_device.is_some() || self.input_wanted == on {
            return false;
        }
        self.input_wanted = on;
        true
    }

    fn restart(&mut self) -> BackendResult<()> {
        self.reconnect();
        self.prepare_patiently()
    }
}

/// The rate the playback PCM `device` would run at when asked for `wanted`, negotiated as
/// Maolan's ALSA driver does. The probe closes the device before Maolan opens it.
fn playback_rate(device: &str, wanted: u32) -> BackendResult<u32> {
    use alsa::{
        Direction, ValueOr,
        pcm::{HwParams, PCM},
    };
    let refused = |err: alsa::Error| {
        BackendError::Rejected(format!("cannot open the output device {device}: {err}"))
    };
    let pcm = PCM::new(device, Direction::Playback, false).map_err(refused)?;
    let params = HwParams::any(&pcm).map_err(refused)?;
    params
        .set_rate_near(wanted, ValueOr::Nearest)
        .map_err(refused)
}
