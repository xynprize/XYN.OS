//! D04 scenario runner. Usage:
//!   xyn-maolan-spike <scenario> --out DIR --fixture SINE_WAV [--device PCM] [--input-device PCM]
//!     [--period FRAMES] [--input-port N] [--plugin VST3]
//!     [--midi RAWMIDI --notes N --seconds S [--expect-pitches 60,62,...]]
//! Scenarios: see `SCENARIOS`. `all` runs render, restart and protocol; device-loop and
//! hardware scenarios (latency, play-record, impulse-record, midi-record, ...) are named explicitly.

use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use xyn_protocol::{API_VERSION, Request, Response, Status};
use xyn_spike_maolan::{
    analysis::{self, analyse_tone, max_abs_diff, read_channel0},
    dispatch::{ControlDispatcher, ProjectState},
    evidence::{Log, Record, Verdict},
    maolan::{MAOLAN_VERSION, MaolanBackend},
    port::{DeviceSpec, EngineBackend, RecordedTake},
};

const TONE_HZ: f64 = 1000.0;
/// Fixture level: -18 dBFS sine peak.
const FIXTURE_AMP: f64 = 0.125_892_54;

#[derive(Debug, Clone)]
struct Opts {
    scenario: String,
    out: PathBuf,
    fixture: PathBuf,
    device: DeviceSpec,
    plugin: Option<PathBuf>,
    /// Raw MIDI device node for `midi-record`, e.g. /dev/snd/midiC1D0.
    midi: Option<String>,
    /// Notes the person will play during `midi-record`.
    midi_notes: usize,
    /// How long `midi-record` records, in seconds.
    midi_seconds: u64,
    /// Exact note pitches `midi-record` expects, in order, for a scripted sender.
    midi_pitches: Option<Vec<u8>>,
}

const SCENARIOS: &[&str] = &[
    "render",
    "restart",
    "protocol",
    "latency",
    "vst3",
    "impulse-record",
    "play-record",
    "jack-probe",
    "midi-record",
    "all",
];

fn parse() -> Result<Opts, String> {
    let mut args = std::env::args().skip(1);
    let scenario = args.next().ok_or("missing scenario")?;
    if !SCENARIOS.contains(&scenario.as_str()) {
        return Err(format!(
            "unknown scenario {scenario}; expected one of {}",
            SCENARIOS.join(", ")
        ));
    }
    let (mut out, mut fixture, mut plugin, mut midi) = (None, None, None, None);
    let (mut midi_notes, mut midi_seconds, mut midi_pitches) = (8usize, 20u64, None);
    let mut device = DeviceSpec {
        device: "null".into(),
        input_device: None,
        sample_rate_hz: 48_000,
        period_frames: 256,
        nperiods: 2,
        input_port: 0,
    };
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--out" => out = Some(PathBuf::from(value()?)),
            "--fixture" => fixture = Some(PathBuf::from(value()?)),
            "--plugin" => plugin = Some(PathBuf::from(value()?)),
            "--midi" => midi = Some(value()?),
            "--notes" => midi_notes = value()?.parse().map_err(|e| format!("{e}"))?,
            "--seconds" => midi_seconds = value()?.parse().map_err(|e| format!("{e}"))?,
            "--expect-pitches" => {
                let pitches = value()?
                    .split(',')
                    .map(|p| {
                        p.trim()
                            .parse::<u8>()
                            .map_err(|e| format!("pitch {p}: {e}"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                midi_notes = pitches.len();
                midi_pitches = Some(pitches);
            }
            "--device" => device.device = value()?,
            "--input-device" => device.input_device = Some(value()?),
            "--period" => device.period_frames = value()?.parse().map_err(|e| format!("{e}"))?,
            "--input-port" => device.input_port = value()?.parse().map_err(|e| format!("{e}"))?,
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok(Opts {
        scenario,
        out: out.ok_or("--out is required")?,
        fixture: fixture.ok_or("--fixture is required")?,
        device,
        plugin,
        midi,
        midi_notes,
        midi_seconds,
        midi_pitches,
    })
}

/// Thin Control API client: every scenario goes through request envelopes, like a GUI or TUI.
struct Session {
    dispatcher: ControlDispatcher<MaolanBackend>,
    next: u64,
}

impl Session {
    async fn start(dir: &Path, device: &DeviceSpec) -> Result<(Self, Value), String> {
        let mut backend = MaolanBackend::start(dir).await.map_err(|e| e.to_string())?;
        let info = backend
            .open_device(device)
            .await
            .map_err(|e| e.to_string())?;
        Ok((
            Self {
                dispatcher: ControlDispatcher::new(backend),
                next: 0,
            },
            json!(info),
        ))
    }

    async fn call(&mut self, command: &str, args: Value) -> Response {
        self.call_at(command, args, None).await
    }

    async fn call_at(&mut self, command: &str, args: Value, expected: Option<u64>) -> Response {
        self.next += 1;
        let req = Request {
            api_version: API_VERSION,
            request_id: format!("req-{}", self.next),
            expected_revision: expected,
            command: command.into(),
            args,
            transaction_id: None,
        };
        self.dispatcher.handle(req).await
    }

    async fn ok(&mut self, command: &str, args: Value) -> Result<Value, String> {
        let r = self.call(command, args).await;
        match r.status {
            Status::Applied => Ok(r.result.unwrap_or(Value::Null)),
            _ => Err(format!("{command}: {:?}", r.error)),
        }
    }
}

fn record(
    log: &mut Log,
    o: &Opts,
    check: &str,
    expected: &str,
    actual: Value,
    pass: bool,
    note: &str,
) {
    log.push(Record {
        check: check.into(),
        engine: MAOLAN_VERSION.into(),
        device: o.device.device.clone(),
        expected: expected.into(),
        actual,
        verdict: if pass { Verdict::Pass } else { Verdict::Fail },
        note: note.into(),
    });
}

fn blocked(log: &mut Log, o: &Opts, check: &str, why: String) {
    log.push(Record {
        check: check.into(),
        engine: MAOLAN_VERSION.into(),
        device: o.device.device.clone(),
        expected: "scenario runs".into(),
        actual: json!({ "error": why }),
        verdict: Verdict::Blocked,
        note: String::new(),
    });
}

fn fixture_frames(path: &Path) -> Result<usize, String> {
    Ok(read_channel0(path)?.0.len())
}

/// Builds the one-track render project and returns (session, trackId, frames).
async fn build_render_project(o: &Opts, dir: &Path) -> Result<(Session, String, usize), String> {
    let frames = fixture_frames(&o.fixture)?;
    let (mut s, _) = Session::start(dir, &o.device).await?;
    let track = s
        .ok(
            "track.create",
            json!({ "name": "Tone", "inputs": 1, "outputs": 2 }),
        )
        .await?;
    let track = track["trackId"].as_str().ok_or("no trackId")?.to_owned();
    s.ok(
        "clip.place",
        json!({ "trackId": track, "path": o.fixture, "start": 0, "length": frames }),
    )
    .await?;
    Ok((s, track, frames))
}

async fn render_check(
    log: &mut Log,
    o: &Opts,
    s: &mut Session,
    track: &str,
    frames: usize,
    label: &str,
    gain_db: f64,
) -> Result<PathBuf, String> {
    let path = o.out.join(format!("{label}.wav"));
    s.ok(
        "project.render",
        json!({ "trackId": track, "path": path, "start": 0, "length": frames }),
    )
    .await?;
    let (samples, rate) = read_channel0(&path)?;
    let report = analyse_tone(&samples, rate, TONE_HZ);
    let expected_amp = FIXTURE_AMP * 10f64.powf(gain_db / 20.0);
    let level_err_db = 20.0 * (report.tone_amplitude / expected_amp).log10();
    let complete = report.frames == frames
        && report.onset.is_some_and(|f| f <= 2)
        && report.trailing_silence <= rate as usize / 1000;
    let pass = complete
        && report.dropouts.is_empty()
        && level_err_db.abs() < 0.1
        && report.tone_purity > 0.99;
    record(
        log,
        o,
        &format!("render.{label}"),
        &format!(
            "{frames} frames of 1 kHz at {:.4} amplitude ({gain_db} dB), no dropouts or missing tail",
            expected_amp
        ),
        json!({ "report": report, "level_error_db": level_err_db }),
        pass,
        "offline bounce through TrackOfflineBounce",
    );
    Ok(path)
}

async fn scenario_render(log: &mut Log, o: &Opts) -> Result<ProjectState, String> {
    let dir = o.out.join("session-render");
    let (mut s, track, frames) = build_render_project(o, &dir).await?;
    let unity = render_check(log, o, &mut s, &track, frames, "unity", 0.0).await?;
    // Sample-exact against the source over the region the engine actually rendered.
    let (src, _) = read_channel0(&o.fixture)?;
    let (out, _) = read_channel0(&unity)?;
    let n = src.len().min(out.len());
    let rendered = out
        .iter()
        .rposition(|x| x.abs() > 1e-6)
        .map_or(0, |i| i + 1)
        .min(n);
    let diff = max_abs_diff(&src[..rendered], &out[..rendered], 0);
    record(
        log,
        o,
        "render.bit_exact_unity",
        "unity render equals the 24-bit source within float precision at lag 0",
        json!({ "compared_frames": rendered, "max_abs_diff": diff }),
        rendered > 0 && diff < 1e-6,
        "compares only the frames the engine rendered; a missing tail is reported by render.unity",
    );
    // Same project bounced again without changes: should equal the first bounce.
    let again = render_check(log, o, &mut s, &track, frames, "unity_repeat", 0.0).await?;
    let (rep, _) = read_channel0(&again)?;
    let differs = |(a, b): (&f32, &f32)| (a - b).abs() > 1e-7;
    record(
        log,
        o,
        "render.repeat_identical",
        "a second bounce of the unchanged project equals the first",
        json!({
            "first_differing_frame": out.iter().zip(&rep).position(differs),
            "differing_frames": out.iter().zip(&rep).filter(|&p| differs(p)).count(),
            "first_render_silent": rendered == 0,
        }),
        rendered > 0 && out == rep,
        "",
    );
    s.ok("track.set", json!({ "trackId": track, "gainDb": -6.0 }))
        .await?;
    render_check(log, o, &mut s, &track, frames, "minus6db", -6.0).await?;
    let project = s.dispatcher.project().clone();
    std::fs::write(
        o.out.join("project.json"),
        serde_json::to_vec_pretty(&project).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    s.dispatcher
        .into_backend()
        .shutdown()
        .await
        .map_err(|e| e.to_string())?;
    Ok(project)
}

async fn scenario_restart(log: &mut Log, o: &Opts, saved: ProjectState) -> Result<(), String> {
    // A fresh engine, as after a crash or service restart; the Xyn project file is the only state
    // kept, so restore from what is on disk and check it decodes to the model that was saved.
    let bytes =
        std::fs::read(o.out.join("project.json")).map_err(|e| format!("read project.json: {e}"))?;
    let project: ProjectState =
        serde_json::from_slice(&bytes).map_err(|e| format!("decode project.json: {e}"))?;
    let file_matches_model = project == saved;
    let dir = o.out.join("session-restart");
    let mut backend = MaolanBackend::start(&dir)
        .await
        .map_err(|e| e.to_string())?;
    backend
        .open_device(&o.device)
        .await
        .map_err(|e| e.to_string())?;
    let mut d = ControlDispatcher::new(backend);
    d.restore(project.clone())
        .await
        .map_err(|e| e.to_string())?;
    let engine_ids = d
        .backend_mut()
        .engine_tracks()
        .await
        .map_err(|e| e.to_string())?;
    let same_tracks = engine_ids.len() == project.tracks.len()
        && project
            .tracks
            .iter()
            .all(|t| engine_ids.contains(&t.spec.id));
    let mut s = Session {
        dispatcher: d,
        next: 1000,
    };
    let track = project.tracks[0].spec.id.to_string();
    let frames = project.tracks[0].clips[0].length;
    let restored = render_check(
        log,
        o,
        &mut s,
        &track,
        frames,
        "restored",
        f64::from(project.tracks[0].gain_db),
    )
    .await?;
    // Compare with source x saved gain rather than an earlier bounce, which may itself be damaged
    // (render.repeat_identical).
    let (src, _) = read_channel0(&o.fixture)?;
    let (got, _) = read_channel0(&restored)?;
    let g = 10f32.powf(project.tracks[0].gain_db / 20.0);
    let scaled: Vec<f32> = src.iter().map(|x| x * g).collect();
    let diff = max_abs_diff(&scaled, &got, 0);
    let rev_kept = s.dispatcher.project().revision == project.revision;
    record(
        log,
        o,
        "state.restart_roundtrip",
        "project.json decodes to the saved model; a new engine restored from it renders source x saved gain within 1e-6; same track IDs and revision",
        json!({ "project_file_matches_saved_model": file_matches_model, "engine_track_ids_match": same_tracks, "max_abs_diff_vs_expected": diff, "revision_kept": rev_kept }),
        file_matches_model && same_tracks && diff < 1e-6 && rev_kept,
        "engine holds no project file: Xyn model replays onto it",
    );
    s.dispatcher
        .into_backend()
        .shutdown()
        .await
        .map_err(|e| e.to_string())
}

async fn scenario_protocol(log: &mut Log, o: &Opts) -> Result<(), String> {
    let dir = o.out.join("session-protocol");
    let (mut s, _) = Session::start(&dir, &o.device).await?;
    let r = s.call("track.create", json!({ "name": "A" })).await;
    let rev = r.revision;
    let stale = s
        .call_at("track.create", json!({ "name": "B" }), Some(rev + 7))
        .await;
    let bad_gain = s
        .call("track.set", json!({ "trackId": r.result.as_ref().map_or(Value::Null, |v| v["trackId"].clone()), "gainDb": 99.0 }))
        .await;
    let unknown = s.call("fx.add", json!({})).await;
    let missing = s
        .call(
            "track.set",
            json!({ "trackId": uuid::Uuid::new_v4(), "gainDb": 0.0 }),
        )
        .await;
    // Idempotent replay: resend req-1 and expect the cached response, not a second track.
    let replay = s
        .dispatcher
        .handle(Request {
            api_version: API_VERSION,
            request_id: "req-1".into(),
            expected_revision: None,
            command: "track.create".into(),
            args: json!({ "name": "A" }),
            transaction_id: None,
        })
        .await;
    let tracks = s
        .dispatcher
        .backend_mut()
        .engine_tracks()
        .await
        .map_err(|e| e.to_string())?;
    let code = |r: &Response| {
        r.error
            .as_ref()
            .map(|e| json!(e.code))
            .unwrap_or(Value::Null)
    };
    let pass = r.status == Status::Applied
        && code(&stale) == json!("REVISION_CONFLICT")
        && code(&bad_gain) == json!("INVALID_ARGUMENT")
        && code(&unknown) == json!("UNSUPPORTED")
        && code(&missing) == json!("NOT_FOUND")
        && replay == r
        && tracks.len() == 1;
    record(
        log,
        o,
        "api.envelope_semantics",
        "applied/failed with contract error codes; stale revision rejected; request ID replay is idempotent",
        json!({ "stale": code(&stale), "bad_gain": code(&bad_gain), "unknown": code(&unknown), "missing": code(&missing), "replay_same": replay == r, "engine_tracks": tracks.len() }),
        pass,
        "dispatcher over the real Maolan backend",
    );
    s.dispatcher
        .into_backend()
        .shutdown()
        .await
        .map_err(|e| e.to_string())
}

async fn scenario_latency(log: &mut Log, o: &Opts) -> Result<(), String> {
    let mut backend = MaolanBackend::start(&o.out.join("session-latency"))
        .await
        .map_err(|e| e.to_string())?;
    let info = backend
        .open_device(&o.device)
        .await
        .map_err(|e| e.to_string())?;
    let result = backend.measure_round_trip(Duration::from_secs(20)).await;
    let xruns = backend.xruns().await;
    let pass = result.is_ok();
    record(
        log,
        o,
        "latency.round_trip_vm",
        "in-engine MTDM resolves a device round trip (VM figure, not native)",
        json!({ "device": info, "round_trip_frames": result.as_ref().ok(), "round_trip_ms": result.as_ref().ok().map(|f| f / f64::from(info.sample_rate_hz) * 1000.0), "error": result.as_ref().err().map(ToString::to_string), "mtdm": backend.last_iodelay, "xruns": xruns }),
        pass,
        "VM functional evidence only; native timing needs bare metal (AGENTS.md)",
    );
    backend.shutdown().await.map_err(|e| e.to_string())
}

/// Plays `source` on one track to the device and records the device input on another (a
/// loopback device makes these meet). Returns the device info, the take and the xrun count.
async fn loop_record(
    o: &Opts,
    source: &Path,
    dir: &Path,
) -> Result<(Value, Option<RecordedTake>, u64), String> {
    let frames = fixture_frames(source)?;
    let (mut s, info) = Session::start(dir, &o.device).await?;
    let mut track = async |name: &str| -> Result<Value, String> {
        Ok(s.ok(
            "track.create",
            json!({ "name": name, "inputs": 1, "outputs": 2 }),
        )
        .await?["trackId"]
            .clone())
    };
    let player = track("Player").await?;
    let rec = track("Recorder").await?;
    for (cmd, args) in [
        (
            "clip.place",
            json!({ "trackId": player, "path": source, "start": 0, "length": frames }),
        ),
        (
            "route.connect",
            json!({ "trackId": player, "endpoint": "device.out" }),
        ),
        (
            "route.connect",
            json!({ "trackId": rec, "endpoint": "device.in" }),
        ),
        ("transport.seek", json!({ "sample": 0 })),
        ("transport.record", json!({ "trackIds": [rec] })),
    ] {
        s.ok(cmd, args).await?;
    }
    let rate = info["sample_rate_hz"].as_u64().unwrap_or(48_000);
    tokio::time::sleep(Duration::from_millis(frames as u64 * 1000 / rate + 1500)).await;
    s.ok("transport.stop", json!({})).await?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let take = s.dispatcher.backend_mut().drain_takes().into_iter().next();
    let xruns = s.dispatcher.backend_mut().xruns().await;
    s.dispatcher
        .into_backend()
        .shutdown()
        .await
        .map_err(|e| e.to_string())?;
    Ok((info, take, xruns))
}

async fn scenario_play_record(log: &mut Log, o: &Opts) -> Result<(), String> {
    let (info, take, xruns) = loop_record(o, &o.fixture, &o.out.join("session-record")).await?;
    let Some(take) = take else {
        record(
            log,
            o,
            "record.loopback_take",
            "one take recorded",
            json!({ "takes": 0, "xruns": xruns, "device": info }),
            false,
            "",
        );
        return Ok(());
    };
    let (samples, rate) = read_channel0(&take.path)?;
    let report = analyse_tone(&samples, rate, TONE_HZ);
    let level_err_db = 20.0 * (report.tone_amplitude / FIXTURE_AMP).log10();
    let tone_frames = match (report.onset, report.offset) {
        (Some(a), Some(b)) => b - a + 1,
        _ => 0,
    };
    let played = fixture_frames(&o.fixture)?;
    let missing = played.saturating_sub(tone_frames + 1);
    let pass = report.dropouts.is_empty()
        && level_err_db.abs() < 1.0
        && report.tone_purity > 0.95
        && missing <= 2;
    record(
        log,
        o,
        "record.loopback_take",
        "take holds the whole played 1 kHz tone at fixture level (+/-1 dB), no dropouts, none missing",
        json!({ "take": take, "report": report, "level_error_db": level_err_db, "tone_frames": tone_frames, "played_frames": played, "missing_frames": missing, "xruns": xruns, "device": info }),
        pass,
        "player track to device out, device in to armed track, through the loopback device",
    );
    std::fs::copy(&take.path, o.out.join("take.wav")).map_err(|e| e.to_string())?;
    Ok(())
}

/// MIDI gate, input half: record notes played live on a hardware controller into a MIDI track.
/// Needs a person at the controller, so it is never part of `all`.
async fn scenario_midi_record(log: &mut Log, o: &Opts) -> Result<(), String> {
    use maolan_engine::{kind::Kind, message::Action};
    let midi = o
        .midi
        .clone()
        .ok_or("--midi is required, e.g. /dev/snd/midiC1D0")?;
    let mut b = MaolanBackend::start(&o.out.join("session-midi"))
        .await
        .map_err(|e| e.to_string())?;
    let info = b.open_device(&o.device).await.map_err(|e| e.to_string())?;
    let name = "xyn-midi-record".to_string();
    let mut steps = serde_json::Map::new();
    let mut step = |k: &str, r: &Result<Action, xyn_spike_maolan::port::BackendError>| {
        steps.insert(
            k.into(),
            json!(r.as_ref().map(|_| "ok").map_err(ToString::to_string)),
        );
    };
    let r = b
        .engine_request(
            Action::AddTrack {
                name: name.clone(),
                audio_ins: 0,
                midi_ins: 1,
                audio_outs: 2,
                midi_outs: 0,
                folder: false,
                mixosc_addr: None,
            },
            "midi track",
            |a| matches!(a, Action::AddTrack { .. }),
        )
        .await;
    step("track", &r);
    r.map_err(|e| format!("midi track: {e}"))?;
    let r = b
        .engine_request(
            Action::OpenMidiInputDevice(midi.clone()),
            "open midi input",
            |a| matches!(a, Action::OpenMidiInputDevice(_)),
        )
        .await;
    step("open_input", &r);
    r.map_err(|e| format!("open {midi}: {e}"))?;
    let r = b
        .engine_request(
            Action::Connect {
                from_track: format!("midi:hw:in:{midi}"),
                from_port: 0,
                to_track: name.clone(),
                to_port: 0,
                kind: Kind::MIDI,
            },
            "connect midi",
            |a| matches!(a, Action::Connect { .. }),
        )
        .await;
    step("connect", &r);
    r.map_err(|e| format!("connect: {e}"))?;
    for (key, action) in [
        ("arm", Action::TrackToggleArm(name.clone())),
        ("transport_zero", Action::TransportPosition(0)),
        ("record_enable", Action::SetRecordEnabled(true)),
        ("play", Action::Play),
    ] {
        let want = std::mem::discriminant(&action);
        let r = b
            .engine_request(action, "record start", move |a| {
                std::mem::discriminant(a) == want
            })
            .await;
        step(key, &r);
        r.map_err(|e| format!("{key}: {e}"))?;
    }
    eprintln!(
        "\n>>> RECORDING: play exactly {} separate notes on the controller in the next {} s <<<\n",
        o.midi_notes, o.midi_seconds
    );
    tokio::time::sleep(Duration::from_secs(o.midi_seconds)).await;
    for (key, action) in [
        ("stop", Action::Stop),
        ("record_disable", Action::SetRecordEnabled(false)),
    ] {
        let want = std::mem::discriminant(&action);
        let r = b
            .engine_request(action, "record stop", move |a| {
                std::mem::discriminant(a) == want
            })
            .await;
        step(key, &r);
    }
    eprintln!(">>> stopped <<<");
    let takes = b.wait_midi_takes(Duration::from_secs(5)).await;
    let xruns = b.xruns().await;
    let _ = b.shutdown().await;
    let take = takes.iter().find(|(track, _)| *track == name);
    let summary = take.map(|(_, path)| {
        std::fs::read(path)
            .map_err(|e| format!("read {}: {e}", path.display()))
            .and_then(|bytes| analysis::summarise_midi(&bytes))
    });
    if let Some((_, path)) = take {
        let _ = std::fs::copy(path, o.out.join("midi-take.mid"));
    }
    let got = summary.as_ref().and_then(|r| r.as_ref().ok());
    let counts_ok = got.is_some_and(|m| m.note_ons == o.midi_notes && m.note_offs == o.midi_notes);
    // With a scripted sender the exact pitches are known, so a substituted or reordered note
    // fails. A person's playing is only counted; the pitches are reported for them to compare.
    let (expected, pitches_ok, note) = match &o.midi_pitches {
        Some(want) => (
            "a MIDI take holds exactly the notes sent, in order: the same note-on and note-off pitches",
            got.is_some_and(|m| m.note_on_pitches == *want && m.note_off_pitches == *want),
            "scripted sender; pitches and order checked",
        ),
        None => (
            "a MIDI take holds exactly N note-ons and N note-offs (pitches reported, not checked)",
            true,
            "needs a person at the controller; extra or missed notes fail it; compare summary.note_on_pitches with what was played",
        ),
    };
    record(
        log,
        o,
        "midi.record_from_controller",
        expected,
        json!({ "device": midi, "expected_notes": o.midi_notes, "expected_pitches": o.midi_pitches, "steps": steps, "takes": takes, "summary": summary, "xruns": xruns, "audio": info }),
        counts_ok && pitches_ok,
        note,
    );
    Ok(())
}

fn peak_index(samples: &[f32]) -> Option<usize> {
    samples
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .filter(|(_, x)| x.abs() > 1e-3)
        .map(|(i, _)| i)
}

async fn scenario_impulse_record(log: &mut Log, o: &Opts) -> Result<(), String> {
    let source = o.fixture.with_file_name("impulse-2s.wav");
    let (src, _) = read_channel0(&source)?;
    let (info, take, xruns) = loop_record(o, &source, &o.out.join("session-impulse")).await?;
    let src_peak = peak_index(&src);
    let (take_peak, take_start) = match &take {
        Some(t) => (peak_index(&read_channel0(&t.path)?.0), Some(t.start)),
        None => (None, None),
    };
    // Where the recorded impulse lands on the timeline, relative to where it was played.
    let offset = match (src_peak, take_peak, take_start) {
        (Some(s), Some(t), Some(start)) => Some((start + t) as i64 - s as i64),
        _ => None,
    };
    record(
        log,
        o,
        "record.alignment_vm",
        "recorded impulse lands on the timeline where it was played (|offset| <= 2 frames)",
        json!({ "source_peak": src_peak, "take_start": take_start, "take_peak": take_peak, "timeline_offset_frames": offset, "offset_ms": offset.map(|f| f as f64 * 1000.0 / f64::from(info["sample_rate_hz"].as_u64().unwrap_or(48_000) as u32)), "xruns": xruns, "device": info }),
        offset.is_some_and(|f| f.abs() <= 2),
        "VM functional evidence only; shows whether capture is latency-compensated",
    );
    Ok(())
}

async fn scenario_jack_probe(log: &mut Log, o: &Opts) -> Result<(), String> {
    let mut backend = MaolanBackend::start(&o.out.join("session-jack"))
        .await
        .map_err(|e| e.to_string())?;
    let mut spec = o.device.clone();
    spec.device = "jack".into();
    let opened = backend.open_device(&spec).await;
    let track = match &opened {
        Ok(_) => {
            let t = xyn_spike_maolan::port::TrackSpec {
                id: uuid::Uuid::new_v4(),
                name: "J".into(),
                inputs: 1,
                outputs: 2,
            };
            Some(backend.create_track(&t).await)
        }
        Err(_) => None,
    };
    let track_ok = matches!(track, Some(Ok(())));
    record(
        log,
        o,
        "jack.track_on_jack_backend",
        "with the JACK backend open, an audio track can be created",
        json!({ "open": opened.as_ref().map_err(ToString::to_string), "create_track": track.map(|r| r.map_err(|e| e.to_string())) }),
        track_ok,
        "PipeWire's JACK API is the XynOS session path (ADR 002)",
    );
    backend.shutdown().await.map_err(|e| e.to_string())
}

/// VST3 gate probe, engine-direct (plugin hosting is not behind the Control API in this spike):
/// load a plugin into a track, route the track through it, change one parameter and check the
/// rendered audio changes, then ask for the plugin's editor and look for its X11 window.
async fn scenario_vst3(log: &mut Log, o: &Opts) -> Result<(), String> {
    use maolan_engine::message::{Action, PluginGraphNode, QueryReply};
    let plugin = o.plugin.clone().ok_or("--plugin is required")?;
    let plugin = plugin.to_string_lossy().into_owned();
    let dir = o.out.join("session-vst3");
    let (mut s, track, frames) = build_render_project(o, &dir).await?;
    let id = uuid::Uuid::parse_str(&track).map_err(|e| e.to_string())?;
    let name = s
        .dispatcher
        .backend_mut()
        .engine_track(id)
        .map_err(|e| e.to_string())?;
    let mut steps = serde_json::Map::new();
    let b = s.dispatcher.backend_mut();
    let loaded = b
        .engine_request(
            Action::TrackLoadVst3Plugin {
                track_name: name.clone(),
                plugin_id: plugin.clone(),
                instance_id: None,
            },
            "load vst3",
            |a| matches!(a, Action::TrackLoadVst3Plugin { .. }),
        )
        .await;
    steps.insert(
        "load".into(),
        json!(loaded.as_ref().map(|_| "ok").map_err(ToString::to_string)),
    );
    loaded.map_err(|e| format!("load: {e}"))?;
    let graph = |n: String| {
        move |r: QueryReply| match r {
            QueryReply::TrackPluginGraph {
                track_name,
                plugins,
                connections,
                ..
            } if track_name == n => Some((
                plugins
                    .iter()
                    .map(|p| {
                        (
                            p.instance_id,
                            p.name.clone(),
                            p.main_audio_inputs,
                            p.main_audio_outputs,
                        )
                    })
                    .collect::<Vec<_>>(),
                connections
                    .iter()
                    .map(|c| {
                        format!(
                            "{:?}:{} -> {:?}:{}",
                            c.from_node, c.from_port, c.to_node, c.to_port
                        )
                    })
                    .collect::<Vec<_>>(),
            )),
            _ => None,
        }
    };
    let (plugins, before) = b
        .engine_query(
            Action::TrackGetPluginGraph {
                track_name: name.clone(),
                include_state: false,
            },
            "plugin graph",
            graph(name.clone()),
        )
        .await
        .map_err(|e| format!("graph: {e}"))?;
    steps.insert("plugins".into(), json!(plugins));
    steps.insert("graph_before".into(), json!(before));
    let (instance, _, ins, outs) = plugins
        .first()
        .cloned()
        .ok_or("plugin not in track graph")?;
    // Re-route: track input -> plugin -> track output, replacing any direct input->output link.
    let node = PluginGraphNode::Vst3PluginInstance(instance);
    let mut wiring = Vec::new();
    for port in 0..2 {
        let r = b
            .engine_request(
                Action::TrackDisconnectPluginAudio {
                    track_name: name.clone(),
                    from_node: PluginGraphNode::TrackInput,
                    from_port: 0,
                    to_node: PluginGraphNode::TrackOutput,
                    to_port: port,
                },
                "disconnect direct",
                |a| matches!(a, Action::TrackDisconnectPluginAudio { .. }),
            )
            .await;
        wiring.push(format!("disconnect in0->out{port}: {:?}", r.map(drop)));
    }
    for port in 0..ins.clamp(1, 2) {
        let r = b
            .engine_request(
                Action::TrackConnectPluginAudio {
                    track_name: name.clone(),
                    from_node: PluginGraphNode::TrackInput,
                    from_port: 0,
                    to_node: node.clone(),
                    to_port: port,
                },
                "connect in->plugin",
                |a| matches!(a, Action::TrackConnectPluginAudio { .. }),
            )
            .await;
        wiring.push(format!("connect in0->plugin{port}: {:?}", r.map(drop)));
    }
    for port in 0..outs.clamp(1, 2) {
        let r = b
            .engine_request(
                Action::TrackConnectPluginAudio {
                    track_name: name.clone(),
                    from_node: node.clone(),
                    from_port: port,
                    to_node: PluginGraphNode::TrackOutput,
                    to_port: port,
                },
                "connect plugin->out",
                |a| matches!(a, Action::TrackConnectPluginAudio { .. }),
            )
            .await;
        wiring.push(format!(
            "connect plugin{port}->out{port}: {:?}",
            r.map(drop)
        ));
    }
    steps.insert("wiring".into(), json!(wiring));
    let (_, after) = b
        .engine_query(
            Action::TrackGetPluginGraph {
                track_name: name.clone(),
                include_state: false,
            },
            "plugin graph",
            graph(name.clone()),
        )
        .await
        .map_err(|e| format!("graph: {e}"))?;
    steps.insert("graph_after".into(), json!(after));
    let params = b
        .engine_query(
            Action::TrackGetVst3Parameters {
                track_name: name.clone(),
                instance_id: instance,
            },
            "vst3 params",
            |r| match r {
                QueryReply::TrackVst3Parameters { parameters, .. } => Some(parameters),
                _ => None,
            },
        )
        .await
        .map_err(|e| format!("params: {e}"))?;
    steps.insert("parameter_count".into(), json!(params.len()));
    steps.insert(
        "parameters_head".into(),
        json!(
            params
                .iter()
                .take(12)
                .map(|p| format!("{} {} default={:.3}", p.id, p.title, p.default_value))
                .collect::<Vec<_>>()
        ),
    );
    let render_amp = async |s: &mut Session, label: &str| -> Result<f64, String> {
        let path = o.out.join(format!("vst3-{label}.wav"));
        s.ok(
            "project.render",
            json!({ "trackId": track, "path": path, "start": 0, "length": frames }),
        )
        .await?;
        let (x, rate) = read_channel0(&path)?;
        Ok(analysis::tone_amplitude(&x, rate, TONE_HZ))
    };
    // Stock offline bounce can drop audio between runs (F4), so every level is rendered twice and
    // only counts when both renders agree; a rejected parameter write never counts.
    const STABLE_DB: f64 = 0.2;
    let db = |a: f64, b: f64| 20.0 * (a.max(1e-9) / b.max(1e-9)).log10();
    let base = render_amp(&mut s, "default").await?;
    let base_repeat = render_amp(&mut s, "default-repeat").await?;
    let base_stable = db(base_repeat, base).abs() < STABLE_DB;
    steps.insert("tone_amp_default_repeat".into(), json!(base_repeat));
    steps.insert("baseline_stable".into(), json!(base_stable));
    let (fx, fx_rate) = read_channel0(&o.fixture)?;
    let dry = analysis::tone_amplitude(&fx, fx_rate, TONE_HZ);
    steps.insert("tone_amp_fixture".into(), json!(dry));
    steps.insert("tone_amp_through_plugin".into(), json!(base));
    // Maolan 0.4.29 does not enumerate out-of-process VST3 parameters (vst3_proc.rs starts with an
    // empty list), so when none come back, set raw IDs and look for an audible change.
    let candidates: Vec<(u32, String, f64)> = if params.is_empty() {
        (0..8).map(|id| (id, format!("raw id {id}"), 1.0)).collect()
    } else {
        let mut v: Vec<_> = params
            .iter()
            .map(|p| (p.id, p.title.clone(), p.default_value))
            .collect();
        v.sort_by_key(|(_, t, _)| !t.to_lowercase().contains("dry"));
        v.truncate(8);
        v
    };
    let mut attempts = Vec::new();
    let mut best = 0.0f64;
    // Each trial is measured against the level before it, so earlier writes don't count again.
    let mut prev = base_repeat;
    for (id, title, default) in candidates {
        if !base_stable {
            break;
        }
        let target = if default > 0.5 { 0.0 } else { 1.0 };
        let set = s
            .dispatcher
            .backend_mut()
            .engine_request(
                Action::TrackSetVst3Parameter {
                    track_name: name.clone(),
                    instance_id: instance,
                    param_id: id,
                    value: target,
                },
                "set vst3 param",
                |a| matches!(a, Action::TrackSetVst3Parameter { .. }),
            )
            .await;
        let after = render_amp(&mut s, &format!("param{id}")).await?;
        let after_repeat = render_amp(&mut s, &format!("param{id}-repeat")).await?;
        let stable = db(after_repeat, after).abs() < STABLE_DB;
        let delta_db = db(after, prev);
        let counted = set.is_ok() && stable;
        attempts.push(json!({ "id": id, "title": title, "to": target, "set": set.as_ref().map(|_| "ok").map_err(ToString::to_string), "tone_amp_after": after, "tone_amp_after_repeat": after_repeat, "stable": stable, "delta_db": delta_db, "counted": counted }));
        if counted {
            if delta_db.abs() > best.abs() {
                best = delta_db;
            }
            prev = after_repeat;
            if delta_db.abs() > 1.0 {
                break;
            }
        } else {
            // An uncounted write may still have changed the plugin (Maolan forwards even
            // rejected raw-ID writes), so the old level no longer describes it. Measure the
            // current state twice before the next trial, or stop if it won't hold still.
            let again = render_amp(&mut s, &format!("param{id}-rebase")).await?;
            let again_repeat = render_amp(&mut s, &format!("param{id}-rebase-repeat")).await?;
            let rebased = db(again_repeat, again).abs() < STABLE_DB;
            attempts.push(json!({ "rebaseline_after": id, "tone_amp": again, "tone_amp_repeat": again_repeat, "stable": rebased }));
            if !rebased {
                break;
            }
            prev = again_repeat;
        }
    }
    steps.insert("attempts".into(), json!(attempts));
    record(
        log,
        o,
        "fx.vst3_parameter_changes_audio",
        "an accepted VST3 parameter write changes the rendered 1 kHz level by more than 1 dB, with baseline and result each repeatable within 0.2 dB",
        json!({ "plugin": plugin, "engine_parameter_count": params.len(), "steps": steps, "tone_amp_default": base, "best_delta_db": best }),
        base_stable && best.abs() > 1.0,
        "engine-direct; rendered offline through the out-of-process plugin host; unstable or rejected trials are not counted",
    );
    // Editor: ask the engine to show it, then look at what the X server actually has. The engine's
    // reply and the window are recorded separately, since they disagreed in testing.
    let xwininfo = |args: &[&str]| {
        std::process::Command::new("xwininfo")
            .args(args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    };
    let stem = std::path::Path::new(&plugin)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let shown = s
        .dispatcher
        .backend_mut()
        .engine_request(
            Action::TrackShowVst3Gui {
                track_name: name.clone(),
                instance_id: instance,
            },
            "show vst3 gui",
            |a| matches!(a, Action::TrackShowVst3Gui { .. }),
        )
        .await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let tree = xwininfo(&["-root", "-tree"]);
    if tree.is_empty() {
        // No xwininfo or no X display: the window can't be looked at, which is not a failed editor.
        blocked(
            log,
            o,
            "fx.vst3_editor_window",
            "xwininfo printed nothing: not on PATH, or no X display".into(),
        );
    }
    // The host titles its container window with the bundle's file stem.
    let container = tree
        .lines()
        .find(|l| l.contains(&format!("\"{stem}\"")))
        .and_then(|l| l.split_whitespace().next())
        .map(str::to_owned);
    let (geometry, children, shot) = match &container {
        Some(id) => {
            let info = xwininfo(&["-id", id]);
            let dim = |k: &str| {
                info.lines()
                    .find_map(|l| l.trim().strip_prefix(k))
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .unwrap_or(0)
            };
            let kids = xwininfo(&["-id", id, "-children"])
                .lines()
                .filter(|l| l.trim_start().starts_with("0x"))
                .count();
            let png = o.out.join("vst3-editor.png");
            let ok = std::process::Command::new("import")
                .args(["-window", id, &png.to_string_lossy()])
                .status()
                .is_ok_and(|st| st.success());
            ((dim("Width:"), dim("Height:")), kids, ok.then_some(png))
        }
        None => ((0, 0), 0, None),
    };
    // The host's container starts at 800x600; a different size means the plugin's view resized it.
    let resized_by_plugin = geometry != (800, 600) && geometry.0 > 0;
    if !tree.is_empty() {
        record(
            log,
            o,
            "fx.vst3_editor_window",
            "the plugin's own editor view is embedded in the host's X11 container (child window present, container sized by the plugin)",
            json!({ "display": std::env::var("DISPLAY").ok(), "container": container, "geometry": geometry, "children": children, "screenshot": shot }),
            container.is_some() && children > 0 && resized_by_plugin,
            "X11 only; software GL (Mesa llvmpipe) on Xvfb, so this proves embedding, not native rendering speed",
        );
    }
    record(
        log,
        o,
        "fx.vst3_editor_show_ack",
        "the engine acknowledges TrackShowVst3Gui as applied",
        json!({ "show": shown.as_ref().map(|_| "ok").map_err(ToString::to_string) }),
        shown.is_ok(),
        "engine-direct",
    );
    s.dispatcher
        .into_backend()
        .shutdown()
        .await
        .map_err(|e| e.to_string())
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let o = match parse() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::from(2);
        }
    };
    let mut log = Log::create(&o.out).expect("evidence dir");
    let run = |name: &str| {
        o.scenario == name
            || (o.scenario == "all" && matches!(name, "render" | "restart" | "protocol"))
    };
    if run("render") || run("restart") {
        match scenario_render(&mut log, &o).await {
            Ok(project) if run("restart") => {
                if let Err(e) = scenario_restart(&mut log, &o, project).await {
                    blocked(&mut log, &o, "state.restart_roundtrip", e);
                }
            }
            Ok(_) => {}
            Err(e) => blocked(&mut log, &o, "render", e),
        }
    }
    if run("protocol")
        && let Err(e) = scenario_protocol(&mut log, &o).await
    {
        blocked(&mut log, &o, "api.envelope_semantics", e);
    }
    if run("latency")
        && let Err(e) = scenario_latency(&mut log, &o).await
    {
        blocked(&mut log, &o, "latency.round_trip_vm", e);
    }
    if run("vst3")
        && let Err(e) = scenario_vst3(&mut log, &o).await
    {
        blocked(&mut log, &o, "fx.vst3_load_param_editor", e);
    }
    if run("impulse-record")
        && let Err(e) = scenario_impulse_record(&mut log, &o).await
    {
        blocked(&mut log, &o, "record.alignment_vm", e);
    }
    if run("play-record")
        && let Err(e) = scenario_play_record(&mut log, &o).await
    {
        blocked(&mut log, &o, "record.loopback_take", e);
    }
    if run("jack-probe")
        && let Err(e) = scenario_jack_probe(&mut log, &o).await
    {
        blocked(&mut log, &o, "jack.track_on_jack_backend", e);
    }
    if run("midi-record")
        && let Err(e) = scenario_midi_record(&mut log, &o).await
    {
        blocked(&mut log, &o, "midi.record_from_controller", e);
    }
    let blocked_n = log
        .records
        .iter()
        .filter(|r| r.verdict == Verdict::Blocked)
        .count();
    println!(
        "SUMMARY records={} fail={} blocked={}",
        log.records.len(),
        log.failed(),
        blocked_n
    );
    if log.failed() + blocked_n == 0 {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
