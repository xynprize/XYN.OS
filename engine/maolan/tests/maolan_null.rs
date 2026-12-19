//! The adapter against the real Maolan 0.4.29 engine on ALSA's `null` device: every request
//! goes through the engine's message bus and is confirmed, but nothing is audible. The VM test
//! `daos-smoke` covers sound through PipeWire.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use xyn_control::{EngineControl, Session, storage::RootedProjectStore};
use xyn_engine_maolan::{Backend, DeviceConfig, MaolanEngine};
use xyn_protocol::{Command, ErrorCode, Status, TransportCommand, TransportMode, tool_request};

const A: &str = "00000000-0000-4000-8000-00000000000a";
const B: &str = "00000000-0000-4000-8000-00000000000b";
const CLIP: &str = "00000000-0000-4000-8000-0000000000c1";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xyn-maolan-null-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn null_device() -> DeviceConfig {
    DeviceConfig {
        device: "null".into(),
        ..DeviceConfig::default()
    }
}

fn write_tone(path: &Path, frames: u32) -> String {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 48_000,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut wav = hound::WavWriter::create(path, spec).unwrap();
    for n in 0..frames {
        let phase = std::f32::consts::TAU * 1000.0 * n as f32 / 48_000.0;
        wav.write_sample(0.125 * phase.sin()).unwrap();
    }
    wav.finalize().unwrap();
    format!("{:x}", Sha256::digest(std::fs::read(path).unwrap()))
}

fn command(name: &str, args: Value) -> Command {
    Command::decode(&tool_request("r".into(), name.into(), args, None)).unwrap()
}

fn names(engine: &mut MaolanEngine) -> Vec<String> {
    let mut names = engine.backend_mut().track_names().unwrap();
    names.sort();
    names
}

#[test]
fn adapter_drives_the_real_engine() {
    let root = scratch("adapter");
    let mut engine = MaolanEngine::start(null_device(), &root.join("engine"), &root).unwrap();
    assert_eq!(engine.session_sample_rate(), 48_000);
    let sha = write_tone(&root.join("tone.wav"), 48_000);

    engine
        .apply_transaction(&[
            command("track.create", json!({"trackId": A, "name": "Tone"})),
            command("track.create", json!({"trackId": B, "name": "Other"})),
            command(
                "asset.register",
                json!({"sha256": sha, "path": "tone.wav", "sampleRate": 48000, "frames": 48000}),
            ),
            command(
                "audioClip.place",
                json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 0,
                       "offsetSamples": 0, "lengthSamples": 48000}),
            ),
            command(
                "track.set",
                json!({"trackId": A, "gainDb": -6.0, "muted": true, "arm": true}),
            ),
        ])
        .unwrap();
    assert_eq!(names(&mut engine), [format!("xyn-{A}"), format!("xyn-{B}")]);
    assert_eq!(engine.clip_order()[&format!("xyn-{A}")].len(), 1);

    engine
        .apply(&command(
            "track.set",
            json!({"trackId": A, "muted": false, "arm": false}),
        ))
        .unwrap();
    engine
        .apply(&command("track.remove", json!({"trackId": B})))
        .unwrap();
    assert_eq!(names(&mut engine), [format!("xyn-{A}")]);

    // Maolan would accept a clip it cannot decode and play silence; the adapter refuses it
    // before the engine sees it, and the engine keeps what it had.
    let damaged = b"RIFF\x04\0\0\0WAVEjunk";
    std::fs::write(root.join("damaged.wav"), damaged).unwrap();
    let damaged_sha = format!("{:x}", Sha256::digest(damaged));
    let (index, err) = engine
        .apply_transaction(&[
            command("track.create", json!({"trackId": B, "name": "Other"})),
            command(
                "asset.register",
                json!({"sha256": damaged_sha, "path": "damaged.wav", "sampleRate": 48000,
                       "frames": 48000}),
            ),
            command(
                "audioClip.place",
                json!({"clipId": "00000000-0000-4000-8000-0000000000c9", "trackId": B,
                       "assetSha256": damaged_sha, "startSample": 0, "offsetSamples": 0,
                       "lengthSamples": 48000}),
            ),
        ])
        .unwrap_err();
    assert_eq!(
        (index, err.code),
        (Some(2), ErrorCode::LoadFailed),
        "{err:?}"
    );
    assert_eq!(names(&mut engine), [format!("xyn-{A}")]);
    assert_eq!(engine.clip_order()[&format!("xyn-{A}")].len(), 1);

    let state = engine.transport(TransportCommand::Seek(960)).unwrap();
    assert_eq!(state.position_ticks, 960);
    assert_eq!(
        engine.transport(TransportCommand::Play).unwrap().mode,
        TransportMode::Playing
    );
    std::thread::sleep(std::time::Duration::from_millis(200));
    let stopped = engine.transport(TransportCommand::Stop).unwrap();
    assert_eq!(stopped.mode, TransportMode::Stopped);
    // The null device captures nothing, so there is nothing to record.
    let err = engine.transport(TransportCommand::Record).unwrap_err();
    assert_eq!(err.code, ErrorCode::Unsupported);
    assert!(err.message.contains("no audio input"), "{}", err.message);
    assert!(engine.failure().is_none());
}

#[test]
fn session_edits_and_undo_reach_the_real_engine() {
    let root = scratch("session");
    let engine = MaolanEngine::start(null_device(), &root.join("engine"), &root).unwrap();
    let sha = write_tone(&root.join("tone.wav"), 24_000);
    let mut session =
        Session::new(engine).with_project_store(RootedProjectStore::new(&root).unwrap());
    let mut n = 0;
    let mut call = |name: &str, args: Value| {
        n += 1;
        let response = session.dispatch(tool_request(format!("r{n}"), name.into(), args, None));
        assert_eq!(
            response.status,
            Status::Applied,
            "{name}: {:?}",
            response.error
        );
    };
    call("track.create", json!({"trackId": A, "name": "Tone"}));
    call(
        "asset.register",
        json!({"sha256": sha, "path": "tone.wav", "sampleRate": 48000, "frames": 24000}),
    );
    call(
        "audioClip.place",
        json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 4800,
               "offsetSamples": 0, "lengthSamples": 24000}),
    );
    call("track.set", json!({"trackId": A, "gainDb": -3.0}));
    call("transport.play", json!({}));
    call("transport.stop", json!({}));
    for _ in 0..4 {
        call("project.undo", json!({}));
    }
    for _ in 0..4 {
        call("project.redo", json!({}));
    }
    call("project.save", json!({"path": "song.json"}));
    call("project.new", json!({}));
    call("project.open", json!({"path": "song.json"}));

    // Open the same hash-named source by its verified engine WAV alias.
    call("project.saveAs", json!({"path": "song.xyn"}));
    call("project.new", json!({}));
    call("project.open", json!({"path": "song.xyn"}));
    call(
        "track.set",
        json!({"trackId": A, "pan": -0.5, "swapLR": true, "stereoSeparation": 0.5,
               "phaseInvert": true, "solo": true}),
    );
    call("audioClip.move", json!({"clipId": CLIP,"startSample": 0}));
    call("transport.play", json!({}));
    call("transport.stop", json!({}));
    call("audioClip.remove", json!({"clipId": CLIP}));
    call("project.undo", json!({}));
}

/// Maolan records an armed track (silence, on the null device), writes the take as it stops,
/// and the session places it: the engine then holds the take once, as the project's clip.
#[test]
fn a_take_recorded_by_the_real_engine_becomes_a_clip() {
    let root = scratch("record");
    let device = DeviceConfig {
        record_silent_input: true,
        ..null_device()
    };
    let engine = MaolanEngine::start(device, &root.join("engine"), &root).unwrap();
    let mut session =
        Session::new(engine).with_project_store(RootedProjectStore::new(&root).unwrap());
    let mut n = 0;
    let mut call = |session: &mut Session<MaolanEngine>, name: &str, args: Value| {
        n += 1;
        let response = session.dispatch(tool_request(format!("r{n}"), name.into(), args, None));
        assert_eq!(
            response.status,
            Status::Applied,
            "{name}: {:?}",
            response.error
        );
        response.result.unwrap_or(Value::Null)
    };
    call(
        &mut session,
        "track.create",
        json!({"trackId": A, "name": "Mic"}),
    );
    call(
        &mut session,
        "track.set",
        json!({"trackId": A, "arm": true}),
    );
    let state = call(&mut session, "transport.record", json!({}));
    assert_eq!(state["mode"], "recording");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let state = call(&mut session, "transport.stop", json!({}));
    assert_eq!(state["mode"], "stopped");
    assert!(state.get("takeWarnings").is_none(), "{state}");

    let model = call(&mut session, "project.get", json!({}));
    let clips = model["audioClips"].as_object().unwrap();
    assert_eq!(clips.len(), 1, "{model}");
    let clip = clips.values().next().unwrap();
    assert_eq!(clip["trackId"], A);
    assert!(clip["lengthSamples"].as_u64().unwrap() > 0);
    let asset = &model["assets"][clip["assetSha256"].as_str().unwrap()];
    let path = root.join(asset["path"].as_str().unwrap());
    assert!(path.starts_with(root.join("takes")), "{}", path.display());
    let wav = hound::WavReader::open(&path).unwrap();
    assert_eq!(
        (wav.spec().channels, wav.spec().sample_rate),
        (2, 48_000),
        "a stereo take at the engine's rate"
    );

    // Play again: only the placed clip plays, and nothing records.
    assert_eq!(
        call(&mut session, "transport.play", json!({}))["mode"],
        "playing"
    );
    call(&mut session, "transport.stop", json!({}));
    let model = call(&mut session, "project.get", json!({}));
    assert_eq!(model["audioClips"].as_object().unwrap().len(), 1);
}

/// ALSA configuration is process-global. Keep the file PCMs isolated from
/// parallel tests and never open a real microphone or speaker.
#[test]
fn stopped_monitor_passes_live_audio_without_moving_the_playhead() {
    use std::time::{Duration, Instant};

    if std::env::var_os("XYN_MONITOR_CHILD").is_none() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::write(
            root.join("alsa.conf"),
            r#"pcm.null { type null }
               pcm.source { type file slave.pcm "null" file "/dev/null" infile "in.raw" format "raw" }
               pcm.sink { type file slave.pcm "null" file "out.raw" format "raw" }
            "#,
        ).unwrap();
        let tone: Vec<u8> = (0..48000)
            .flat_map(|i| {
                let sample = ((i as f32 * 0.1).sin() * 200_000_000.0) as i32;
                sample.to_le_bytes().repeat(2)
            })
            .collect();
        std::fs::write(root.join("in.raw"), tone.repeat(10)).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .current_dir(root)
            .env("ALSA_CONFIG_PATH", root.join("alsa.conf"))
            .env("XYN_MONITOR_CHILD", "1")
            .args([
                "--exact",
                "stopped_monitor_passes_live_audio_without_moving_the_playhead",
            ])
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let root = std::env::current_dir().unwrap();
    let device = DeviceConfig {
        device: "sink".into(),
        input_device: Some("source".into()),
        ..DeviceConfig::default()
    };
    let mut engine = MaolanEngine::start(device, &root.join("engine"), &root).unwrap();
    engine
        .apply(&command(
            "track.create",
            json!({"trackId": A, "name":"Mic"}),
        ))
        .unwrap();
    engine.transport(TransportCommand::Seek(960)).unwrap();
    let monitor = |mode: &str| command("track.set", json!({"trackId": A, "inputMonitor":mode}));
    engine.apply(&monitor("on")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let data = std::fs::read("out.raw").unwrap();
        if data
            .as_chunks::<4>()
            .0
            .iter()
            .any(|s| i32::from_le_bytes(*s).unsigned_abs() > 1_000_000)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no monitored signal while stopped"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let stop = engine.transport(TransportCommand::Stop).unwrap();
    assert_eq!(
        (stop.mode, stop.position_ticks),
        (TransportMode::Stopped, 960)
    );
    engine.apply(&monitor("off")).unwrap();
    assert!(engine.failure().is_none());
}
