//! The adapter behind a real `xyn_control::Session`, with the in-memory engine. After every
//! step the engine must hold exactly what the session's model says (`agrees`), whether the
//! step succeeded, was refused, or failed part-way.

use std::{
    cell::RefCell,
    collections::BTreeMap,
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
    backend::{BackendError, MASTER_OUTPUT},
    fake::{Fake, FakeTrack, Shared},
    state::DEFAULT_MASTER_ID,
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
        let root = scratch();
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
        for (id, track) in model["tracks"].as_object().unwrap() {
            let state = FakeTrack {
                level: track["gainDb"].as_f64().unwrap() as f32,
                muted: track["muted"].as_bool().unwrap_or(false),
                armed: track["armed"].as_bool().unwrap(),
                clips: Vec::new(),
            };
            match track["kind"].as_str().unwrap() {
                "master" => master = Some(state),
                "audio" => {
                    tracks.insert(format!("xyn-{id}"), state);
                }
                kind => panic!("unexpected {kind} track"),
            }
        }
        let mut clips: BTreeMap<String, Vec<HeldClip>> = BTreeMap::new();
        for (id, clip) in model["audioClips"].as_object().unwrap() {
            let asset = &model["assets"][clip["assetSha256"].as_str().unwrap()];
            clips
                .entry(format!("xyn-{}", clip["trackId"].as_str().unwrap()))
                .or_default()
                .push((
                    id.clone(),
                    self.root
                        .join(asset["path"].as_str().unwrap())
                        .display()
                        .to_string(),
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
                .map(|c| {
                    (
                        c.clip_id.clone(),
                        c.path.display().to_string(),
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
        [format!("add_track xyn-{A}"), format!("route xyn-{A}")]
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
            json!({"trackId": B, "name": "Keys", "kind": "instrument"}),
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
            format!("level xyn-{A} -3 -> engine did not answer in time (level)"),
            "restart".into(),
            format!("add_track xyn-{A}"),
            format!("route xyn-{A}"),
            format!("level xyn-{A} -6"),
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
fn transport_seeks_in_samples_and_refuses_recording() {
    let mut rig = Rig::new();
    let state = rig.ok("transport.seek", json!({"tick": 960}));
    let sample = TempoMap::default().tick_to_sample(960, 48_000).unwrap();
    assert_eq!(rig.calls(), [format!("seek {sample}")]);
    assert_eq!(state["positionTicks"], 960);
    assert_eq!(rig.ok("transport.play", json!({}))["mode"], "playing");
    rig.ok("track.create", create(A));
    rig.ok("track.set", json!({"trackId": A, "arm": true}));
    let err = rig.refused("transport.record", json!({}));
    assert_eq!(err.code, ErrorCode::Unsupported);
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
    with("clips", json!({CLIP: {}}));
    with("loop", json!({"startTick": 0, "endTick": 960}));
    with("sends", json!({A: {}}));
    with("somethingNew", json!([1]));
    with(
        "tracks",
        json!({DEFAULT_MASTER_ID: master.clone(), A: audio(json!({"pan": 0.5}))}),
    );
    with(
        "tracks",
        json!({DEFAULT_MASTER_ID: master.clone(), A: audio(json!({"effects": {B: {}}}))}),
    );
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
    assert_eq!(fake.borrow().tracks[&format!("xyn-{A}")].level, -1.0);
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
