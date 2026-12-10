//! The adapter behind a real `xyn_control::Session`, with the in-memory engine. After every
//! step the engine must hold exactly what the session's model says (`agrees`), whether the
//! step succeeded, was refused, or failed part-way.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use xyn_control::{EngineControl, Session, storage::RootedProjectStore};
use xyn_protocol::{ErrorCode, Response, Status, TempoMap, tool_request};

use crate::{
    adapter::Adapter,
    backend::{BackendError, ClipKind, MASTER_OUTPUT},
    fake::{Fake, FakeTrack, Shared},
    state::{DEFAULT_MASTER_ID, EngineMix, TrackKind, TrackState},
};

const A: &str = "00000000-0000-4000-8000-00000000000a";
const B: &str = "00000000-0000-4000-8000-00000000000b";
const CLIP: &str = "00000000-0000-4000-8000-0000000000c1";
const LEFT: &str = "00000000-0000-4000-8000-0000000000c2";
const RIGHT: &str = "00000000-0000-4000-8000-0000000000c3";

pub(crate) fn scratch() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "xyn-engine-maolan-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A mono 1 kHz tone; returns its SHA-256.
fn write_tone(path: &Path, rate: u32, frames: u32) -> String {
    write_sine(path, rate, frames, 1000.0)
}

fn write_sine(path: &Path, rate: u32, frames: u32, hz: f32) -> String {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut wav = hound::WavWriter::create(path, spec).unwrap();
    for n in 0..frames {
        let phase = std::f32::consts::TAU * hz * n as f32 / rate as f32;
        wav.write_sample(0.125 * phase.sin()).unwrap();
    }
    wav.finalize().unwrap();
    format!("{:x}", Sha256::digest(std::fs::read(path).unwrap()))
}

/// Clip ID, source path, start, offset, length.
type HeldClip = (String, String, u64, u64, u64);

struct Rig {
    session: Session<Adapter<Shared>>,
    fake: Shared,
    root: PathBuf,
    next: u64,
}

impl Rig {
    fn new() -> Self {
        Self::at(scratch())
    }

    /// A rig whose project store lives at `root`, which may be a symbolic link.
    fn at(root: PathBuf) -> Self {
        let fake: Shared = Rc::new(RefCell::new(Fake::default()));
        let session = Session::new(Adapter::new(fake.clone(), &root))
            .with_project_store(RootedProjectStore::new(&root).unwrap());
        Self {
            session,
            fake,
            root,
            next: 0,
        }
    }

    fn call(&mut self, command: &str, args: Value) -> Response {
        self.next += 1;
        let mut request = tool_request(format!("r{}", self.next), command.into(), args, None);
        if command == "project.transaction" {
            request.transaction_id = Some(format!("t{}", self.next));
        }
        self.session.dispatch(request)
    }

    fn ok(&mut self, command: &str, args: Value) -> Value {
        let response = self.call(command, args);
        assert_eq!(
            response.status,
            Status::Applied,
            "{command}: {:?}",
            response.error
        );
        self.agrees();
        response.result.unwrap_or(Value::Null)
    }

    fn refused(&mut self, command: &str, args: Value) -> xyn_protocol::Error {
        let response = self.call(command, args);
        assert_eq!(response.status, Status::Failed, "{command} should fail");
        self.agrees();
        response.error.expect("error")
    }

    /// Small projects come back whole, not paged.
    fn model(&mut self) -> Value {
        let model = self.ok_quiet("project.get", json!({}));
        assert!(
            model.get("projectChunks").is_none(),
            "test projects fit one message"
        );
        model
    }

    fn ok_quiet(&mut self, command: &str, args: Value) -> Value {
        let response = self.call(command, args);
        assert_eq!(
            response.status,
            Status::Applied,
            "{command}: {:?}",
            response.error
        );
        response.result.unwrap_or(Value::Null)
    }

    fn calls(&self) -> Vec<String> {
        self.fake.borrow_mut().take_calls()
    }

    /// The engine holds exactly the model's audible state.
    fn agrees(&mut self) {
        let model = self.model();
        let mut tracks = BTreeMap::new();
        let mut master = None;
        let any_solo = model["tracks"]
            .as_object()
            .unwrap()
            .values()
            .any(|track| track["solo"] == true);
        let devices: BTreeSet<String> = self.fake.borrow().midi_devices.iter().cloned().collect();
        for (id, track) in model["tracks"].as_object().unwrap() {
            let flag = |field| track[field].as_bool().unwrap_or(false);
            let kind = match track["kind"].as_str().unwrap() {
                "master" => TrackKind::Master,
                "instrument" => TrackKind::Instrument,
                _ => TrackKind::Audio,
            };
            let logical = TrackState {
                gain_db: track["gainDb"].as_f64().unwrap() as f32,
                pan: (kind != TrackKind::Master).then(|| track["pan"].as_f64().unwrap() as f32),
                muted: flag("muted"),
                solo: flag("solo"),
                solo_safe: flag("soloSafe"),
                ..TrackState::new(kind)
            };
            let mix = EngineMix::of(&logical);
            let instrument_track = track["kind"] == "instrument";
            let state = FakeTrack {
                level: mix.level_db,
                balance: mix.balance,
                phase_inverted: flag("phaseInvert"),
                swapped: flag("swapLR"),
                separation: 1.0 - (1.0 - track["stereoSeparation"].as_f64().unwrap() as f32),
                muted: logical.effectively_muted(any_solo),
                armed: track["armed"].as_bool().unwrap(),
                monitoring: match track["inputMonitor"].as_str().unwrap_or("off") {
                    "on" => true,
                    "auto" => track["armed"].as_bool().unwrap(),
                    _ => false,
                },
                clips: Vec::new(),
                instrument_track,
                instrument: None,
                midi_monitoring: instrument_track && track["armed"].as_bool().unwrap(),
                midi_from: if instrument_track && track["armed"].as_bool().unwrap() {
                    devices.clone()
                } else {
                    BTreeSet::new()
                },
            };
            match track["kind"].as_str().unwrap() {
                "master" => master = Some(state),
                "audio" | "instrument" => {
                    tracks.insert(format!("xyn-{id}"), state);
                }
                kind => panic!("unexpected {kind} track"),
            }
        }
        let pattern_mode = model["playMode"]["mode"] == "pattern";
        let mut clips: BTreeMap<String, Vec<HeldClip>> = BTreeMap::new();
        let playlist = if pattern_mode {
            serde_json::Map::new()
        } else {
            model["audioClips"].as_object().unwrap().clone()
        };
        for (id, clip) in &playlist {
            let asset = &model["assets"][clip["assetSha256"].as_str().unwrap()];
            let bundle = model["projectPath"]
                .as_str()
                .map(|name| self.root.join(name))
                .filter(|dir| dir.is_dir() && asset["rootRelative"] != true);
            let source = bundle
                .as_deref()
                .unwrap_or(&self.root)
                .join(asset["path"].as_str().unwrap());
            clips
                .entry(format!("xyn-{}", clip["trackId"].as_str().unwrap()))
                .or_default()
                .push((
                    id.clone(),
                    canonical_test_path(&source),
                    clip["startSample"].as_u64().unwrap(),
                    clip["offsetSamples"].as_u64().unwrap(),
                    clip["lengthSamples"].as_u64().unwrap(),
                ));
        }
        let fake = self.fake.borrow();
        assert_eq!(fake.master, master.unwrap(), "master");
        let engine_tracks: BTreeMap<_, _> = fake
            .tracks
            .iter()
            .map(|(name, track)| {
                (
                    name.clone(),
                    FakeTrack {
                        clips: Vec::new(),
                        instrument: None,
                        ..track.clone()
                    },
                )
            })
            .collect();
        assert_eq!(engine_tracks, tracks, "tracks");
        assert_eq!(
            fake.routed.iter().collect::<Vec<_>>(),
            fake.tracks.keys().collect::<Vec<_>>(),
            "every track routed"
        );
        for (name, track) in &fake.tracks {
            let mut held: Vec<_> = track
                .clips
                .iter()
                .filter(|c| c.kind == ClipKind::Audio)
                .map(|c| {
                    (
                        c.clip_id.clone(),
                        canonical_test_path(&c.path),
                        c.start,
                        c.offset,
                        c.length,
                    )
                })
                .collect();
            held.sort();
            let mut wanted = clips.remove(name).unwrap_or_default();
            wanted.sort();
            assert_eq!(held, wanted, "clips on {name}");
        }
        assert!(clips.is_empty(), "clips on missing tracks: {clips:?}");

        // Each instrument holds the model's sound, as the plug-in's own state document.
        for (id, track) in model["tracks"].as_object().unwrap() {
            let Some(held) = fake.tracks.get(&format!("xyn-{id}")) else {
                continue;
            };
            let state: Option<Value> = held
                .instrument
                .as_ref()
                .map(|bytes| serde_json::from_slice(bytes).unwrap());
            let wanted = track.get("sampler").filter(|value| !value.is_null());
            assert_eq!(state.is_some(), wanted.is_some(), "instrument on {id}");
            if let (Some(state), Some(wanted)) = (state, wanted) {
                let zones = state["zones"].as_array().unwrap();
                assert_eq!(zones.len(), wanted["zones"].as_array().unwrap().len());
                for (zone, model_zone) in zones.iter().zip(wanted["zones"].as_array().unwrap()) {
                    let mut without_path = zone.clone();
                    let path = without_path
                        .as_object_mut()
                        .unwrap()
                        .remove("asset")
                        .unwrap();
                    assert_eq!(&without_path, model_zone, "zone on {id}");
                    let path = Path::new(path.as_str().unwrap());
                    assert!(path.is_absolute() && path.is_file(), "{}", path.display());
                }
            }
        }

        // Pattern clips sit at their tick's sample, with a MIDI file the engine can read.
        let tempo: TempoMap = serde_json::from_value(model["tempoMap"].clone()).unwrap();
        let sample = |tick: u32| tempo.tick_to_sample(tick, 48_000).unwrap();
        let mut wanted: BTreeMap<String, Vec<(String, u64, u64)>> = BTreeMap::new();
        // Pattern mode: the one pattern from tick 0 on its track, looped over its length.
        let placed = if pattern_mode {
            let mode = &model["playMode"];
            let preview = json!({"patterns": model["patterns"], "clips": {"pattern-mode":
                {"trackId": mode["trackId"], "patternId": mode["patternId"], "startTick": 0}}});
            xyn_control::placed_patterns(&preview).unwrap()
        } else {
            xyn_control::placed_patterns(&model).unwrap()
        };
        for pattern in placed.clone() {
            let start = sample(pattern.start_tick);
            let end = sample(pattern.start_tick + pattern.length_ticks);
            wanted
                .entry(format!("xyn-{}", pattern.track_id))
                .or_default()
                .push((pattern.clip_id, start, end - start));
        }
        for (name, track) in &fake.tracks {
            let mut held: Vec<_> = track
                .clips
                .iter()
                .filter(|c| c.kind == ClipKind::Midi)
                .map(|c| {
                    assert_eq!(c.offset, 0);
                    xyn_midi_file::read(&std::fs::read(&c.path).unwrap()).unwrap();
                    (c.clip_id.clone(), c.start, c.length)
                })
                .collect();
            held.sort();
            let mut want = wanted.remove(name).unwrap_or_default();
            want.sort();
            assert_eq!(held, want, "pattern clips on {name}");
        }
        assert!(wanted.is_empty(), "pattern clips on missing tracks");

        let looped = if pattern_mode {
            placed
                .first()
                .map(|pattern| (0, sample(pattern.length_ticks)))
        } else {
            model
                .get("loop")
                .filter(|region| region["enabled"] == true)
                .map(|region| {
                    let tick = |key: &str| region[key].as_u64().unwrap() as u32;
                    (sample(tick("startTick")), sample(tick("endTick")))
                })
        };
        assert_eq!(fake.loop_range, looped, "loop");
    }

    fn tone(&mut self, name: &str, rate: u32, frames: u32) -> String {
        let sha = write_tone(&self.root.join(name), rate, frames);
        self.ok(
            "asset.register",
            json!({"sha256": sha, "path": name, "sampleRate": rate, "frames": frames}),
        );
        sha
    }
}

fn canonical_test_path(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_owned())
        .display()
        .to_string()
}

fn audio_level(gain_db: f32) -> f32 {
    EngineMix::of(&TrackState {
        gain_db,
        ..TrackState::new(TrackKind::Audio)
    })
    .level_db
}

fn create(id: &str) -> Value {
    json!({"trackId": id, "name": "Track"})
}

#[test]
fn master_id_matches_the_session_default() {
    let mut rig = Rig::new();
    assert_eq!(rig.model()["tracks"][DEFAULT_MASTER_ID]["kind"], "master");
}

#[test]
fn track_edits_reach_the_engine_once() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    assert_eq!(
        rig.calls(),
        [
            format!("add_track xyn-{A}"),
            format!("route xyn-{A}"),
            format!("level xyn-{A} {}", audio_level(0.0)),
        ]
    );
    rig.ok("track.set", json!({"trackId": A, "gainDb": -6.0}));
    rig.ok("track.set", json!({"trackId": A, "muted": true}));
    rig.calls();
    // Mute is a toggle in Maolan: setting it again must not flip it back.
    rig.ok("track.set", json!({"trackId": A, "muted": true}));
    assert!(rig.calls().is_empty());
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.ok("track.remove", json!({"trackId": A}));
    assert!(rig.fake.borrow().tracks.is_empty());
}

#[test]
fn master_maps_to_the_hardware_output() {
    let mut rig = Rig::new();
    rig.ok(
        "track.set",
        json!({"trackId": DEFAULT_MASTER_ID, "gainDb": -3.0, "muted": true}),
    );
    assert_eq!(
        rig.calls(),
        [
            format!("level {MASTER_OUTPUT} -3"),
            format!("mute {MASTER_OUTPUT}")
        ]
    );
}

#[test]
fn audio_clips_place_trim_and_split() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    let sha = rig.tone("tone.wav", 48_000, 4_800);
    rig.ok(
        "audioClip.place",
        json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 480,
               "offsetSamples": 0, "lengthSamples": 4_800}),
    );
    rig.calls();
    rig.ok(
        "audioClip.trim",
        json!({"clipId": CLIP, "offsetSamples": 100, "lengthSamples": 1_000, "startSample": null}),
    );
    assert_eq!(
        rig.calls(),
        [
            format!("remove_clip xyn-{A} 0"),
            format!("add_clip xyn-{A} {CLIP}")
        ]
    );
    rig.ok(
        "audioClip.split",
        json!({"clipId": CLIP, "atSample": 400, "leftClipId": LEFT, "rightClipId": RIGHT}),
    );
    let held = rig.fake.borrow().tracks[&format!("xyn-{A}")].clips.clone();
    let right = held.iter().find(|c| c.clip_id == RIGHT).unwrap();
    assert_eq!((right.start, right.offset, right.length), (880, 500, 600));
    // Removing a clip that is not last in the engine's list uses its real index.
    rig.ok("project.undo", json!({}));
    rig.ok("project.undo", json!({}));
    rig.ok("project.redo", json!({}));
    rig.ok("project.redo", json!({}));
}

#[test]
fn sources_at_another_rate_are_refused_untouched() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    let sha = rig.tone("cd.wav", 44_100, 4_410);
    rig.calls();
    let err = rig.refused(
        "audioClip.place",
        json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 0,
               "offsetSamples": 0, "lengthSamples": 4_410}),
    );
    assert_eq!(err.code, ErrorCode::Unsupported);
    assert!(err.message.contains("44100 Hz"), "{}", err.message);
    assert!(rig.calls().is_empty());
}

#[test]
fn unsupported_edits_change_nothing() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    rig.calls();
    for (command, args) in [
        (
            "fx.add",
            json!({"trackId": A, "instanceId": B, "pluginId": "lv2:x"}),
        ),
        ("bus.create", json!({"trackId": B, "name": "Bus"})),
        (
            "track.create",
            json!({"trackId": B, "name": "Keys", "kind": "instrument", "pluginId": "clap:other"}),
        ),
    ] {
        let err = rig.refused(command, args);
        assert!(
            matches!(err.code, ErrorCode::Unsupported | ErrorCode::NotFound),
            "{command}: {err:?}"
        );
    }
    assert!(rig.calls().is_empty());
}

#[test]
fn inaudible_edits_send_nothing() {
    let mut rig = Rig::new();
    rig.ok(
        "pattern.create",
        json!({"patternId": B, "name": "Beat", "lengthSteps": 16}),
    );
    rig.ok("scene.create", json!({"sceneId": A, "name": "Verse"}));
    assert!(rig.calls().is_empty());
}

#[test]
fn a_transaction_is_validated_before_the_engine_is_touched() {
    let mut rig = Rig::new();
    let err = rig.refused(
        "project.transaction",
        json!({"commands": [
            {"command": "track.create", "args": create(A)},
            {"command": "bus.create", "args": {"trackId": B, "name": "Bus"}},
        ]}),
    );
    assert_eq!(err.code, ErrorCode::Unsupported, "{}", err.message);
    assert!(err.message.starts_with("command[1]"), "{}", err.message);
    assert!(rig.calls().is_empty());
}

#[test]
fn a_refusal_part_way_rolls_the_engine_back() {
    let mut rig = Rig::new();
    rig.fake.borrow_mut().fail_on(
        &format!("route xyn-{B}"),
        BackendError::Rejected("no port".into()),
    );
    let err = rig.refused(
        "project.transaction",
        json!({"commands": [
            {"command": "track.create", "args": create(A)},
            {"command": "track.create", "args": create(B)},
        ]}),
    );
    assert_eq!(err.code, ErrorCode::LoadFailed, "{}", err.message);
    assert!(rig.fake.borrow().tracks.is_empty());
    // And the adapter is still usable.
    rig.ok("track.create", create(B));
}

/// A track with a clip on it, for the recovery tests.
fn tone_track(rig: &mut Rig) {
    rig.ok("track.create", create(A));
    let sha = rig.tone("tone.wav", 48_000, 4_800);
    rig.ok(
        "audioClip.place",
        json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 0,
               "offsetSamples": 0, "lengthSamples": 4_800}),
    );
    rig.ok("track.set", json!({"trackId": A, "gainDb": -6.0}));
}

#[test]
fn a_timeout_moves_the_project_to_a_fresh_engine() {
    let mut rig = Rig::new();
    tone_track(&mut rig);
    rig.ok("transport.seek", json!({"tick": 960}));
    rig.ok("transport.setTempo", json!({"bpm": 90.0}));
    rig.calls();
    rig.fake
        .borrow_mut()
        .fail_on("level", BackendError::Timeout("level"));

    // The edit is refused, and the fresh engine holds the project as it was before it.
    let err = rig.refused("track.set", json!({"trackId": A, "gainDb": -3.0}));
    assert_eq!(err.code, ErrorCode::RtBusy);
    assert!(err.message.contains("fresh engine"), "{}", err.message);
    let sample = TempoMap::default().tick_to_sample(960, 48_000).unwrap();
    assert_eq!(
        rig.calls(),
        [
            format!(
                "level xyn-{A} {} -> engine did not answer in time (level)",
                audio_level(-3.0)
            ),
            "restart".into(),
            format!("add_track xyn-{A}"),
            format!("route xyn-{A}"),
            format!("level xyn-{A} {}", audio_level(-6.0)),
            format!("add_clip xyn-{A} {CLIP}"),
            "tempo 90".into(),
            format!("seek {sample}"),
        ]
    );
    {
        let fake = rig.fake.borrow();
        assert_eq!(
            (fake.restarts, fake.position, fake.tempo),
            (1, sample, 90.0)
        );
    }

    // Work goes on without reopening the project.
    rig.ok("track.set", json!({"trackId": A, "gainDb": -3.0}));
    assert_eq!(rig.ok("transport.play", json!({}))["mode"], "playing");
}

#[test]
fn a_stop_stuck_behind_a_dead_device_stops_on_a_fresh_engine() {
    let mut rig = Rig::new();
    tone_track(&mut rig);
    rig.ok("transport.play", json!({}));
    // Between two ticks: the fresh engine resumes at the sample, the API says the tick.
    let sample = TempoMap::default().tick_to_sample(1_920, 48_000).unwrap() + 7;
    rig.fake
        .borrow_mut()
        .fail_on("stop", BackendError::Stalled { sample });
    rig.calls();

    let state = rig.ok("transport.stop", json!({}));
    assert_eq!(
        (state["mode"].clone(), state["positionTicks"].clone()),
        ("stopped".into(), 1_920.into())
    );
    let calls = rig.calls();
    assert_eq!(
        calls[..2],
        ["stop -> the audio device stopped taking audio", "restart"]
    );
    assert_eq!(calls.last().unwrap(), &format!("seek {sample}"));
    {
        let fake = rig.fake.borrow();
        assert_eq!(
            (fake.restarts, fake.playing, fake.position),
            (1, false, sample)
        );
    }
    assert_eq!(rig.ok("transport.play", json!({}))["mode"], "playing");
    assert_eq!(rig.ok("transport.stop", json!({}))["positionTicks"], 1_920);
}

#[test]
fn a_failed_recovery_stops_work_until_a_restore_restarts_the_engine() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    rig.ok("transport.play", json!({}));
    {
        let mut fake = rig.fake.borrow_mut();
        fake.fail_on("stop", BackendError::Stalled { sample: 0 });
        fake.fail_on("restart", BackendError::Timeout("session path"));
    }
    let err = rig.call("transport.stop", json!({})).error.unwrap();
    assert_eq!(err.code, ErrorCode::RtBusy, "{}", err.message);
    for (command, args) in [
        ("track.set", json!({"trackId": A, "gainDb": -3.0})),
        ("transport.play", json!({})),
    ] {
        let err = rig.call(command, args).error.unwrap();
        assert_eq!(err.code, ErrorCode::IoError, "{command}");
        assert!(
            err.message.contains("reopen the project"),
            "{}",
            err.message
        );
    }
    rig.ok("project.undo", json!({}));
    assert_eq!(rig.fake.borrow().restarts, 1);
    rig.ok("track.create", create(B));
}

#[test]
fn undo_redo_and_new_project_restore_the_engine() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    rig.ok(
        "track.set",
        json!({"trackId": A, "gainDb": -6.0, "muted": true}),
    );
    let sha = rig.tone("tone.wav", 48_000, 4_800);
    rig.ok(
        "audioClip.place",
        json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 0,
               "offsetSamples": 0, "lengthSamples": 4_800}),
    );
    for _ in 0..4 {
        rig.ok("project.undo", json!({}));
    }
    for _ in 0..4 {
        rig.ok("project.redo", json!({}));
    }
    rig.ok("project.new", json!({}));
    assert!(rig.fake.borrow().tracks.is_empty());
}

#[test]
fn transport_seeks_in_samples() {
    let mut rig = Rig::new();
    let state = rig.ok("transport.seek", json!({"tick": 960}));
    let sample = TempoMap::default().tick_to_sample(960, 48_000).unwrap();
    assert_eq!(rig.calls(), [format!("seek {sample}")]);
    assert_eq!(state["positionTicks"], 960);
    assert_eq!(rig.ok("transport.play", json!({}))["mode"], "playing");
    let state = rig.ok("transport.stop", json!({}));
    assert_eq!(
        (state["mode"].clone(), state["positionTicks"].clone()),
        ("stopped".into(), 960.into())
    );
    assert_eq!(
        rig.ok("transport.setTempo", json!({"bpm": 90.0}))["bpm"],
        90.0
    );
}

/// A rig whose fake engine writes takes into its own directory, outside the project root, as
/// Maolan writes into its session directory.
fn recording_rig() -> Rig {
    let rig = Rig::new();
    rig.fake.borrow_mut().session_dir = Some(scratch());
    rig
}

fn audio_clips(rig: &mut Rig) -> Vec<(String, Value)> {
    rig.model()["audioClips"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, clip)| (id.clone(), clip.clone()))
        .collect()
}

#[test]
fn a_recorded_take_becomes_an_undoable_clip_on_its_track() {
    let mut rig = recording_rig();
    rig.ok("track.create", create(A));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.ok("transport.seek", json!({"tick": 960}));
    let start = TempoMap::default().tick_to_sample(960, 48_000).unwrap();
    rig.calls();

    assert_eq!(rig.ok("transport.record", json!({}))["mode"], "recording");
    assert_eq!(rig.calls(), ["record true", "play"]);
    // Play while recording keeps recording.
    assert_eq!(rig.ok("transport.play", json!({}))["mode"], "recording");
    assert!(rig.calls().is_empty());

    let state = rig.ok("transport.stop", json!({}));
    assert_eq!(state["mode"], "stopped");
    assert!(state.get("takeWarnings").is_none(), "{state}");
    let calls = rig.calls();
    assert_eq!(
        calls[..2],
        [
            "stop recording".to_owned(),
            format!("remove_clip xyn-{A} 0")
        ]
    );
    assert!(
        calls[2].starts_with(&format!("add_clip xyn-{A} ")),
        "{calls:?}"
    );

    // `agrees` (in `ok`) checked that the engine holds exactly this clip, from the moved file.
    let clips = audio_clips(&mut rig);
    assert_eq!(clips.len(), 1);
    let clip = &clips[0].1;
    assert_eq!(clip["trackId"], A);
    assert_eq!(clip["startSample"], start);
    assert_eq!(clip["lengthSamples"], 4_800);
    let model = rig.model();
    let asset = &model["assets"][clip["assetSha256"].as_str().unwrap()];
    let path = asset["path"].as_str().unwrap();
    assert!(path.starts_with("takes/"), "{path}");
    assert!(rig.root.join(path).is_file());
    let engine_dir = rig.fake.borrow().session_dir.clone().unwrap();
    assert_eq!(
        std::fs::read_dir(engine_dir.join("audio")).unwrap().count(),
        0,
        "the take moved out of the engine's directory"
    );

    // One undo takes the take off the track; redo puts it back. The file stays.
    rig.ok("project.undo", json!({}));
    assert!(audio_clips(&mut rig).is_empty());
    rig.ok("project.redo", json!({}));
    assert_eq!(audio_clips(&mut rig).len(), 1);
    assert!(rig.root.join(path).is_file());

    // The next play only plays: record-enable went off with the stop.
    assert_eq!(rig.ok("transport.play", json!({}))["mode"], "playing");
    assert!(!rig.fake.borrow().record_enabled);
}

#[test]
fn every_armed_track_records_its_own_take() {
    let mut rig = recording_rig();
    rig.ok("track.create", create(A));
    rig.ok("track.create", create(B));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.ok("track.set", json!({"trackId": B, "arm": true}));
    rig.ok("transport.record", json!({}));
    rig.ok("transport.stop", json!({}));
    let mut tracks: Vec<_> = audio_clips(&mut rig)
        .iter()
        .map(|(_, clip)| clip["trackId"].as_str().unwrap().to_owned())
        .collect();
    tracks.sort();
    assert_eq!(tracks, [A, B]);

    // A second pass records again from where the first stopped, under new names.
    rig.ok("transport.record", json!({}));
    rig.ok("transport.stop", json!({}));
    let clips = audio_clips(&mut rig);
    assert_eq!(clips.len(), 4);
    let model = rig.model();
    let paths: std::collections::BTreeSet<_> = model["assets"]
        .as_object()
        .unwrap()
        .values()
        .map(|asset| asset["path"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(paths.len(), 4, "{paths:?}");
}

#[test]
fn recording_while_playing_punches_in_without_restarting_the_transport() {
    let mut rig = recording_rig();
    rig.ok("track.create", create(A));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.ok("transport.play", json!({}));
    rig.calls();
    assert_eq!(rig.ok("transport.record", json!({}))["mode"], "recording");
    assert_eq!(rig.calls(), ["record true"]);
    rig.ok("transport.stop", json!({}));
    assert_eq!(audio_clips(&mut rig).len(), 1);
}

#[test]
fn a_take_the_engine_failed_to_write_is_not_placed() {
    let mut rig = recording_rig();
    rig.ok("track.create", create(A));
    rig.ok("track.create", create(B));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.ok("track.set", json!({"trackId": B, "arm": true}));
    rig.fake.borrow_mut().fail_take = Some(format!("xyn-{A}"));
    rig.ok("transport.record", json!({}));
    let state = rig.ok("transport.stop", json!({}));
    assert_eq!(state["mode"], "stopped");
    let clips = audio_clips(&mut rig);
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].1["trackId"], B);
}

#[test]
fn recording_without_an_input_is_refused_with_the_reason() {
    let mut rig = recording_rig();
    rig.fake.borrow_mut().input_available = false;
    rig.ok("track.create", create(A));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.calls();
    let err = rig.refused("transport.record", json!({}));
    assert_eq!(err.code, ErrorCode::Unsupported);
    assert!(err.message.contains("no audio input"), "{}", err.message);
    assert!(rig.calls().is_empty());
    assert!(!rig.fake.borrow().playing);
}

#[test]
fn a_refused_play_leaves_record_enable_off() {
    let mut rig = recording_rig();
    rig.ok("track.create", create(A));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.fake
        .borrow_mut()
        .fail_on("play", BackendError::Rejected("no".into()));
    rig.refused("transport.record", json!({}));
    assert!(!rig.fake.borrow().record_enabled);
    assert_eq!(rig.ok("transport.play", json!({}))["mode"], "playing");
}

#[test]
fn input_monitor_plays_the_input_always_never_or_while_armed() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    rig.calls();
    rig.ok("track.set", json!({"trackId": A, "inputMonitor": "on"}));
    // Hearing the input asks for it: a fresh engine opens it, holding the track.
    assert_eq!(
        rig.calls(),
        [
            "restart".to_owned(),
            format!("add_track xyn-{A}"),
            format!("route xyn-{A}"),
            format!("level xyn-{A} {}", audio_level(0.0)),
            format!("monitor xyn-{A}")
        ]
    );
    assert!(rig.fake.borrow().capture);
    // Auto: heard while armed only. `agrees` checks the engine after each step.
    rig.ok("track.set", json!({"trackId": A, "inputMonitor": "auto"}));
    assert_eq!(rig.calls(), [format!("monitor xyn-{A}")]);
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    assert_eq!(
        rig.calls(),
        [format!("arm xyn-{A}"), format!("monitor xyn-{A}")]
    );
    rig.ok("track.set", json!({"trackId": A, "inputMonitor": "on"}));
    assert!(rig.calls().is_empty(), "still heard");
    rig.ok("track.set", json!({"trackId": A, "inputMonitor": "off"}));
    assert_eq!(rig.calls(), [format!("monitor xyn-{A}")]);
    // Undo restores the engine's monitoring with the model.
    rig.ok("project.undo", json!({}));
    assert!(rig.fake.borrow().tracks[&format!("xyn-{A}")].monitoring);
    let err = rig.refused(
        "track.set",
        json!({"trackId": DEFAULT_MASTER_ID, "inputMonitor": "on"}),
    );
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

/// Snapshots straight into the adapter: refusals leave the engine untouched.
#[test]
fn restore_refuses_projects_it_cannot_play() {
    let root = scratch();
    let fake: Shared = Rc::new(RefCell::new(Fake::default()));
    let mut adapter = Adapter::new(fake.clone(), &root);
    let master = json!({"kind": "master", "name": "Master", "armed": false, "gainDb": 0.0,
                        "effects": {}, "effectChain": []});
    let base = json!({"tracks": {DEFAULT_MASTER_ID: master.clone()}, "assets": {},
                      "audioClips": {}, "tempoMap": TempoMap::default()});
    adapter.restore_project(&base).unwrap();
    let audio = |extra: Value| {
        let mut track = json!({"kind": "audio", "name": "A", "armed": false, "gainDb": -1.0,
                               "effects": {}, "effectChain": []});
        track
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        track
    };
    let mut cases = Vec::new();
    let mut with = |key: &str, value: Value| {
        let mut snapshot = base.clone();
        snapshot[key] = value;
        cases.push(snapshot);
    };
    let mut other_instrument = audio(json!({"pluginId": "clap:other"}));
    other_instrument["kind"] = json!("instrument");
    with(
        "tracks",
        json!({DEFAULT_MASTER_ID: master.clone(), A: other_instrument}),
    );
    with("sends", json!({A: {}}));
    with("somethingNew", json!([1]));
    with(
        "tracks",
        json!({DEFAULT_MASTER_ID: master.clone(), A: audio(json!({"mainOutput": "another bus"}))}),
    );
    with(
        "tracks",
        json!({DEFAULT_MASTER_ID: master.clone(), A: audio(json!({"effects": {B: {}}}))}),
    );
    // An explicit master pan, even centred, turns on the pan law in exports; Maolan has none.
    let mut centred_master = master.clone();
    centred_master["pan"] = json!(0.0);
    with("tracks", json!({DEFAULT_MASTER_ID: centred_master}));
    // An asset not marked root-relative, missing under the root: inside a bundle.
    cases.push(snapshot_with_clip(
        DEFAULT_MASTER_ID,
        A,
        "ab",
        json!({"path": "assets/ab", "rootRelative": false, "sampleRate": 48000, "frames": 480}),
    ));
    fake.borrow_mut().take_calls();
    for snapshot in cases {
        let err = adapter.restore_project(&snapshot).unwrap_err();
        assert_eq!(err.code, ErrorCode::Unsupported, "{snapshot}: {err:?}");
    }
    assert!(fake.borrow_mut().take_calls().is_empty());
    // Empty or null values of unknown fields are not audible.
    let mut snapshot = base.clone();
    snapshot["tracks"][A] = audio(json!({"colour": null}));
    adapter.restore_project(&snapshot).unwrap();
    assert_eq!(
        fake.borrow().tracks[&format!("xyn-{A}")].level,
        audio_level(-1.0)
    );
    assert_eq!(adapter.live_mirror().tracks.len(), 2);
}

fn master_track() -> Value {
    json!({"kind": "master", "name": "Master", "armed": false, "gainDb": 0.0,
           "effects": {}, "effectChain": []})
}

/// A snapshot with `master` and one audio track `audio` holding one 480-sample clip of `asset`.
fn snapshot_with_clip(master: &str, audio: &str, sha: &str, asset: Value) -> Value {
    json!({
        "tracks": {
            master: master_track(),
            audio: {"kind": "audio", "name": "A", "armed": false, "gainDb": 0.0,
                    "effects": {}, "effectChain": []},
        },
        "assets": {sha: asset},
        "audioClips": {CLIP: {"trackId": audio, "assetSha256": sha, "startSample": 0,
                              "offsetSamples": 0, "lengthSamples": 480}},
        "tempoMap": TempoMap::default(),
    })
}

#[test]
fn a_project_switch_removes_a_track_that_reuses_the_master_id() {
    let root = scratch();
    let sha = write_tone(&root.join("tone.wav"), 48_000, 480);
    let fake: Shared = Rc::new(RefCell::new(Fake::default()));
    let mut adapter = Adapter::new(fake.clone(), &root);
    // A migrated older project: its audio track kept the ID that a new project gives its
    // master, and its own master got another one.
    let asset = json!({"path": "tone.wav", "rootRelative": true, "sampleRate": 48000,
                       "frames": 480});
    let old = snapshot_with_clip(B, DEFAULT_MASTER_ID, &sha, asset);
    let new = json!({"tracks": {DEFAULT_MASTER_ID: master_track()}, "assets": {},
                     "audioClips": {}, "tempoMap": TempoMap::default()});
    let track = format!("xyn-{DEFAULT_MASTER_ID}");
    for _ in 0..2 {
        adapter.restore_project(&old).unwrap();
        assert_eq!(fake.borrow().tracks[&track].clips.len(), 1);
        assert_eq!(fake.borrow().routed.iter().collect::<Vec<_>>(), [&track]);
        adapter.restore_project(&new).unwrap();
        assert!(
            fake.borrow().tracks.is_empty(),
            "{:?}",
            fake.borrow().tracks
        );
        assert!(fake.borrow().routed.is_empty());
        assert_eq!(adapter.live_mirror().tracks.len(), 1);
    }
}

#[test]
fn only_wav_sources_maolan_seeks_exactly_are_placed() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    let register = |rig: &mut Rig, name: &str, bytes: &[u8], frames: u64| {
        std::fs::write(rig.root.join(name), bytes).unwrap();
        let sha = format!("{:x}", Sha256::digest(bytes));
        rig.ok(
            "asset.register",
            json!({"sha256": sha, "path": name, "sampleRate": 48000, "frames": frames}),
        );
        sha
    };
    let place = |sha: &str| {
        json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 0,
               "offsetSamples": 100, "lengthSamples": 100})
    };
    let tone = scratch().join("tone.wav");
    write_tone(&tone, 48_000, 1_000);
    let tone = std::fs::read(tone).unwrap();
    rig.calls();

    // Maolan decodes anything else from the top of the file, whatever the clip's offset.
    let flac = register(&mut rig, "song.flac", b"fLaC, not really", 1_000);
    let err = rig.refused("audioClip.place", place(&flac));
    assert_eq!(err.code, ErrorCode::Unsupported, "{err:?}");
    assert!(err.message.contains(".wav"), "{}", err.message);
    // Maolan accepts a file it cannot decode, then plays silence.
    let damaged = register(&mut rig, "damaged.wav", b"RIFF\x04\0\0\0WAVEjunk", 1_000);
    let err = rig.refused("audioClip.place", place(&damaged));
    assert_eq!(err.code, ErrorCode::LoadFailed, "{err:?}");
    let cut = register(&mut rig, "cut.wav", &tone[..tone.len() / 2], 1_000);
    let err = rig.refused("audioClip.place", place(&cut));
    assert_eq!(err.code, ErrorCode::LoadFailed, "{err:?}");
    assert!(err.message.contains("truncated"), "{}", err.message);
    // The model's bounds must be the file's.
    let mislabelled = register(&mut rig, "long.wav", &tone, 2_000);
    let err = rig.refused("audioClip.place", place(&mislabelled));
    assert_eq!(err.code, ErrorCode::InvalidArgument, "{err:?}");
    assert!(err.message.contains("1000 frames"), "{}", err.message);
    assert!(rig.calls().is_empty());

    let good = scratch().join("good.wav");
    write_sine(&good, 48_000, 1_000, 440.0);
    let good = register(&mut rig, "good.wav", &std::fs::read(good).unwrap(), 1_000);
    rig.ok("audioClip.place", place(&good));
}

#[test]
fn a_source_replaced_at_its_path_is_not_played_as_the_original() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    let sha = rig.tone("take.wav", 48_000, 4_800);
    let take = rig.root.join("take.wav");
    let original = std::fs::read(&take).unwrap();
    rig.ok(
        "audioClip.place",
        json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 0,
               "offsetSamples": 0, "lengthSamples": 4_800}),
    );
    rig.ok("project.undo", json!({}));
    // Same name, rate and length; other bytes. Redo restores the clip from the model.
    let other = scratch().join("other.wav");
    write_sine(&other, 48_000, 4_800, 440.0);
    std::fs::rename(&other, &take).unwrap();
    rig.calls();
    let err = rig.refused("project.redo", json!({}));
    assert_eq!(err.code, ErrorCode::LoadFailed, "{err:?}");
    assert!(
        err.message.contains("changed since it was registered"),
        "{}",
        err.message
    );
    assert!(rig.calls().is_empty());
    // The registered bytes back in place play again.
    std::fs::write(&take, &original).unwrap();
    rig.ok("project.redo", json!({}));
    assert_eq!(rig.fake.borrow().tracks[&format!("xyn-{A}")].clips.len(), 1);

    // A split after the file changed is refused too, so the clip stays whole and an undo
    // would have nothing to bring back that the engine cannot load.
    write_sine(&other, 48_000, 4_800, 440.0);
    std::fs::rename(&other, &take).unwrap();
    rig.calls();
    let err = rig.refused(
        "audioClip.split",
        json!({"clipId": CLIP, "atSample": 2_400, "leftClipId": LEFT, "rightClipId": RIGHT}),
    );
    assert_eq!(err.code, ErrorCode::LoadFailed, "{err:?}");
    assert!(rig.calls().is_empty());
    assert!(rig.model()["audioClips"][CLIP].is_object());
}

#[test]
fn unscoped_sources_play_only_when_the_root_holds_their_bytes() {
    let root = scratch();
    let sha = write_tone(&root.join("tone.wav"), 48_000, 480);
    let fake: Shared = Rc::new(RefCell::new(Fake::default()));
    let mut adapter = Adapter::new(fake.clone(), &root);
    let track = format!("xyn-{A}");
    // A plain project saved before assets were scoped (schema 10): no `rootRelative`, and the
    // path is under the project store root.
    let legacy = snapshot_with_clip(
        DEFAULT_MASTER_ID,
        A,
        &sha,
        json!({"path": "tone.wav", "sampleRate": 48000, "frames": 480}),
    );
    adapter.restore_project(&legacy).unwrap();
    assert_eq!(fake.borrow().tracks[&track].clips.len(), 1);
    fake.borrow_mut().take_calls();
    // A bundle's path is relative to the bundle, which the engine interface does not name.
    for path in ["assets/tone", "tone-elsewhere.wav"] {
        let bundle = snapshot_with_clip(
            DEFAULT_MASTER_ID,
            A,
            &sha,
            json!({"path": path, "rootRelative": false, "sampleRate": 48000, "frames": 480}),
        );
        let err = adapter.restore_project(&bundle).unwrap_err();
        assert_eq!(err.code, ErrorCode::Unsupported, "{err:?}");
        assert!(err.message.contains("bundle"), "{}", err.message);
    }
    // Under the root but with other bytes: still a bundle's file, not this one.
    write_sine(&root.join("tone-elsewhere.wav"), 48_000, 480, 440.0);
    let other = snapshot_with_clip(
        DEFAULT_MASTER_ID,
        A,
        &sha,
        json!({"path": "tone-elsewhere.wav", "sampleRate": 48000, "frames": 480}),
    );
    let err = adapter.restore_project(&other).unwrap_err();
    assert!(err.message.contains("bundle"), "{}", err.message);
    assert!(fake.borrow_mut().take_calls().is_empty());
    assert_eq!(fake.borrow().tracks[&track].clips.len(), 1);
}

#[test]
fn strip_controls_the_engine_cannot_play_are_refused_before_commit() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    rig.calls();
    for (field, value) in [
        ("pan", json!(0.3)),
        ("phaseInvert", json!(true)),
        ("swapLR", json!(true)),
        ("stereoSeparation", json!(0.5)),
        ("fxOff", json!(true)),
    ] {
        let err = rig.refused(
            "track.set",
            json!({"trackId": DEFAULT_MASTER_ID, field: value}),
        );
        assert_eq!(err.code, ErrorCode::Unsupported, "{field}: {err:?}");
        assert!(err.message.contains(field), "{field}: {}", err.message);
    }
    assert!(rig.calls().is_empty());
    // Neutral values and display-only fields change nothing audible and survive a restore.
    rig.ok(
        "track.set",
        json!({"trackId": A, "pan": 0.0, "solo": false, "colour": "#d08770",
               "displayOrder": 3}),
    );
    rig.ok("project.undo", json!({}));
    rig.ok("project.redo", json!({}));
    let model = rig.model();
    assert_eq!(model["tracks"][A]["colour"], "#d08770", "{model}");
}

#[test]
fn engine_restart_recovers_a_stopped_engine() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    {
        let mut fake = rig.fake.borrow_mut();
        fake.fail_on("level", BackendError::Timeout("level"));
        fake.fail_on("restart", BackendError::Timeout("session path"));
    }
    let err = rig.call("track.set", json!({"trackId": A, "gainDb": -6.0}));
    assert_eq!(err.error.unwrap().code, ErrorCode::RtBusy);
    assert_eq!(rig.fake.borrow().restarts, 0);
    rig.ok("engine.restart", json!({}));
    assert_eq!(rig.fake.borrow().restarts, 1);
    rig.ok("track.set", json!({"trackId": A, "gainDb": -3.0}));
}

#[test]
fn a_restart_reports_the_fresh_engines_tempo() {
    let mut rig = Rig::new();
    rig.ok("transport.setTempo", json!({"bpm": 90.0}));
    rig.ok("engine.restart", json!({}));
    let played = rig.ok("transport.play", json!({}));
    assert_eq!(played["bpm"], json!(rig.fake.borrow().tempo), "{played}");
    assert_eq!(played["bpm"], json!(120.0), "{played}");
}

#[test]
fn master_pan_is_refused_even_centred() {
    let mut rig = Rig::new();
    rig.calls();
    let err = rig.refused(
        "track.set",
        json!({"trackId": DEFAULT_MASTER_ID, "pan": 0.0}),
    );
    assert_eq!(err.code, ErrorCode::Unsupported, "{err:?}");
    assert!(rig.calls().is_empty());
}

#[test]
fn no_input_opens_until_a_track_is_armed() {
    let mut rig = recording_rig();
    rig.ok("track.create", create(A));
    rig.ok("track.create", create(B));
    rig.ok("transport.play", json!({}));
    assert!(!rig.fake.borrow().capture, "no microphone at start");
    let err = rig.refused("transport.record", json!({}));
    assert!(err.message.contains("arm a track"), "{}", err.message);
    rig.calls();

    // Arming while playing: a fresh engine opens the input and keeps playing.
    let restarts = rig.fake.borrow().restarts;
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    let calls = rig.calls();
    assert_eq!(calls[..2], ["stop".to_owned(), "restart".to_owned()]);
    assert_eq!(calls.last().unwrap(), &format!("arm xyn-{A}"), "{calls:?}");
    assert!(calls.contains(&"play".to_owned()), "{calls:?}");
    assert!(rig.fake.borrow().capture && rig.fake.borrow().playing);
    assert_eq!(rig.model()["transport"]["mode"], "playing");

    // Arming another track, or again, does not restart the engine.
    rig.ok("track.set", json!({"trackId": B, "arm": true}));
    rig.ok("track.set", json!({"trackId": A, "arm": false}));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    assert_eq!(rig.fake.borrow().restarts, restarts + 1);
    rig.ok("transport.record", json!({}));
    rig.ok("transport.stop", json!({}));
    assert_eq!(audio_clips(&mut rig).len(), 2);

    // engine.restart closes the input until a track asks again: the armed tracks do.
    rig.ok("engine.restart", json!({}));
    assert!(rig.fake.borrow().capture);
    rig.ok("track.set", json!({"trackId": A, "arm": false}));
    rig.ok("track.set", json!({"trackId": B, "arm": false}));
    rig.ok("engine.restart", json!({}));
    assert!(!rig.fake.borrow().capture);
}

#[test]
fn an_input_that_refuses_is_not_tried_again_on_every_arm() {
    let mut rig = recording_rig();
    rig.fake.borrow_mut().input_available = false;
    rig.ok("track.create", create(A));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.ok("track.set", json!({"trackId": A, "arm": false}));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    assert_eq!(rig.fake.borrow().restarts, 1);
    let err = rig.refused("transport.record", json!({}));
    assert!(err.message.contains("did not open"), "{}", err.message);
}

#[test]
fn a_stall_as_the_recording_stops_says_the_take_is_lost() {
    let mut rig = recording_rig();
    rig.ok("track.create", create(A));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.ok("transport.record", json!({}));
    rig.fake
        .borrow_mut()
        .fail_on("stop recording", BackendError::Stalled { sample: 0 });
    let err = rig.refused("transport.stop", json!({}));
    assert_eq!(err.code, ErrorCode::RtBusy);
    assert!(err.message.contains("take is lost"), "{}", err.message);
    assert!(audio_clips(&mut rig).is_empty());
    // A fresh engine holds the project, stopped, and records again.
    assert_eq!(rig.ok("transport.record", json!({}))["mode"], "recording");
    rig.ok("transport.stop", json!({}));
    assert_eq!(audio_clips(&mut rig).len(), 1);
}

#[test]
fn a_recording_track_cannot_go_before_the_stop() {
    let mut rig = recording_rig();
    rig.ok("track.create", create(A));
    rig.ok("track.create", create(B));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.ok("transport.record", json!({}));
    for (command, args) in [
        ("project.new", json!({})),
        ("track.remove", json!({"trackId": A})),
        ("track.set", json!({"trackId": A, "arm": false})),
    ] {
        let err = rig.refused(command, args);
        assert_eq!(err.code, ErrorCode::Busy, "{command}");
        assert!(err.message.contains("stop recording"), "{}", err.message);
    }
    // Other edits go ahead while recording.
    rig.ok("track.set", json!({"trackId": B, "gainDb": -6.0}));
    rig.ok("transport.stop", json!({}));
    assert_eq!(audio_clips(&mut rig).len(), 1);
    rig.ok("project.new", json!({}));
}

#[cfg(unix)]
#[test]
fn a_take_reaches_a_project_store_behind_a_symbolic_link() {
    // A link above the store (as /home on some systems), not the store itself, which the
    // store refuses to follow.
    let real = scratch();
    std::fs::create_dir(real.join("projects")).unwrap();
    let link = scratch().join("home");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let real = real.join("projects");
    let mut rig = Rig::at(link.join("projects"));
    rig.fake.borrow_mut().session_dir = Some(scratch());
    rig.ok("track.create", create(A));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    rig.ok("transport.record", json!({}));
    rig.ok("transport.stop", json!({}));
    let clips = audio_clips(&mut rig);
    assert_eq!(clips.len(), 1, "the session imported the take");
    assert_eq!(
        std::fs::read_dir(real.join(crate::adapter::TAKES_DIR))
            .unwrap()
            .count(),
        1
    );
}

const KEYS: &str = "00000000-0000-4000-8000-0000000000d1";
const BEAT: &str = "00000000-0000-4000-8000-0000000000d2";
const PCLIP: &str = "00000000-0000-4000-8000-0000000000d3";
const PCLIP2: &str = "00000000-0000-4000-8000-0000000000d4";

fn instrument(id: &str) -> Value {
    json!({"trackId": id, "name": "Keys", "kind": "instrument"})
}

/// A note as (start, length, channel, pitch, velocity), and a tempo as (tick, µs per quarter).
type Notes = Vec<(u64, u64, u8, u8, u8)>;
type Tempos = Vec<(u64, u32)>;

/// The notes and tempo events of a pattern clip's MIDI file.
fn midi_notes(path: &Path) -> (Notes, Tempos) {
    let tracks = xyn_midi_file::read(&std::fs::read(path).unwrap()).unwrap();
    let notes = tracks
        .iter()
        .flat_map(|track| &track.notes)
        .map(|n| (n.start, n.length, n.channel, n.pitch, n.velocity))
        .collect();
    let tempos = tracks
        .iter()
        .flat_map(|track| &track.tempos)
        .map(|t| (t.tick, t.micros_per_quarter))
        .collect();
    (notes, tempos)
}

impl Rig {
    fn pattern_clip(&self, track: &str, clip: &str) -> crate::backend::ClipLoad {
        self.fake.borrow().tracks[&format!("xyn-{track}")]
            .clips
            .iter()
            .find(|c| c.clip_id == clip)
            .unwrap()
            .clone()
    }
}

#[test]
fn an_instrument_track_loads_its_sound_and_reloads_on_change() {
    let mut rig = Rig::new();
    rig.ok("track.create", instrument(KEYS));
    assert_eq!(
        rig.calls(),
        [
            format!("add_instrument_track xyn-{KEYS}"),
            format!("route xyn-{KEYS}"),
            format!("level xyn-{KEYS} {}", audio_level(0.0)),
        ]
    );
    let kick = rig.tone("kick.wav", 48_000, 4_800);
    rig.calls();
    rig.ok(
        "instrument.setSample",
        json!({"trackId": KEYS, "asset": kick}),
    );
    assert_eq!(rig.calls(), [format!("load_instrument xyn-{KEYS}")]);
    let state: Value = serde_json::from_slice(
        rig.fake.borrow().tracks[&format!("xyn-{KEYS}")]
            .instrument
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(state["version"], 1);
    assert_eq!(state["zones"][0]["sha256"], kick.as_str());
    assert_eq!(state["zones"][0]["gated"], true);
    assert_eq!(
        state["zones"][0]["asset"],
        rig.root.join("kick.wav").display().to_string()
    );

    // The plug-in's advanced fields reach it as they are.
    rig.ok(
        "instrument.set",
        json!({"trackId": KEYS, "sampler": {"zones": [
            {"sha256": kick, "root_key": 48, "start_offset": 0.25, "declick": "smooth"}]}}),
    );
    assert_eq!(
        rig.calls(),
        [
            format!("unload_instrument xyn-{KEYS}"),
            format!("load_instrument xyn-{KEYS}")
        ]
    );
    let state: Value = serde_json::from_slice(
        rig.fake.borrow().tracks[&format!("xyn-{KEYS}")]
            .instrument
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(state["zones"][0]["start_offset"], 0.25);
    assert_eq!(state["zones"][0]["declick"], "smooth");

    // A change reloads the whole sound.
    rig.ok(
        "instrument.set",
        json!({"trackId": KEYS, "sampler": {"zones": [
            {"sha256": kick, "root_key": 48, "reverse": true}]}}),
    );
    assert_eq!(
        rig.calls(),
        [
            format!("unload_instrument xyn-{KEYS}"),
            format!("load_instrument xyn-{KEYS}")
        ]
    );
    // Setting the same sound again sends nothing.
    rig.ok(
        "instrument.set",
        json!({"trackId": KEYS, "sampler": {"zones": [
            {"sha256": kick, "root_key": 48, "reverse": true}]}}),
    );
    assert!(rig.calls().is_empty());
    rig.ok("instrument.set", json!({"trackId": KEYS, "sampler": null}));
    assert_eq!(rig.calls(), [format!("unload_instrument xyn-{KEYS}")]);
    rig.ok("project.undo", json!({}));
    rig.ok("project.undo", json!({}));
    rig.ok("project.redo", json!({}));
}

#[test]
fn a_refused_load_leaves_the_old_sound_playing() {
    let mut rig = Rig::new();
    rig.ok("track.create", instrument(KEYS));
    let kick = rig.tone("kick.wav", 48_000, 4_800);
    rig.ok(
        "instrument.setSample",
        json!({"trackId": KEYS, "asset": kick}),
    );
    rig.calls();
    rig.fake.borrow_mut().fail_on(
        "load_instrument",
        BackendError::Rejected("bad state".into()),
    );
    let err = rig.refused(
        "instrument.set",
        json!({"trackId": KEYS, "sampler": {"zones": [{"sha256": kick, "root_key": 40}]}}),
    );
    assert_eq!(err.code, ErrorCode::LoadFailed);
    // Unload, the refused load, then the rollback's load of the old sound.
    assert_eq!(rig.calls().len(), 3);
}

#[test]
fn a_sound_change_while_playing_is_refused_before_anything_moves() {
    let mut rig = Rig::new();
    rig.ok("track.create", instrument(KEYS));
    let kick = rig.tone("kick.wav", 48_000, 4_800);
    rig.ok("transport.play", json!({}));
    rig.calls();
    let err = rig.refused(
        "instrument.setSample",
        json!({"trackId": KEYS, "asset": kick}),
    );
    assert_eq!(err.code, ErrorCode::RtBusy);
    assert!(err.message.contains("stop playback"), "{}", err.message);
    assert!(rig.calls().is_empty());
    rig.ok("transport.stop", json!({}));
    rig.ok(
        "instrument.setSample",
        json!({"trackId": KEYS, "asset": kick}),
    );
}

#[test]
fn pattern_clips_play_their_notes_from_a_midi_file() {
    let mut rig = Rig::new();
    rig.ok("track.create", instrument(KEYS));
    rig.ok(
        "pattern.create",
        json!({"patternId": BEAT, "name": "Beat", "lengthSteps": 4}),
    );
    rig.ok(
        "pattern.setSteps",
        json!({"patternId": BEAT, "steps": [100, 0, 90, 0]}),
    );
    rig.calls();
    // Bar 2 at 120 BPM: tick 1920 is one second in.
    rig.ok(
        "clip.place",
        json!({"clipId": PCLIP, "patternId": BEAT, "trackId": KEYS, "startTick": 1920}),
    );
    assert_eq!(rig.calls(), [format!("add_clip xyn-{KEYS} {PCLIP}")]);
    let clip = rig.pattern_clip(KEYS, PCLIP);
    assert_eq!(
        (clip.kind, clip.start, clip.length),
        (ClipKind::Midi, 48_000, 24_000)
    );
    assert!(
        clip.path
            .starts_with(rig.root.join(".xyn-daemon").join("midi"))
    );
    let (notes, tempos) = midi_notes(&clip.path);
    assert_eq!(notes, [(0, 240, 0, 60, 100), (480, 240, 0, 60, 90)]);
    assert_eq!(tempos, [(0, 500_000)]);

    // A second clip of the same pattern shares the file; editing the pattern re-places both
    // and nothing else.
    rig.ok(
        "clip.place",
        json!({"clipId": PCLIP2, "patternId": BEAT, "trackId": KEYS, "startTick": 3840}),
    );
    assert_eq!(rig.pattern_clip(KEYS, PCLIP2).path, clip.path);
    rig.calls();
    rig.ok(
        "pattern.setSteps",
        json!({"patternId": BEAT, "steps": [100, 0, 0, 0]}),
    );
    let calls = rig.calls();
    assert_eq!(calls.len(), 4, "{calls:?}");
    assert!(calls.iter().all(|call| call.contains("clip")), "{calls:?}");
    let edited = rig.pattern_clip(KEYS, PCLIP);
    assert_ne!(edited.path, clip.path, "a changed clip is a new file");
    assert_eq!(midi_notes(&edited.path).0, [(0, 240, 0, 60, 100)]);

    // A tempo change moves the clips in samples and carries into the file.
    rig.ok(
        "tempoMap.set",
        json!({"points": [
            {"tick": 0, "microsPerQuarter": 1_000_000, "numerator": 4, "denominator": 4},
            {"tick": 2160, "microsPerQuarter": 500_000, "numerator": 4, "denominator": 4}]}),
    );
    let moved = rig.pattern_clip(KEYS, PCLIP);
    // Two seconds to tick 1920; then 240 ticks at 1 s a beat and 720 at half a second.
    assert_eq!((moved.start, moved.length), (96_000, 12_000 + 18_000));
    assert_eq!(midi_notes(&moved.path).1, [(0, 1_000_000), (240, 500_000)]);

    rig.ok("project.undo", json!({}));
    rig.ok("project.undo", json!({}));
    rig.ok("project.undo", json!({}));
    rig.ok("project.redo", json!({}));
    rig.ok("track.remove", json!({"trackId": KEYS}));
}

#[test]
fn a_pattern_clip_on_an_audio_track_is_refused_untouched() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    rig.ok(
        "pattern.create",
        json!({"patternId": BEAT, "name": "Beat", "lengthSteps": 4}),
    );
    rig.calls();
    let err = rig.refused(
        "clip.place",
        json!({"clipId": PCLIP, "patternId": BEAT, "trackId": A, "startTick": 0}),
    );
    assert_eq!(err.code, ErrorCode::Unsupported);
    assert!(rig.calls().is_empty());
}

#[test]
fn the_loop_plays_in_samples_and_follows_the_tempo() {
    let mut rig = Rig::new();
    rig.ok(
        "loop.set",
        json!({"startTick": 0, "endTick": 3840, "enabled": true}),
    );
    assert_eq!(rig.calls(), ["loop 0..96000"]);
    rig.ok(
        "tempoMap.set",
        json!({"points": [{"tick": 0, "microsPerQuarter": 1_000_000, "numerator": 4, "denominator": 4}]}),
    );
    assert_eq!(rig.calls(), ["loop 0..192000"]);
    // A disabled loop plays straight through, but keeps its region.
    rig.ok(
        "loop.set",
        json!({"startTick": 0, "endTick": 3840, "enabled": false}),
    );
    assert_eq!(rig.calls(), ["loop off"]);
    rig.ok("project.undo", json!({}));
    assert_eq!(rig.calls(), ["loop 0..192000"]);
    rig.ok("loop.clear", json!({}));
    assert_eq!(rig.calls(), ["loop off"]);
}

#[test]
fn pattern_mode_loops_one_pattern_and_song_mode_brings_the_playlist_back() {
    let mut rig = Rig::new();
    rig.ok("track.create", instrument(KEYS));
    rig.ok("track.create", create(A));
    let sha = rig.tone("tone.wav", 48_000, 4_800);
    rig.ok(
        "audioClip.place",
        json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 0,
               "offsetSamples": 0, "lengthSamples": 4_800}),
    );
    rig.ok(
        "pattern.create",
        json!({"patternId": BEAT, "name": "Beat", "lengthSteps": 8}),
    );
    rig.ok(
        "pattern.setSteps",
        json!({"patternId": BEAT, "steps": [100, 0, 0, 0, 90, 0, 0, 0]}),
    );
    rig.ok(
        "clip.place",
        json!({"clipId": PCLIP, "patternId": BEAT, "trackId": KEYS, "startTick": 3840}),
    );
    rig.ok(
        "loop.set",
        json!({"startTick": 0, "endTick": 7680, "enabled": true}),
    );
    rig.calls();

    let mode = json!({"mode": "pattern", "patternId": BEAT, "trackId": KEYS});
    assert_eq!(rig.ok("transport.setPlayMode", mode.clone()), mode);
    let calls = rig.calls();
    assert_eq!(calls.last().unwrap(), "seek 0", "{calls:?}");
    // Eight 16ths at 120 BPM: one second, looped.
    assert!(calls.contains(&"loop 0..48000".to_string()), "{calls:?}");
    let preview = rig.pattern_clip(KEYS, "pattern-mode");
    assert_eq!((preview.start, preview.length), (0, 48_000));
    assert!(
        rig.fake.borrow().tracks[&format!("xyn-{A}")]
            .clips
            .is_empty()
    );

    // Editing the pattern is heard at once; other edits keep the mode.
    rig.ok(
        "pattern.setSteps",
        json!({"patternId": BEAT, "steps": [100, 0, 100, 0, 100, 0, 100, 0]}),
    );
    assert_eq!(
        midi_notes(&rig.pattern_clip(KEYS, "pattern-mode").path)
            .0
            .len(),
        4
    );
    rig.ok("track.set", json!({"trackId": KEYS, "gainDb": -6.0}));
    rig.ok("project.undo", json!({}));
    rig.ok("project.redo", json!({}));

    rig.ok("transport.setPlayMode", json!({"mode": "song"}));
    assert_eq!(rig.pattern_clip(KEYS, PCLIP).start, 96_000);
}

#[test]
fn pattern_mode_needs_a_pattern_and_an_instrument_track() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    rig.ok("track.create", instrument(KEYS));
    rig.ok(
        "pattern.create",
        json!({"patternId": BEAT, "name": "Beat", "lengthSteps": 4}),
    );
    rig.calls();
    let err = rig.refused(
        "transport.setPlayMode",
        json!({"mode": "pattern", "patternId": BEAT, "trackId": A}),
    );
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = rig.refused(
        "transport.setPlayMode",
        json!({"mode": "pattern", "patternId": PCLIP, "trackId": KEYS}),
    );
    assert_eq!(err.code, ErrorCode::NotFound);
    assert!(rig.calls().is_empty());
    assert_eq!(rig.model()["playMode"], json!({"mode": "song"}));
}

#[test]
fn an_explicit_sampler_track_saves_and_reopens() {
    let mut rig = Rig::new();
    rig.ok(
        "track.create",
        json!({"trackId": KEYS, "name": "Keys", "kind": "instrument", "pluginId": "org.xynos.sampler"}),
    );
    let kick = rig.tone("kick.wav", 48_000, 4_800);
    rig.ok(
        "instrument.setSample",
        json!({"trackId": KEYS, "asset": kick}),
    );
    rig.ok("project.save", json!({"path": "song.json"}));
    rig.ok("project.new", json!({}));
    rig.ok("project.open", json!({"path": "song.json"}));
    assert!(
        rig.fake.borrow().tracks[&format!("xyn-{KEYS}")]
            .instrument
            .is_some()
    );
}

#[test]
fn midi_files_the_engine_no_longer_plays_are_deleted() {
    let mut rig = Rig::new();
    rig.ok("track.create", instrument(KEYS));
    rig.ok(
        "pattern.create",
        json!({"patternId": BEAT, "name": "Beat", "lengthSteps": 4}),
    );
    rig.ok(
        "clip.place",
        json!({"clipId": PCLIP, "patternId": BEAT, "trackId": KEYS, "startTick": 0}),
    );
    let midi = rig.root.join(".xyn-daemon").join("midi");
    let count = || std::fs::read_dir(&midi).unwrap().count();
    for velocity in [100, 90, 80] {
        rig.ok(
            "pattern.setSteps",
            json!({"patternId": BEAT, "steps": [velocity, 0, 0, 0]}),
        );
        assert_eq!(count(), 1);
    }
    rig.ok("track.remove", json!({"trackId": KEYS}));
    assert_eq!(count(), 0);
}

#[test]
fn removing_the_previewed_track_falls_back_to_song_mode() {
    let mut rig = Rig::new();
    rig.ok("track.create", instrument(KEYS));
    rig.ok("track.create", create(A));
    let sha = rig.tone("tone.wav", 48_000, 4_800);
    rig.ok(
        "audioClip.place",
        json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 0,
               "offsetSamples": 0, "lengthSamples": 4_800}),
    );
    rig.ok(
        "pattern.create",
        json!({"patternId": BEAT, "name": "Beat", "lengthSteps": 4}),
    );
    rig.ok(
        "transport.setPlayMode",
        json!({"mode": "pattern", "patternId": BEAT, "trackId": KEYS}),
    );
    assert!(
        rig.fake.borrow().tracks[&format!("xyn-{A}")]
            .clips
            .is_empty()
    );

    rig.ok("track.remove", json!({"trackId": KEYS}));
    assert_eq!(rig.model()["playMode"], json!({"mode": "song"}));
    // The playlist is back in the engine.
    assert_eq!(rig.fake.borrow().tracks[&format!("xyn-{A}")].clips.len(), 1);
    // Undo brings the track back, but the mode stays song until the user picks a pattern.
    rig.ok("project.undo", json!({}));
    assert_eq!(rig.model()["playMode"], json!({"mode": "song"}));
    assert_eq!(rig.fake.borrow().tracks[&format!("xyn-{A}")].clips.len(), 1);
}

#[test]
fn opening_a_project_without_the_previewed_pattern_plays_its_playlist() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    let sha = rig.tone("tone.wav", 48_000, 4_800);
    rig.ok(
        "audioClip.place",
        json!({"clipId": CLIP, "trackId": A, "assetSha256": sha, "startSample": 0,
               "offsetSamples": 0, "lengthSamples": 4_800}),
    );
    rig.ok("project.save", json!({"path": "other.json"}));
    rig.ok("project.new", json!({}));
    rig.ok("track.create", instrument(KEYS));
    rig.ok(
        "pattern.create",
        json!({"patternId": BEAT, "name": "Beat", "lengthSteps": 4}),
    );
    rig.ok(
        "transport.setPlayMode",
        json!({"mode": "pattern", "patternId": BEAT, "trackId": KEYS}),
    );
    rig.ok("project.open", json!({"path": "other.json"}));
    assert_eq!(rig.model()["playMode"], json!({"mode": "song"}));
    assert_eq!(rig.fake.borrow().tracks[&format!("xyn-{A}")].clips.len(), 1);
}

#[test]
fn switching_modes_reports_the_playhead_at_the_top() {
    let mut rig = Rig::new();
    rig.ok("track.create", instrument(KEYS));
    rig.ok(
        "pattern.create",
        json!({"patternId": BEAT, "name": "Beat", "lengthSteps": 4}),
    );
    rig.ok("transport.seek", json!({"tick": 3840}));
    rig.ok(
        "transport.setPlayMode",
        json!({"mode": "pattern", "patternId": BEAT, "trackId": KEYS}),
    );
    assert_eq!(rig.model()["transport"]["positionTicks"], 0);
}

#[test]
fn an_instrument_sound_inside_a_bundle_is_refused_not_misread() {
    let root = scratch();
    let sha = write_tone(&root.join("kick.wav"), 48_000, 480);
    let fake: Shared = Rc::new(RefCell::new(Fake::default()));
    let mut adapter = Adapter::new(fake.clone(), &root);
    let snapshot = |path: &str, root_relative: bool| {
        json!({
            "tracks": {
                DEFAULT_MASTER_ID: master_track(),
                KEYS: {"kind": "instrument", "name": "Keys", "armed": false, "gainDb": 0.0,
                       "effects": {}, "effectChain": [],
                       "sampler": {"zones": [{"sha256": sha}]}},
            },
            "assets": {&sha: {"path": path, "rootRelative": root_relative,
                              "sampleRate": 48000, "frames": 480}},
            "audioClips": {},
            "tempoMap": TempoMap::default(),
        })
    };
    // A bundle path: the plug-in would be handed a file under the store root instead.
    let err = adapter
        .restore_project(&snapshot(&format!("assets/{sha}"), false))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Unsupported, "{err:?}");
    assert!(err.message.contains("bundle"), "{}", err.message);
    assert!(fake.borrow_mut().take_calls().is_empty());
    // A legacy plain project whose file under the root has the sound's bytes plays.
    adapter
        .restore_project(&snapshot("kick.wav", false))
        .unwrap();
    assert!(
        fake.borrow().tracks[&format!("xyn-{KEYS}")]
            .instrument
            .is_some()
    );
}

#[test]
fn a_bundle_with_a_saved_sound_reopens_and_plays_the_copy_inside_it() {
    let mut rig = Rig::new();
    rig.ok("track.create", instrument(KEYS));
    let kick = rig.tone("kick.wav", 48_000, 4_800);
    rig.ok(
        "instrument.setSample",
        json!({"trackId": KEYS, "asset": kick}),
    );
    rig.ok("project.saveAs", json!({"path": "Song.xyn"}));
    rig.ok("project.new", json!({}));
    rig.ok("project.open", json!({"path": "Song.xyn"}));
    let state: Value = serde_json::from_slice(
        rig.fake.borrow().tracks[&format!("xyn-{KEYS}")]
            .instrument
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    let path = std::path::PathBuf::from(state["zones"][0]["asset"].as_str().unwrap());
    assert_eq!(path, rig.root.join("Song.xyn").join("assets").join(&kick));
    // An edit after the open still reads the bundle's copy.
    rig.ok(
        "instrument.set",
        json!({"trackId": KEYS, "sampler": {"zones": [{"sha256": kick, "root_key": 40}]}}),
    );
    let state: Value = serde_json::from_slice(
        rig.fake.borrow().tracks[&format!("xyn-{KEYS}")]
            .instrument
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(state["zones"][0]["asset"], json!(path));
}

#[test]
fn live_pan_phase_swap_and_width_match_the_export() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    const STEREO: [f32; 2] = [0.2, -0.4];
    for (gain_db, pan, phase, swap, separation) in [
        (0.0, 0.0, false, false, 0.0),
        (-6.0, -1.0, false, true, 0.0),
        (-6.0, -0.5, true, false, 0.5),
        (3.0, 0.3, true, true, -1.0),
        (-12.0, 0.9, false, false, 1.0),
        (0.0, 1.0, false, true, 0.0),
    ] {
        rig.ok(
            "track.set",
            json!({
                "trackId":A,"gainDb":gain_db,"pan":pan,"phaseInvert":phase,
                "swapLR":swap,"stereoSeparation":separation
            }),
        );
        let mut plan = xyn_render::RenderPlan::new(48_000, 1, 1);
        plan.sources.insert(
            "signal".into(),
            xyn_render::Source {
                channels: 2,
                samples: Vec::from(STEREO).into(),
            },
        );
        let mut track = xyn_render::Track::audio("strip");
        track.gain = 10_f32.powf(gain_db / 20.0);
        track.pan = Some(pan);
        track.phase_invert = phase;
        track.swap_lr = swap;
        track.stereo_separation = separation;
        track.clips.push(xyn_render::Clip::new("signal", 0, 1));
        plan.tracks.push(track);
        let export = plan.prepare().unwrap().next_block()[0];
        let fake = rig.fake.borrow();
        let live = &fake.tracks[&format!("xyn-{A}")];
        let [left, right] = if live.swapped {
            [STEREO[1], STEREO[0]]
        } else {
            STEREO
        };
        let mid = (left + right) * 0.5;
        let side = (left - right) * (0.5 * (1.0 - live.separation));
        let sign = if live.phase_inverted { -1.0 } else { 1.0 };
        let level = 10_f32.powf(live.level / 20.0) * sign;
        let left = (mid + side) * level * (1.0 - live.balance).clamp(0.0, 1.0);
        let right = (mid - side) * level * (1.0 + live.balance).clamp(0.0, 1.0);
        assert!(
            (left - export[0]).abs() <= 1e-5 && (right - export[1]).abs() <= 1e-5,
            "gain {gain_db}, pan {pan}, phase {phase}, swap {swap}, separation {separation}: [{left}, {right}] vs {export:?}"
        );
    }
}

#[test]
fn strip_replays_after_history_open_restart_and_takeover() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    let edit = json!({"trackId":A,"pan":-0.25,"phaseInvert":true,
        "swapLR":true,"stereoSeparation":0.5,"fxOff":true});
    let phase = format!("phase xyn-{A}");
    let count_phase = |calls: Vec<String>| calls.iter().filter(|call| **call == phase).count();
    rig.calls();
    rig.ok("track.set", edit.clone());
    assert_eq!(count_phase(rig.calls()), 1);
    rig.ok("track.set", edit);
    assert!(rig.calls().is_empty());
    rig.ok("project.undo", json!({}));
    rig.ok("project.undo", json!({}));
    assert_eq!(count_phase(rig.calls()), 1);
    rig.ok("project.redo", json!({}));
    rig.ok("project.redo", json!({}));
    assert_eq!(count_phase(rig.calls()), 1);
    assert_eq!(rig.model()["tracks"][A]["fxOff"], true);

    rig.ok("project.save", json!({"path":"Strip.json"}));
    rig.ok("project.new", json!({}));
    rig.calls();
    rig.ok("project.open", json!({"path":"Strip.json"}));
    assert_eq!(count_phase(rig.calls()), 1);
    rig.ok("engine.restart", json!({}));
    assert_eq!(count_phase(rig.calls()), 1);

    rig.fake
        .borrow_mut()
        .fail_on("level", BackendError::Timeout("level"));
    let err = rig.refused("track.set", json!({"trackId":A,"gainDb":-12}));
    assert_eq!(err.code, ErrorCode::RtBusy);
    assert_eq!(count_phase(rig.calls()), 1);
}

#[test]
fn a_refused_balance_rolls_back_the_confirmed_level() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    rig.calls();
    rig.fake
        .borrow_mut()
        .fail_on("balance", BackendError::Rejected("balance refused".into()));
    let err = rig.refused("track.set", json!({"trackId":A,"gainDb":-9,"pan":0.5}));
    assert_eq!(err.code, ErrorCode::LoadFailed);
    let calls = rig.calls();
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert!(calls[1].contains("balance refused"), "{calls:?}");
    assert_eq!(calls[2], format!("level xyn-{A} {}", audio_level(0.0)));
}

#[test]
fn solo_gates_tracks_without_overwriting_their_mutes_or_the_master() {
    let mut rig = Rig::new();
    rig.ok("track.create", create(A));
    rig.ok("track.create", create(B));
    rig.ok("track.set", json!({"trackId":A,"solo":true}));
    assert!(rig.fake.borrow().tracks[&format!("xyn-{B}")].muted);
    assert!(!rig.fake.borrow().master.muted);
    assert_eq!(rig.model()["tracks"][B].get("muted"), None);
    rig.ok("track.set", json!({"trackId":B,"muted":true}));
    rig.ok("track.set", json!({"trackId":A,"solo":false}));
    assert!(rig.fake.borrow().tracks[&format!("xyn-{B}")].muted);
    rig.ok("track.set", json!({"trackId":B,"muted":false}));

    // Solo-safe exists in the strip mirror even though the model currently gives it to buses.
    let safe = TrackState {
        solo_safe: true,
        ..TrackState::new(TrackKind::Audio)
    };
    assert!(!safe.effectively_muted(true));
    let muted_safe = TrackState {
        muted: true,
        ..safe
    };
    assert!(muted_safe.effectively_muted(true));
}

#[test]
fn audio_clip_move_between_tracks_and_remove_preserve_engine_order() {
    let mut rig = Rig::new();
    tone_track(&mut rig);
    rig.ok("track.create", create(B));
    rig.calls();
    rig.ok(
        "audioClip.move",
        json!({"clipId":CLIP,"trackId":B,"startSample":24_000}),
    );
    assert_eq!(
        rig.calls(),
        [
            format!("remove_clip xyn-{A} 0"),
            format!("add_clip xyn-{B} {CLIP}")
        ]
    );
    rig.ok("audioClip.remove", json!({"clipId":CLIP}));
    assert_eq!(rig.calls(), [format!("remove_clip xyn-{B} 0")]);
    rig.ok("project.undo", json!({}));
    assert_eq!(
        rig.fake.borrow().tracks[&format!("xyn-{B}")].clips[0].start,
        24_000
    );
}

#[test]
fn legacy_bundle_and_root_relative_wavs_use_the_context_roots() {
    let host = scratch();
    let root = scratch();
    let bundle = root.join("Song.xyn");
    std::fs::create_dir(&bundle).unwrap();
    let bundle_hash = write_tone(&bundle.join("bundle.wav"), 48_000, 480);
    let root_hash = write_sine(&root.join("root.wav"), 48_000, 480, 200.0);
    let mut snapshot = snapshot_with_clip(
        DEFAULT_MASTER_ID,
        A,
        &bundle_hash,
        json!({"path":"bundle.wav","sampleRate":48000,"frames":480}),
    );
    snapshot["assets"][&root_hash] =
        json!({"path":"root.wav","rootRelative":true,"sampleRate":48000,"frames":480});
    snapshot["audioClips"][LEFT] = json!({"trackId":A,"assetSha256":root_hash,
        "offsetSamples":0,"startSample":480,"lengthSamples":480});
    let fake: Shared = Rc::new(RefCell::new(Fake::default()));
    let mut adapter = Adapter::new(fake.clone(), host);
    let context = xyn_control::ProjectContext {
        project_root: Some(root.clone()),
        asset_root: Some(bundle.clone()),
        bundle: true,
        project_generation: 1,
    };
    adapter
        .restore_project_with_context(&snapshot, &context, true)
        .unwrap();
    let held = adapter.clip_order();
    let paths = held[&format!("xyn-{A}")]
        .iter()
        .map(|clip| clip.path.clone())
        .collect::<Vec<_>>();
    let paths = paths.into_iter().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        paths,
        [bundle.join("bundle.wav"), root.join("root.wav")].into()
    );
}

#[test]
fn a_portable_audio_bundle_uses_a_private_verified_wav_alias() {
    use std::os::unix::fs::PermissionsExt as _;

    let mut rig = Rig::new();
    tone_track(&mut rig);
    let project = rig.model();
    let hash = project["audioClips"][CLIP]["assetSha256"].as_str().unwrap();
    rig.ok("project.saveAs", json!({"path":"Copy.xyn"}));
    rig.ok("project.new", json!({}));
    rig.ok("project.open", json!({"path":"Copy.xyn"}));
    let link = rig.fake.borrow().tracks[&format!("xyn-{A}")].clips[0]
        .path
        .clone();
    let source = rig.root.join("Copy.xyn/assets").join(hash);
    assert_eq!(link.file_name().unwrap(), format!("{hash}.wav").as_str());
    assert_eq!(std::fs::read_link(&link).unwrap(), source);
    assert_eq!(
        std::fs::metadata(link.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    for _ in 0..3 {
        rig.ok("audioClip.remove", json!({"clipId":CLIP}));
        assert!(link.symlink_metadata().is_err());
        rig.ok("project.undo", json!({}));
        // Maolan's surviving track caches streams by this engine filename.
        assert_eq!(
            rig.fake.borrow().tracks[&format!("xyn-{A}")].clips[0].path,
            link
        );
    }
    rig.ok("project.new", json!({}));
    assert!(link.symlink_metadata().is_err());
    write_sine(&source, 48_000, 4_800, 180.0);
    let error = rig.refused("project.open", json!({"path":"Copy.xyn"}));
    assert_eq!(error.code, ErrorCode::LoadFailed);
    assert!(error.message.contains("SHA-256 differs"), "{error:?}");
}

#[test]
fn queued_take_after_failed_stop_and_restart_stays_with_the_original_project() {
    let mut rig = recording_rig();
    rig.ok("track.create", create(A));
    rig.ok("track.create", create(B));
    rig.ok("track.set", json!({"trackId":A,"arm":true}));
    rig.ok("track.set", json!({"trackId":B,"arm":true}));
    rig.ok("project.save", json!({"path":"Original.json"}));
    rig.ok("transport.record", json!({}));
    {
        let mut fake = rig.fake.borrow_mut();
        fake.fail_on(
            &format!("remove_clip xyn-{B}"),
            BackendError::Timeout("remove clip"),
        );
        fake.fail_on("restart", BackendError::Timeout("session path"));
    }
    assert_eq!(rig.call("transport.stop", json!({})).status, Status::Failed);
    rig.ok("engine.restart", json!({}));
    rig.ok("project.saveAs", json!({"path":"Copy.xyn"}));
    let error = rig.refused("project.open", json!({"path":"Copy.xyn"}));
    assert_eq!(error.code, ErrorCode::Busy);
    rig.ok("transport.stop", json!({}));
    let original = rig.model();
    assert_eq!(original["projectPath"], "Original.json");
    assert_eq!(audio_clips(&mut rig).len(), 1);
    assert_eq!(audio_clips(&mut rig)[0].1["trackId"], A);
    rig.ok("project.open", json!({"path":"Copy.xyn"}));
    assert!(audio_clips(&mut rig).is_empty());
    rig.ok("project.open", json!({"path":"Original.json"}));
    assert_eq!(audio_clips(&mut rig).len(), 1);
}

#[test]
fn a_refused_bundle_switch_restores_the_previous_live_wav_aliases() {
    let mut rig = Rig::new();
    tone_track(&mut rig);
    let model = rig.model();
    let hash = &model["audioClips"][CLIP]["assetSha256"];
    rig.ok(
        "audioClip.place",
        json!({"clipId":LEFT,"trackId":A,"assetSha256":hash,
        "startSample":4800,"offsetSamples":0,"lengthSamples":480}),
    );
    rig.ok("project.saveAs", json!({"path":"Original.xyn"}));
    rig.ok("project.saveAs", json!({"path":"Copy.xyn"}));
    rig.ok("project.open", json!({"path":"Original.xyn"}));
    rig.fake.borrow_mut().fail_on(
        &format!("add_clip xyn-{A} {LEFT}"),
        BackendError::Rejected("clip refused".into()),
    );
    let error = rig.refused("project.open", json!({"path":"Copy.xyn"}));
    assert_eq!(error.code, ErrorCode::LoadFailed);
    assert_eq!(rig.model()["projectPath"], "Original.xyn");
    for clip in &rig.fake.borrow().tracks[&format!("xyn-{A}")].clips {
        let resolved = std::fs::read_link(&clip.path).unwrap();
        assert!(
            resolved.starts_with(rig.root.join("Original.xyn/assets")),
            "{resolved:?}"
        );
    }
}

#[test]
fn peak_only_maolan_does_not_advertise_a_full_meter_stream() {
    let mut adapter = Adapter::new(Fake::default(), scratch());
    assert!(adapter.meter_bus().is_none());
    assert!(adapter.meter_track(0).is_none());
}

/// A recording rig with one MIDI controller open, and an instrument track `KEYS` armed.
fn midi_rig() -> Rig {
    let mut rig = recording_rig();
    rig.fake.borrow_mut().midi_devices = vec!["midiC1D0".into()];
    rig.ok("track.create", instrument(KEYS));
    rig.calls();
    rig.ok("track.set", json!({"trackId": KEYS, "arm": true}));
    rig
}

fn patterns_and_clips(rig: &mut Rig) -> (Value, Value) {
    let model = rig.model();
    (model["patterns"].clone(), model["clips"].clone())
}

#[test]
fn a_midi_take_becomes_a_pattern_on_its_instrument_track() {
    let mut rig = midi_rig();
    // Arming routed the controller to the track, and opened no microphone.
    assert_eq!(
        rig.calls(),
        [
            format!("arm xyn-{KEYS}"),
            format!("route_midi midiC1D0 xyn-{KEYS} true"),
            format!("midi_monitor xyn-{KEYS}")
        ]
    );
    assert!(!rig.fake.borrow().capture);
    // Two notes of half a second (960 ticks at 120 BPM), from beat 2.
    rig.fake.borrow_mut().played = vec![(0, 24_000, 60, 100), (24_000, 24_000, 64, 90)];
    rig.ok("transport.seek", json!({"tick": 960}));
    assert_eq!(rig.ok("transport.record", json!({}))["mode"], "recording");
    let state = rig.ok("transport.stop", json!({}));
    assert!(state.get("takeWarnings").is_none(), "{state}");

    let (patterns, clips) = patterns_and_clips(&mut rig);
    let patterns = patterns.as_object().unwrap();
    assert_eq!(patterns.len(), 1, "{patterns:?}");
    let (pattern_id, pattern) = patterns.iter().next().unwrap();
    assert_eq!(pattern["name"], "Keys take, bar 1");
    let notes: Vec<_> = pattern["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["startTick"].clone(),
                n["lengthTicks"].clone(),
                n["pitch"].clone(),
            )
        })
        .collect();
    assert_eq!(
        notes,
        [
            (0.into(), 960.into(), 60.into()),
            (960.into(), 960.into(), 64.into())
        ]
    );
    let clips = clips.as_object().unwrap();
    assert_eq!(clips.len(), 1);
    let clip = clips.values().next().unwrap();
    assert_eq!(
        (
            clip["trackId"].as_str(),
            clip["patternId"].as_str(),
            clip["startTick"].as_u64()
        ),
        (Some(KEYS), Some(pattern_id.as_str()), Some(960))
    );
    // The engine plays the pattern clip, not its own take (`agrees` checked the clip list),
    // and the take file is gone: the notes live in the project.
    let midi = rig.fake.borrow().session_dir.clone().unwrap().join("midi");
    assert_eq!(std::fs::read_dir(midi).unwrap().count(), 0);
    let takes = rig.root.join(crate::adapter::TAKES_DIR);
    assert_eq!(std::fs::read_dir(takes).unwrap().count(), 0);

    // One undo takes the take away.
    rig.ok("project.undo", json!({}));
    let (patterns, clips) = patterns_and_clips(&mut rig);
    assert!(patterns.as_object().unwrap().is_empty() && clips.as_object().unwrap().is_empty());

    // Disarming stops routing the controller to the track.
    rig.ok("project.redo", json!({}));
    rig.calls();
    rig.ok("track.set", json!({"trackId": KEYS, "arm": false}));
    assert!(
        rig.calls()
            .contains(&format!("route_midi midiC1D0 xyn-{KEYS} false"))
    );
}

#[test]
fn a_midi_take_over_another_clip_is_kept_as_a_pattern() {
    let mut rig = midi_rig();
    rig.ok(
        "pattern.create",
        json!({"patternId": BEAT, "name": "Beat", "lengthSteps": 16}),
    );
    rig.ok(
        "clip.place",
        json!({"clipId": BEAT_CLIP, "trackId": KEYS, "patternId": BEAT, "startTick": 0}),
    );
    rig.fake.borrow_mut().played = vec![(0, 4_800, 62, 80)];
    rig.ok("transport.record", json!({}));
    let state = rig.ok("transport.stop", json!({}));
    let warnings = state["takeWarnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{state}");
    assert_eq!(warnings[0]["trackId"], KEYS);
    let reason = warnings[0]["reason"].as_str().unwrap();
    assert!(reason.contains("not on the track"), "{reason}");
    let (patterns, clips) = patterns_and_clips(&mut rig);
    assert_eq!(patterns.as_object().unwrap().len(), 2, "the notes are kept");
    assert_eq!(
        clips.as_object().unwrap().len(),
        1,
        "the beat stays as it was"
    );
}

#[test]
fn an_armed_instrument_track_without_a_midi_input_is_refused() {
    let mut rig = recording_rig();
    rig.ok("track.create", instrument(KEYS));
    rig.ok("track.set", json!({"trackId": KEYS, "arm": true}));
    let err = rig.refused("transport.record", json!({}));
    assert_eq!(err.code, ErrorCode::Unsupported);
    assert!(err.message.contains("no MIDI input"), "{}", err.message);
}

#[test]
fn a_long_midi_take_is_cut_into_patterns_of_sixteen_bars() {
    let mut rig = midi_rig();
    // One note at the start, one 20 bars in (2 s a bar at 120 BPM).
    let bar = 96_000;
    rig.fake.borrow_mut().played = vec![(0, 4_800, 60, 100), (20 * bar, 4_800, 67, 100)];
    rig.ok("transport.record", json!({}));
    let state = rig.ok("transport.stop", json!({}));
    assert!(state.get("takeWarnings").is_none(), "{state}");
    let (patterns, clips) = patterns_and_clips(&mut rig);
    let mut starts: Vec<u64> = clips
        .as_object()
        .unwrap()
        .values()
        .map(|clip| clip["startTick"].as_u64().unwrap())
        .collect();
    starts.sort_unstable();
    assert_eq!(starts, [0, 16 * 3_840]);
    let mut names: Vec<&str> = patterns
        .as_object()
        .unwrap()
        .values()
        .map(|pattern| pattern["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Keys take, bar 1", "Keys take, bar 17"]);
}

const BEAT_CLIP: &str = "00000000-0000-4000-8000-0000000000bc";

#[test]
fn notes_of_one_pitch_played_over_each_other_end_where_the_next_starts() {
    let mut rig = midi_rig();
    // C held for a second, struck again after half a second, and twice at once at the end.
    rig.fake.borrow_mut().played = vec![
        (0, 48_000, 60, 100),
        (24_000, 24_000, 60, 90),
        (96_000, 4_800, 60, 80),
        (96_000, 9_600, 60, 70),
    ];
    rig.ok("transport.record", json!({}));
    let state = rig.ok("transport.stop", json!({}));
    assert!(state.get("takeWarnings").is_none(), "{state}");
    let (patterns, _) = patterns_and_clips(&mut rig);
    let pattern = patterns
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .clone();
    let notes: Vec<(u64, u64)> = pattern["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["startTick"].as_u64().unwrap(),
                n["lengthTicks"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(notes, [(0, 960), (960, 960), (3_840, 192)]);
}

#[test]
fn a_midi_take_longer_than_one_transaction_is_kept_whole() {
    let mut rig = midi_rig();
    // A note every 16 bars for 176 bars: eleven patterns, past one transaction's 32 commands.
    let bar = 96_000;
    rig.fake.borrow_mut().played = (0..11).map(|n| (16 * n * bar, 4_800, 60, 100)).collect();
    rig.ok("transport.record", json!({}));
    let state = rig.ok("transport.stop", json!({}));
    assert!(state.get("takeWarnings").is_none(), "{state}");
    let (patterns, clips) = patterns_and_clips(&mut rig);
    assert_eq!(patterns.as_object().unwrap().len(), 11);
    assert_eq!(clips.as_object().unwrap().len(), 11);
}

#[test]
fn arming_an_audio_track_while_recording_midi_waits_for_the_stop() {
    let mut rig = midi_rig();
    rig.ok("track.create", create(A));
    rig.fake.borrow_mut().played = vec![(0, 4_800, 60, 100)];
    rig.ok("transport.record", json!({}));
    let restarts = rig.fake.borrow().restarts;
    let err = rig.refused("track.set", json!({"trackId": A, "arm": true}));
    assert_eq!(err.code, ErrorCode::Busy);
    assert!(
        err.message.contains("stop recording first"),
        "{}",
        err.message
    );
    assert_eq!(rig.fake.borrow().restarts, restarts);
    rig.ok("transport.stop", json!({}));
    assert_eq!(patterns_and_clips(&mut rig).1.as_object().unwrap().len(), 1);
    // After the stop the same arm opens the input.
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    assert!(rig.fake.borrow().capture);
}

#[test]
fn a_dense_midi_take_is_committed_in_batches_that_fit_one_message() {
    let mut rig = midi_rig();
    // A sixteen-note chord every sixteenth for 64 bars: four patterns of 4096 notes. One step
    // holding all four would make a model event larger than half a message frame.
    let sixteenth = 6_000;
    rig.fake.borrow_mut().played = (0..64 * 16)
        .flat_map(|step| (0..16).map(move |n| (step * sixteenth, 3_000, 60 + n, 100)))
        .collect();
    // The project is too large for the rig's checks, which read it in one message.
    let before = rig.call("transport.record", json!({})).revision;
    let stop = rig.call("transport.stop", json!({}));
    assert_eq!(stop.status, Status::Applied, "{stop:?}");
    let result = stop.result.unwrap();
    assert!(result.get("takeWarnings").is_none(), "{result}");
    // One revision for the stop itself, then one for each batch: two parts would make one.
    assert!(
        stop.revision - before > 2,
        "dense parts go in smaller batches"
    );
}

#[test]
fn a_midi_take_the_journal_could_not_keep_stays_on_disk() {
    let mut rig = recording_rig();
    rig.fake.borrow_mut().midi_devices = vec!["midiC1D0".into()];
    rig.ok("project.save", json!({"path": "song.json"}));
    rig.ok("project.open", json!({"path": "song.json"}));
    rig.ok("track.create", instrument(KEYS));
    rig.ok("track.set", json!({"trackId": KEYS, "arm": true}));
    // The journal changes under the session, so the take's edit cannot be appended to it.
    let journal = rig.root.join(".xyn-journals").join("song.json");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&journal)
        .unwrap();
    std::io::Write::write_all(&mut file, b"x").unwrap();
    rig.fake.borrow_mut().played = vec![(0, 4_800, 60, 100)];
    rig.ok("transport.record", json!({}));
    let state = rig.ok("transport.stop", json!({}));
    let warnings = state["takeWarnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{state}");
    let reason = warnings[0]["reason"].as_str().unwrap();
    assert!(reason.contains("journal sync failed"), "{reason}");
    assert!(reason.contains("the take is also kept in"), "{reason}");
    let kept: Vec<_> = std::fs::read_dir(rig.root.join("takes"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "mid"))
        .collect();
    assert_eq!(kept.len(), 1, "the take's file is kept until a save");
}

#[test]
fn recording_and_pattern_mode_exclude_each_other() {
    let mut rig = midi_rig();
    rig.ok(
        "pattern.create",
        json!({"patternId": BEAT, "name": "Beat", "lengthSteps": 16}),
    );
    let mode = json!({"mode": "pattern", "patternId": BEAT, "trackId": KEYS});
    // Pattern mode loops, and the engine keeps only the last pass of a take.
    rig.ok("transport.setPlayMode", mode.clone());
    let err = rig.refused("transport.record", json!({}));
    assert_eq!(err.code, ErrorCode::Unsupported);
    assert!(err.message.contains("song mode"), "{}", err.message);
    rig.ok("transport.setPlayMode", json!({"mode": "song"}));
    rig.fake.borrow_mut().played = vec![(0, 4_800, 60, 100)];
    rig.ok("transport.record", json!({}));
    let err = rig.refused("transport.setPlayMode", mode);
    assert_eq!(err.code, ErrorCode::Busy);
    assert!(
        err.message.contains("stop recording first"),
        "{}",
        err.message
    );
    rig.ok("transport.stop", json!({}));
    assert_eq!(patterns_and_clips(&mut rig).1.as_object().unwrap().len(), 1);
}
