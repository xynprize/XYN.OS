//! Maolan adapter: the only module that names `maolan_engine` types.
//!
//! Maolan's client API is an async message bus. Requests are echoed back as
//! `Response(Ok(action))` and failures as `Response(Err(text))`, with no request ID. The adapter
//! therefore serialises requests (one in flight), treats any error seen before the matching echo
//! as that request's failure, and confirms structural changes with a query, because the spike
//! found echoes that report success for requests the engine refused (see SPIKE.md, finding F3).

use crate::{
    ids::IdMap,
    port::{
        BackendError, BackendResult, ClipSpec, DeviceInfo, DeviceSpec, EngineBackend, RecordedTake,
        TrackSpec, Transport,
    },
};
use maolan_engine::{
    client::Client,
    kind::Kind,
    message::{Action, Event, Message, QueryReply},
    mtdm::IoDelayStatus,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::mpsc::Receiver, time::Instant};
use uuid::Uuid;
use xyn_model::GainDb;

/// Pinned engine version, recorded in every evidence file.
pub const MAOLAN_VERSION: &str = "maolan-engine 0.4.29";

const HW_IN: &str = "hw:in";
const HW_OUT: &str = "hw:out";
const IODELAY: &str = "iodelay";

/// Drives one in-process Maolan engine.
#[derive(Debug)]
pub struct MaolanBackend {
    client: Client,
    rx: Receiver<Message>,
    ids: IdMap,
    session_dir: PathBuf,
    own_clips: HashSet<String>,
    takes: Vec<RecordedTake>,
    /// MIDI takes by engine track name; MIDI tracks are engine-direct in the spike.
    midi_takes: Vec<(String, PathBuf)>,
    input_port: usize,
    device: Option<DeviceInfo>,
    xruns: u64,
    reply_timeout: Duration,
    /// Diagnostic summary of the last round-trip measurement.
    pub last_iodelay: String,
}

impl MaolanBackend {
    /// Starts an engine whose recordings and peaks live under `session_dir`.
    /// Must be called inside a Tokio runtime (Maolan spawns its engine task on it).
    pub async fn start(session_dir: &Path) -> BackendResult<Self> {
        std::fs::create_dir_all(session_dir)
            .map_err(|e| BackendError::Rejected(format!("session dir: {e}")))?;
        let client = Client::default();
        let rx = client.subscribe().await;
        let mut backend = Self {
            client,
            rx,
            ids: IdMap::default(),
            session_dir: session_dir.to_path_buf(),
            own_clips: HashSet::new(),
            takes: Vec::new(),
            midi_takes: Vec::new(),
            input_port: 0,
            device: None,
            xruns: 0,
            reply_timeout: Duration::from_secs(10),
            last_iodelay: String::new(),
        };
        let path = session_dir.to_string_lossy().into_owned();
        backend
            .request(Action::SetSessionPath(path), "session path", |a| {
                matches!(a, Action::SetSessionPath(_))
            })
            .await?;
        Ok(backend)
    }

    fn engine_name(&self, id: Uuid) -> BackendResult<String> {
        self.ids
            .engine(id)
            .map(str::to_owned)
            .ok_or_else(|| BackendError::NotFound(format!("track {id}")))
    }

    /// Records side effects carried by any message: xrun counts and recorded takes.
    fn observe(&mut self, message: &Message) {
        match message {
            Message::Event(Event::AudioXruns { count }) => self.xruns = *count,
            Message::Response(Ok(Action::AddClip {
                clip_id,
                name,
                track_name,
                start,
                length,
                kind: Kind::Audio,
                ..
            })) if !self.own_clips.contains(clip_id) => {
                if let Some(track) = self.ids.xyn(track_name) {
                    let path = Path::new(name);
                    let path = if path.is_absolute() {
                        path.to_path_buf()
                    } else {
                        self.session_dir.join(path)
                    };
                    self.takes.push(RecordedTake {
                        track,
                        path,
                        start: *start,
                        length: *length,
                    });
                }
            }
            Message::Response(Ok(Action::AddClip {
                clip_id,
                name,
                track_name,
                kind: Kind::MIDI,
                ..
            })) if !self.own_clips.contains(clip_id) => {
                let path = Path::new(name);
                let path = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    self.session_dir.join(path)
                };
                self.midi_takes.push((track_name.clone(), path));
            }
            _ => {}
        }
    }

    async fn recv_until(&mut self, deadline: Instant) -> Option<Message> {
        match tokio::time::timeout_at(deadline, self.rx.recv()).await {
            Ok(Some(message)) => {
                self.observe(&message);
                Some(message)
            }
            _ => None,
        }
    }

    /// Drains whatever already arrived so stale errors are not blamed on the next request.
    fn drain(&mut self) {
        while let Ok(message) = self.rx.try_recv() {
            self.observe(&message);
        }
    }

    /// Sends one request and waits for its echo. An error seen first is this request's failure.
    async fn request(
        &mut self,
        action: Action,
        what: &'static str,
        is_echo: impl Fn(&Action) -> bool,
    ) -> BackendResult<Action> {
        self.drain();
        self.client
            .send(Message::Request(action))
            .await
            .map_err(|_| BackendError::Disconnected)?;
        let deadline = Instant::now() + self.reply_timeout;
        while let Some(message) = self.recv_until(deadline).await {
            match message {
                Message::Response(Err(e)) => return Err(BackendError::Rejected(e)),
                Message::Response(Ok(a)) if is_echo(&a) => return Ok(a),
                _ => {}
            }
        }
        Err(BackendError::Timeout(what))
    }

    async fn query<T>(
        &mut self,
        action: Action,
        what: &'static str,
        pick: impl Fn(QueryReply) -> Option<T>,
    ) -> BackendResult<T> {
        self.drain();
        self.client
            .send(Message::Request(action))
            .await
            .map_err(|_| BackendError::Disconnected)?;
        let deadline = Instant::now() + self.reply_timeout;
        while let Some(message) = self.recv_until(deadline).await {
            if let Message::QueryReply(reply) = message
                && let Some(value) = pick(reply)
            {
                return Ok(value);
            }
        }
        Err(BackendError::Timeout(what))
    }

    async fn connect(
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
            .await
            .map(drop)
    }

    async fn disconnect(
        &mut self,
        from: &str,
        from_port: usize,
        to: &str,
        to_port: usize,
    ) -> BackendResult<()> {
        let action = Action::Disconnect {
            from_track: from.to_owned(),
            from_port,
            to_track: to.to_owned(),
            to_port,
            kind: Kind::Audio,
        };
        self.request(action, "disconnect", |a| {
            matches!(a, Action::Disconnect { .. })
        })
        .await
        .map(drop)
    }

    /// Engine track name for a Xyn track (spike-only plugin experiments).
    pub fn engine_track(&self, id: Uuid) -> BackendResult<String> {
        self.engine_name(id)
    }

    /// Engine-direct request for spike experiments outside the [`EngineBackend`] port
    /// (plugin hosting is not mapped to the Control API in this spike).
    pub async fn engine_request(
        &mut self,
        action: Action,
        what: &'static str,
        is_echo: impl Fn(&Action) -> bool,
    ) -> BackendResult<Action> {
        self.request(action, what, is_echo).await
    }

    /// Engine-direct query for spike experiments.
    pub async fn engine_query<T>(
        &mut self,
        action: Action,
        what: &'static str,
        pick: impl Fn(QueryReply) -> Option<T>,
    ) -> BackendResult<T> {
        self.query(action, what, pick).await
    }

    /// Waits up to `within` for the engine to announce MIDI takes, then returns them all.
    pub async fn wait_midi_takes(&mut self, within: Duration) -> Vec<(String, PathBuf)> {
        let deadline = Instant::now() + within;
        self.drain();
        while self.midi_takes.is_empty() && self.recv_until(deadline).await.is_some() {}
        std::mem::take(&mut self.midi_takes)
    }

    fn device(&self) -> BackendResult<DeviceInfo> {
        self.device
            .ok_or(BackendError::Rejected("no audio device open".into()))
    }
}

impl EngineBackend for MaolanBackend {
    fn identity(&self) -> String {
        MAOLAN_VERSION.to_owned()
    }

    async fn open_device(&mut self, spec: &DeviceSpec) -> BackendResult<DeviceInfo> {
        let action = Action::OpenAudioDevice {
            device: spec.device.clone(),
            input_device: spec.input_device.clone(),
            sample_rate_hz: spec.sample_rate_hz as i32,
            bits: 32,
            exclusive: false,
            period_frames: spec.period_frames,
            nperiods: spec.nperiods,
            sync_mode: true,
            io_latency_calibration: None,
            actual_period_frames: 0,
            input_channels: 0,
            output_channels: 0,
            bytes_per_frame: 0,
            ring_buffer_multiplier: 0,
            auto_open_midi_devices: false,
        };
        let echo = self
            .request(action, "audio device", |a| {
                matches!(a, Action::OpenAudioDevice { .. })
            })
            .await?;
        let Action::OpenAudioDevice {
            sample_rate_hz,
            actual_period_frames,
            input_channels,
            output_channels,
            ..
        } = echo
        else {
            unreachable!("echo matcher only accepts OpenAudioDevice");
        };
        if spec.input_port >= input_channels.max(1) {
            return Err(BackendError::Rejected(format!(
                "input port {} but the device has {input_channels} capture channels",
                spec.input_port
            )));
        }
        self.input_port = spec.input_port;
        let info = DeviceInfo {
            sample_rate_hz: sample_rate_hz as u32,
            period_frames: actual_period_frames,
            input_channels,
            output_channels,
        };
        self.device = Some(info);
        Ok(info)
    }

    async fn create_track(&mut self, spec: &TrackSpec) -> BackendResult<()> {
        let name = self.ids.bind(spec.id).to_owned();
        let action = Action::AddTrack {
            name: name.clone(),
            audio_ins: spec.inputs,
            midi_ins: 0,
            audio_outs: spec.outputs,
            midi_outs: 0,
            folder: false,
            mixosc_addr: None,
        };
        let result = self
            .request(action, "track", |a| matches!(a, Action::AddTrack { .. }))
            .await;
        // The echo alone is not proof (F3): confirm the engine actually holds the track.
        let confirmed = match result {
            Ok(_) => self
                .query(Action::RequestTrackList, "track list", |r| match r {
                    QueryReply::TrackList(names) => Some(names),
                    _ => None,
                })
                .await?
                .contains(&name),
            Err(e) => {
                self.ids.unbind(spec.id);
                return Err(e);
            }
        };
        if confirmed {
            Ok(())
        } else {
            self.ids.unbind(spec.id);
            Err(BackendError::Rejected(format!(
                "engine echoed AddTrack but does not list {name}"
            )))
        }
    }

    async fn remove_track(&mut self, id: Uuid) -> BackendResult<()> {
        let name = self.engine_name(id)?;
        self.request(Action::RemoveTrack(name), "remove track", |a| {
            matches!(a, Action::RemoveTrack(_))
        })
        .await?;
        self.ids.unbind(id);
        Ok(())
    }

    async fn place_clip(&mut self, track: Uuid, clip: &ClipSpec) -> BackendResult<()> {
        let track_name = self.engine_name(track)?;
        let clip_id = clip.id.to_string();
        self.own_clips.insert(clip_id.clone());
        let action = Action::AddClip {
            clip_id,
            name: clip.source.to_string_lossy().into_owned(),
            track_name,
            start: clip.start,
            length: clip.length,
            offset: 0,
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
        self.request(action, "clip", |a| matches!(a, Action::AddClip { .. }))
            .await
            .map(drop)
    }

    async fn set_gain(&mut self, track: Uuid, gain: GainDb) -> BackendResult<()> {
        let name = self.engine_name(track)?;
        self.request(Action::TrackLevel(name, gain.db()), "level", |a| {
            matches!(a, Action::TrackLevel(..))
        })
        .await
        .map(drop)
    }

    async fn route_to_device(&mut self, track: Uuid) -> BackendResult<()> {
        let name = self.engine_name(track)?;
        let outs = self.device()?.output_channels;
        for port in 0..outs.min(2) {
            self.connect(&name, port, HW_OUT, port).await?;
        }
        Ok(())
    }

    async fn route_from_device(&mut self, track: Uuid) -> BackendResult<()> {
        let name = self.engine_name(track)?;
        self.device()?;
        self.connect(HW_IN, self.input_port, &name, 0).await
    }

    async fn set_armed(&mut self, track: Uuid, armed: bool) -> BackendResult<()> {
        // Maolan only has a toggle, so the adapter must track arm state to stay idempotent.
        // The spike arms once per track; a real adapter keeps this in its per-track state.
        let _ = armed;
        let name = self.engine_name(track)?;
        self.request(Action::TrackToggleArm(name), "arm", |a| {
            matches!(a, Action::TrackToggleArm(_))
        })
        .await
        .map(drop)
    }

    async fn seek(&mut self, sample: usize) -> BackendResult<()> {
        self.request(Action::TransportPosition(sample), "seek", |a| {
            matches!(a, Action::TransportPosition(_))
        })
        .await
        .map(drop)
    }

    async fn transport(&mut self, command: Transport) -> BackendResult<()> {
        match command {
            Transport::Play => {
                self.request(Action::SetClipPlaybackEnabled(true), "clip playback", |a| {
                    matches!(a, Action::SetClipPlaybackEnabled(_))
                })
                .await?;
                self.request(Action::Play, "play", |a| matches!(a, Action::Play))
                    .await?;
            }
            Transport::Record => {
                self.request(Action::SetRecordEnabled(true), "record enable", |a| {
                    matches!(a, Action::SetRecordEnabled(_))
                })
                .await?;
                self.request(Action::Play, "play", |a| matches!(a, Action::Play))
                    .await?;
            }
            Transport::Stop => {
                self.request(Action::Stop, "stop", |a| matches!(a, Action::Stop))
                    .await?;
                self.request(Action::SetRecordEnabled(false), "record disable", |a| {
                    matches!(a, Action::SetRecordEnabled(_))
                })
                .await?;
            }
        }
        Ok(())
    }

    fn drain_takes(&mut self) -> Vec<RecordedTake> {
        self.drain();
        std::mem::take(&mut self.takes)
    }

    async fn engine_tracks(&mut self) -> BackendResult<Vec<Uuid>> {
        let names = self
            .query(Action::RequestTrackList, "track list", |r| match r {
                QueryReply::TrackList(names) => Some(names),
                _ => None,
            })
            .await?;
        Ok(names.iter().filter_map(|n| self.ids.xyn(n)).collect())
    }

    async fn render(
        &mut self,
        track: Uuid,
        out: &Path,
        start: usize,
        length: usize,
    ) -> BackendResult<PathBuf> {
        let track_name = self.engine_name(track)?;
        let output_path = out.to_string_lossy().into_owned();
        self.drain();
        self.client
            .send(Message::Request(Action::TrackOfflineBounce {
                track_name: track_name.clone(),
                output_path: output_path.clone(),
                start_sample: start,
                length_samples: length,
                automation_lanes: vec![],
                apply_fader: true,
            }))
            .await
            .map_err(|_| BackendError::Disconnected)?;
        // Completion is the bounce echo after progress reports; allow 10 s per rendered minute.
        let rate = self.device()?.sample_rate_hz.max(1) as u64;
        let budget = Duration::from_secs(30 + 10 * (length as u64 / rate / 60 + 1));
        let deadline = Instant::now() + budget;
        while let Some(message) = self.recv_until(deadline).await {
            match message {
                Message::Response(Err(e)) => return Err(BackendError::Rejected(e)),
                Message::Response(Ok(Action::TrackOfflineBounce { track_name: t, .. }))
                    if t == track_name =>
                {
                    return Ok(out.to_path_buf());
                }
                _ => {}
            }
        }
        Err(BackendError::Timeout("offline bounce"))
    }

    async fn measure_round_trip(&mut self, within: Duration) -> BackendResult<f64> {
        self.device()?;
        self.request(
            Action::IoDelayConfigure {
                enabled: true,
                gain: 0.5,
            },
            "iodelay on",
            |a| matches!(a, Action::IoDelayConfigure { .. }),
        )
        .await?;
        self.connect(IODELAY, 0, HW_OUT, 0).await?;
        self.connect(HW_IN, self.input_port, IODELAY, 0).await?;
        let deadline = Instant::now() + within;
        let mut last = None;
        let (mut reports, mut last_status) = (0usize, String::from("no report"));
        while let Some(message) = self.recv_until(deadline).await {
            if let Message::Event(Event::IoDelayReport { report, .. }) = message {
                tracing::info!(?report, "iodelay report");
                reports += 1;
                last_status = format!("{report:?}");
                if report.status == IoDelayStatus::Resolved {
                    last = Some(report.delay_frames);
                    break;
                }
            }
        }
        self.last_iodelay = format!("{reports} reports; last: {last_status}");
        // Best-effort teardown; the measurement result stands either way.
        let _ = self.disconnect(HW_IN, self.input_port, IODELAY, 0).await;
        let _ = self.disconnect(IODELAY, 0, HW_OUT, 0).await;
        let _ = self
            .request(
                Action::IoDelayConfigure {
                    enabled: false,
                    gain: 0.5,
                },
                "iodelay off",
                |a| matches!(a, Action::IoDelayConfigure { .. }),
            )
            .await;
        last.ok_or(BackendError::Timeout("resolved round-trip measurement"))
    }

    async fn xruns(&mut self) -> u64 {
        self.drain();
        self.xruns
    }

    async fn shutdown(mut self) -> BackendResult<()> {
        self.drain();
        self.client
            .send(Message::Request(Action::Quit))
            .await
            .map_err(|_| BackendError::Disconnected)?;
        // The engine task ends on Quit; give it a moment to release the device.
        tokio::time::sleep(Duration::from_millis(300)).await;
        Ok(())
    }
}
