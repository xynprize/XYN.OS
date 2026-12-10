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
    client::Client,
    kind::Kind,
    message::{Action, Event, Message, QueryReply},
};
use tokio::{
    runtime::Runtime,
    sync::mpsc::{self, Receiver},
    task::JoinHandle,
    time::Instant,
};

use crate::backend::{
    Backend, BackendError, BackendResult, ClipLoad, DeviceConfig, DeviceInfo, MASTER_OUTPUT,
};

/// Pinned engine version (ADR 004), reported by [`Backend::identity`].
pub const MAOLAN_VERSION: &str = "maolan-engine 0.4.29";

/// Replies waiting for the control thread. Requests are sent one at a time and stale replies
/// are drained before each, so this only fills if the engine floods unsolicited responses.
const REPLY_CAPACITY: usize = 1024;
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
const QUIT_GRACE: Duration = Duration::from_millis(300);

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
    counters: Arc<Counters>,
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
            },
            counters,
        };
        backend.prepare()?;
        Ok(backend)
    }

    pub fn counters(&self) -> &Counters {
        &self.counters
    }

    /// Session path, device, clip playback on. Shared by start and restart.
    fn prepare(&mut self) -> BackendResult<()> {
        let path = self.session_dir.to_string_lossy().into_owned();
        self.request(Action::SetSessionPath(path), "session path", |a| {
            matches!(a, Action::SetSessionPath(_))
        })?;
        self.device = self.open_device()?;
        self.request(Action::SetClipPlaybackEnabled(true), "clip playback", |a| {
            matches!(a, Action::SetClipPlaybackEnabled(_))
        })?;
        tracing::info!(device = %self.config.device, info = ?self.device, "{MAOLAN_VERSION} ready");
        Ok(())
    }

    fn open_device(&mut self) -> BackendResult<DeviceInfo> {
        let config = &self.config;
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
            input_device: config.input_device.clone(),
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
        })
    }

    /// Drop replies that arrived since the last request, so a stale error is never blamed on
    /// the next one.
    fn drain(&mut self) {
        while self.link.replies.try_recv().is_ok() {}
    }

    /// Send one request and wait for its echo. An error seen first is this request's failure.
    fn request(
        &mut self,
        action: Action,
        what: &'static str,
        is_echo: impl Fn(&Action) -> bool,
    ) -> BackendResult<Action> {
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
                    Ok(Some(Message::Response(Err(why)))) => {
                        return Err(BackendError::Rejected(why));
                    }
                    Ok(Some(Message::Response(Ok(echo)))) if is_echo(&echo) => return Ok(echo),
                    Ok(Some(_)) => {}
                }
            }
        })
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
        Ok(())
    }

    fn set_level(&mut self, name: &str, db: f32) -> BackendResult<()> {
        self.request(Action::TrackLevel(name.to_owned(), db), "level", |a| {
            matches!(a, Action::TrackLevel(..))
        })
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
            kind: Kind::Audio,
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

    fn remove_clip(&mut self, track: &str, index: usize) -> BackendResult<()> {
        let action = Action::RemoveClip {
            track_name: track.to_owned(),
            kind: Kind::Audio,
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

    fn restart(&mut self) -> BackendResult<()> {
        self.quit();
        self.link = self.runtime.block_on(connect(Arc::clone(&self.counters)));
        self.counters.xruns.store(0, Ordering::Relaxed);
        self.prepare()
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
