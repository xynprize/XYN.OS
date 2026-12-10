use proptest::{
    collection::vec,
    test_runner::{Config, RngSeed, TestRunner},
};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use xyn_control::{EngineControl, Session, storage::RootedProjectStore};
use xyn_protocol::{
    Command, Error, ErrorCode, LaunchPlan, Response, Status, TransportCommand, TransportState,
    tool_request,
};

const TRACK: &str = "00000000-0000-4000-8000-000000000001";
const SIDE: &str = "00000000-0000-4000-8000-000000000002";
const PATTERN: &str = "00000000-0000-4000-8000-000000000003";
const SCENE: &str = "00000000-0000-4000-8000-000000000004";
const SECOND: &str = "00000000-0000-4000-8000-000000000005";
const CAPTURE: &str = "00000000-0000-4000-8000-000000000006";

#[derive(Default)]
struct Engine(Rc<RefCell<Vec<LaunchPlan>>>);
impl EngineControl for Engine {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }
    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }
    fn apply_transaction(&mut self, _: &[Command]) -> Result<(), (Option<usize>, Error)> {
        Ok(())
    }
    fn launch_session(&mut self, plan: &LaunchPlan) -> Result<(), Error> {
        assert!(
            plan.changes
                .windows(2)
                .all(|pair| pair[0].track_id < pair[1].track_id)
        );
        self.0.borrow_mut().push(plan.clone());
        Ok(())
    }
    fn transport(&mut self, command: TransportCommand) -> Result<TransportState, Error> {
        let position_ticks = if let TransportCommand::Seek(tick) = command {
            tick
        } else {
            0
        };
        Ok(TransportState {
            position_ticks,
            ..TransportState::default()
        })
    }
}

fn call(session: &mut Session<Engine>, id: &str, name: &str, args: Value) -> Response {
    session.dispatch(tool_request(id.into(), name.into(), args, None))
}
fn apply(session: &mut Session<Engine>, id: &str, name: &str, args: Value) -> Value {
    let response = call(session, id, name, args);
    assert_eq!(response.status, Status::Applied, "{response:?}");
    response.result.unwrap_or_default()
}

fn setup(engine: Engine) -> Session<Engine> {
    let mut session = Session::new(engine);
    for (id, name, args) in [
        (
            "track",
            "track.create",
            json!({"trackId":TRACK,"name":"Kick"}),
        ),
        (
            "side",
            "track.create",
            json!({"trackId":SIDE,"name":"Bass"}),
        ),
        (
            "pattern",
            "pattern.create",
            json!({"patternId":PATTERN,"name":"Verse"}),
        ),
        (
            "scene",
            "scene.create",
            json!({"sceneId":SCENE,"name":"One"}),
        ),
        (
            "second",
            "scene.create",
            json!({"sceneId":SECOND,"name":"Two"}),
        ),
        (
            "slot",
            "slot.set",
            json!({"sceneId":SCENE,"trackId":TRACK,"content":{"kind":"pattern","patternId":PATTERN}}),
        ),
        (
            "stop",
            "slot.set",
            json!({"sceneId":SECOND,"trackId":TRACK,"content":{"kind":"stop"}}),
        ),
        (
            "noop",
            "slot.set",
            json!({"sceneId":SECOND,"trackId":SIDE,"content":{"kind":"noChange"}}),
        ),
    ] {
        apply(&mut session, id, name, args);
    }
    session
}

#[test]
fn scene_plan_uses_meter_changes_and_captures_a_partial_play() {
    let engine = Engine::default();
    let acknowledged = engine.0.clone();
    let mut session = setup(engine);
    apply(
        &mut session,
        "map",
        "tempoMap.set",
        json!({"points":[
            {"tick":0,"microsPerQuarter":500000,"numerator":4,"denominator":4},
            {"tick":250,"microsPerQuarter":250000,"numerator":4,"denominator":4},
            {"tick":1500,"microsPerQuarter":500000,"numerator":3,"denominator":8}
        ]}),
    );
    let plan = apply(
        &mut session,
        "first",
        "session.launchScene",
        json!({"sceneId":SCENE,"atTick":251,"quantum":"beat"}),
    );
    assert_eq!(plan["tick"], 960);
    assert_eq!(plan["sample"], 15_125);
    let stop = apply(
        &mut session,
        "scheduled-stop",
        "session.launchScene",
        json!({"sceneId":SECOND,"atTick":1000,"quantum":"bar"}),
    );
    assert_eq!(stop["tick"], 1500);
    assert_eq!(stop["changes"].as_array().unwrap().len(), 1);
    let replace = apply(
        &mut session,
        "replacement",
        "session.launchSlot",
        json!({
            "sceneId":SCENE,"trackId":TRACK,"atTick":1500,"quantum":"none"
        }),
    );
    assert_eq!(replace["tick"], 1500);
    assert_eq!(
        apply(&mut session, "view", "session.get", json!({"atTick":1500}))["tracks"][TRACK]["target"]
            ["kind"],
        "pattern"
    );
    apply(
        &mut session,
        "back",
        "session.backToArrangement",
        json!({"atTick":1750,"trackId":TRACK}),
    );
    assert_eq!(
        apply(
            &mut session,
            "arrangement",
            "session.get",
            json!({"atTick":1750})
        )["tracks"],
        json!({})
    );
    assert_eq!(acknowledged.borrow().len(), 4);

    apply(&mut session, "seek", "transport.seek", json!({"tick":1700}));
    apply(
        &mut session,
        "capture",
        "session.capture",
        json!({"sinceTick":1600,"clipIds":[CAPTURE]}),
    );
    let model = apply(&mut session, "model", "project.get", json!({}));
    assert_eq!(
        model["clips"][CAPTURE],
        json!({"trackId":TRACK,"patternId":PATTERN,
        "startTick":1600,"offsetTicks":100,"lengthTicks":100})
    );
    apply(&mut session, "undo", "project.undo", json!({}));
    assert!(
        apply(&mut session, "model", "project.get", json!({}))["clips"]
            .get(CAPTURE)
            .is_none()
    );
    assert_eq!(
        apply(&mut session, "live", "session.get", json!({"atTick":1700}))["tracks"][TRACK]["target"]
            ["kind"],
        "pattern"
    );
}

#[test]
fn two_hundred_generated_launch_sequences_match_a_reference_schedule() {
    let mut runner = TestRunner::new(Config {
        cases: 200,
        rng_seed: RngSeed::Fixed(0x5859_4e26),
        failure_persistence: None,
        ..Config::default()
    });
    runner
        .run(&vec((0u32..8, 0u8..4), 1..32), |operations| {
            let mut session = setup(Engine::default());
            let mut reference = [None; 8];
            for (index, (tick, op)) in operations.into_iter().enumerate() {
                let id = format!("launch-{index}");
                match op {
                    0 => {
                        apply(
                            &mut session,
                            &id,
                            "session.launchScene",
                            json!({"sceneId":SCENE,"atTick":tick,"quantum":"none"}),
                        );
                        reference[tick as usize] = Some("pattern");
                    }
                    1 => {
                        apply(
                            &mut session,
                            &id,
                            "session.stopTrack",
                            json!({"trackId":TRACK,"atTick":tick,"quantum":"none"}),
                        );
                        reference[tick as usize..].fill(None);
                        reference[tick as usize] = Some("stop");
                    }
                    2 => {
                        apply(
                            &mut session,
                            &id,
                            "session.backToArrangement",
                            json!({"trackId":TRACK,"atTick":tick}),
                        );
                        reference[tick as usize..].fill(None);
                        reference[tick as usize] = Some("arrangement");
                    }
                    _ => {
                        apply(
                            &mut session,
                            &id,
                            "session.launchSlot",
                            json!({"sceneId":SECOND,"trackId":SIDE,"atTick":tick,"quantum":"none"}),
                        );
                    }
                }
                for tick in 0..8 {
                    let expected = reference[..=tick]
                        .iter()
                        .rev()
                        .find_map(|value| *value)
                        .filter(|value| *value != "arrangement");
                    let state = apply(&mut session, "query", "session.get", json!({"atTick":tick}));
                    // The live query retains at most the first and latest marker
                    // of redundant inactive runs. Both mean no session clip plays.
                    assert_eq!(
                        state["tracks"][TRACK]["target"]["kind"] == "pattern",
                        expected == Some("pattern")
                    );
                    assert!(state["tracks"].get(SIDE).is_none());
                }
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn scenes_are_saved_and_migrated_separately_from_launch_state() {
    let dir = std::env::temp_dir().join(format!("xyn-scenes-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut session =
        setup(Engine::default()).with_project_store(RootedProjectStore::new(&dir).unwrap());
    for (id, route, args) in [
        (
            "rename",
            "scene.rename",
            json!({"sceneId":SECOND,"name":"Stop"}),
        ),
        (
            "reorder",
            "scene.reorder",
            json!({"sceneId":SECOND,"index":0}),
        ),
        (
            "clear",
            "slot.clear",
            json!({"sceneId":SECOND,"trackId":SIDE}),
        ),
        ("remove", "scene.remove", json!({"sceneId":SECOND})),
        ("undo", "project.undo", json!({})),
        (
            "play",
            "session.launchScene",
            json!({"sceneId":SCENE,"quantum":"none"}),
        ),
        ("save", "project.save", json!({"path":"session.json"})),
        (
            "open",
            "project.open",
            json!({"path":"session.json","readOnly":true}),
        ),
    ] {
        apply(&mut session, id, route, args);
    }
    let refusal = call(
        &mut session,
        "locked",
        "session.stopAll",
        json!({"quantum":"none"}),
    );
    assert_eq!(refusal.error.unwrap().code, ErrorCode::PermissionDenied);
    assert_eq!(
        apply(&mut session, "after", "session.get", json!({}))["tracks"],
        json!({})
    );
    let model = apply(&mut session, "project", "project.get", json!({}));
    assert_eq!(model["sceneOrder"], json!([SECOND, SCENE]));
    assert_eq!(model["scenes"][SECOND]["name"], "Stop");
    let mut legacy: Value =
        serde_json::from_slice(&std::fs::read(dir.join("session.json")).unwrap()).unwrap();
    assert_eq!(legacy["schemaVersion"], 16);
    legacy["schemaVersion"] = 8.into();
    let fields = legacy["project"].as_object_mut().unwrap();
    fields.remove("scenes");
    fields.remove("sceneOrder");
    std::fs::write(
        dir.join("legacy.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();
    apply(
        &mut session,
        "legacy",
        "project.open",
        json!({"path":"legacy.json"}),
    );
    assert_eq!(
        apply(&mut session, "migrated", "project.get", json!({}))["scenes"],
        json!({})
    );
    drop(session);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn schema_eight_at_the_legacy_limit_accepts_empty_scene_metadata() {
    const LEGACY_LIMIT: usize = 2 * 1024 * 1024;
    let folder = std::env::temp_dir().join(format!("xyn-schema8-budget-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let mut model: Value =
        serde_json::from_str(include_str!("fixtures/c2-schema7-budget.json")).unwrap();
    let mut remaining = LEGACY_LIMIT - serde_json::to_vec(&model).unwrap().len();
    let assets = model["assets"].as_object_mut().unwrap();
    for index in 0..1024 {
        let sha = format!("{index:064x}");
        let mut asset = json!({"path":"samples/x","sampleRate":48000,"frames":1});
        let overhead = sha.len()
            + 3
            + serde_json::to_vec(&asset).unwrap().len()
            + usize::from(!assets.is_empty());
        if remaining < overhead {
            break;
        }
        let width = (remaining - overhead).min(4000);
        asset["path"] = format!("samples/x{}", "x".repeat(width)).into();
        assets.insert(sha, asset);
        remaining -= overhead + width;
    }
    model["tracks"]["00000000-0000-0000-0000-000000000000"]["name"] =
        format!("Master{}", "x".repeat(remaining)).into();
    assert_eq!(serde_json::to_vec(&model).unwrap().len(), LEGACY_LIMIT);
    let checkpoint = folder.join("legacy.json");
    std::fs::write(
        &checkpoint,
        json!({"schemaVersion":8,"revision":0,"project":model}).to_string(),
    )
    .unwrap();
    let mut session = Session::new(Engine::default())
        .with_project_store(RootedProjectStore::new(&folder).unwrap());
    apply(
        &mut session,
        "open-limit",
        "project.open",
        json!({"path":"legacy.json"}),
    );
    apply(
        &mut session,
        "save-limit",
        "project.save",
        json!({"path":"legacy.json"}),
    );
    let saved: Value = serde_json::from_slice(&std::fs::read(&checkpoint).unwrap()).unwrap();
    assert_eq!(saved["project"]["scenes"], json!({}));
    assert_eq!(saved["project"]["sceneOrder"], json!([]));
    assert_eq!(saved["project"]["assets"], model["assets"]);
    apply(
        &mut session,
        "reopen-limit",
        "project.open",
        json!({"path":"legacy.json"}),
    );
    drop(session);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn deleting_a_track_discards_its_launches_through_undo_and_redo() {
    let mut session = setup(Engine::default());
    apply(
        &mut session,
        "side-slot",
        "slot.set",
        json!({"sceneId":SCENE,"trackId":SIDE,"content":{"kind":"pattern","patternId":PATTERN}}),
    );
    apply(
        &mut session,
        "play",
        "session.launchScene",
        json!({"sceneId":SCENE,"quantum":"none"}),
    );
    apply(
        &mut session,
        "remove",
        "track.remove",
        json!({"trackId":TRACK}),
    );
    apply(&mut session, "undo-remove", "project.undo", json!({}));
    let restored = apply(&mut session, "restored", "session.get", json!({}));
    apply(&mut session, "redo-remove", "project.redo", json!({}));
    apply(&mut session, "seek", "transport.seek", json!({"tick":240}));
    apply(
        &mut session,
        "capture",
        "session.capture",
        json!({"sinceTick":0,"clipIds":[CAPTURE]}),
    );
    let model = apply(&mut session, "project", "project.get", json!({}));
    assert_eq!(model["clips"][CAPTURE]["trackId"], SIDE);
    assert!(restored["tracks"].get(TRACK).is_none());
}

fn audio_fixture(test: &str, rate: u32) -> (std::path::PathBuf, Session<Engine>) {
    use sha2::{Digest, Sha256};
    const SOURCE: &str = "00000000-0000-4000-8000-000000000007";
    let dir = std::env::temp_dir().join(format!("xyn-scene-audio-{test}-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let sample = b"mock-audio-fixture";
    std::fs::write(dir.join("source.wav"), sample).unwrap();
    let hash = format!("{:x}", Sha256::digest(sample));
    let mut session =
        setup(Engine::default()).with_project_store(RootedProjectStore::new(&dir).unwrap());
    apply(
        &mut session,
        "asset",
        "asset.register",
        json!({"sha256":hash,"path":"source.wav","sampleRate":rate,"frames":100_000}),
    );
    apply(
        &mut session,
        "source",
        "audioClip.place",
        json!({
            "clipId":SOURCE,"trackId":TRACK,"assetSha256":hash,"startSample":60_000,
            "offsetSamples":150,"lengthSamples":2000
        }),
    );
    apply(
        &mut session,
        "audio-slot",
        "slot.set",
        json!({
            "sceneId":SECOND,"trackId":TRACK,"content":{"kind":"audioClip","clipId":SOURCE}
        }),
    );
    (dir, session)
}

#[test]
fn capture_uses_bounds_acknowledged_at_launch_before_source_trim() {
    const SOURCE: &str = "00000000-0000-4000-8000-000000000007";
    let (dir, mut session) = audio_fixture("trim", 48_000);
    apply(
        &mut session,
        "launch",
        "session.launchScene",
        json!({"sceneId":SECOND,"quantum":"none"}),
    );
    apply(
        &mut session,
        "trim",
        "audioClip.trim",
        json!({"clipId":SOURCE,"offsetSamples":400,"lengthSamples":900}),
    );
    apply(&mut session, "seek", "transport.seek", json!({"tick":100}));
    apply(
        &mut session,
        "capture",
        "session.capture",
        json!({"sinceTick":0,"clipIds":[CAPTURE]}),
    );
    let model = apply(&mut session, "project", "project.get", json!({}));
    assert_eq!(model["audioClips"][CAPTURE]["offsetSamples"], 150);
    assert_eq!(model["audioClips"][CAPTURE]["lengthSamples"], 2000);
    drop(session);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mixed_capture_rounds_audio_inward_at_fractional_sample_boundaries() {
    let (dir, mut session) = audio_fixture("rounding", 44_100);
    let before = "00000000-0000-4000-8000-000000000008";
    let after = "00000000-0000-4000-8000-000000000009";
    for (index, scene, tick) in [(0, SCENE, 0), (1, SECOND, 1), (2, SCENE, 2)] {
        apply(
            &mut session,
            &format!("launch-{index}"),
            "session.launchScene",
            json!({"sceneId":scene,"atTick":tick,"quantum":"none"}),
        );
    }
    apply(&mut session, "seek", "transport.seek", json!({"tick":3}));
    apply(
        &mut session,
        "capture",
        "session.capture",
        json!({"sinceTick":0,"clipIds":[before,CAPTURE,after]}),
    );
    let model = apply(&mut session, "project", "project.get", json!({}));
    let clip = &model["audioClips"][CAPTURE];
    assert_eq!(clip["startSample"], 23);
    assert_eq!(clip["lengthSamples"], 22);
    assert_eq!(model["clips"][before]["lengthTicks"], 1);
    assert_eq!(model["clips"][after]["startTick"], 2);
    drop(session);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fractional_launch_capture_preserves_the_first_source_sample() {
    const SOURCE: &str = "00000000-0000-4000-8000-000000000007";
    for (source_length, since_tick, arrangement_start, source_skip) in
        [(2000, 0, 23, 0), (1, 0, 23, 0), (2000, 2, 46, 22)]
    {
        let (dir, mut session) = audio_fixture("fractional-launch", 44_100);
        apply(
            &mut session,
            "size",
            "audioClip.trim",
            json!({"clipId":SOURCE,"offsetSamples":150,"lengthSamples":source_length}),
        );
        apply(
            &mut session,
            "launch",
            "session.launchScene",
            json!({"sceneId":SECOND,"atTick":1,"quantum":"none"}),
        );
        apply(&mut session, "seek", "transport.seek", json!({"tick":100}));
        apply(
            &mut session,
            "capture",
            "session.capture",
            json!({"sinceTick":since_tick,"clipIds":[CAPTURE]}),
        );
        let model = apply(&mut session, "project", "project.get", json!({}));
        let clip = &model["audioClips"][CAPTURE];
        assert_eq!(clip["startSample"], arrangement_start);
        assert_eq!(clip["offsetSamples"], 150 + source_skip);
        assert_eq!(clip["lengthSamples"], source_length - source_skip);
        drop(session);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn capture_preserves_launched_fade_anchors_in_journal_and_after_trim() {
    const SOURCE: &str = "00000000-0000-4000-8000-000000000007";
    let (dir, mut session) = audio_fixture("fades", 48_000);
    let fades = json!({"fadeIn":{"lengthSamples":300,"curve":"equalPower"},
        "fadeOut":{"lengthSamples":400,"curve":"linear"}});
    let mut fade = fades.clone();
    fade["clipId"] = SOURCE.into();
    apply(&mut session, "fades", "audioClip.fade", fade);
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"base.json"}),
    );
    apply(
        &mut session,
        "launch",
        "session.launchScene",
        json!({"sceneId":SECOND,"quantum":"none"}),
    );
    apply(
        &mut session,
        "clear-fades",
        "audioClip.fade",
        json!({"clipId":SOURCE}),
    );
    apply(&mut session, "seek", "transport.seek", json!({"tick":100}));
    apply(
        &mut session,
        "capture",
        "session.capture",
        json!({"sinceTick":4,"clipIds":[CAPTURE]}),
    );
    let model = apply(&mut session, "project", "project.get", json!({}));
    let mut wanted = fades;
    wanted["startSample"] = 150.into();
    wanted["endSample"] = 2150.into();
    assert_eq!(model["audioClips"][CAPTURE]["fades"], wanted);
    assert_eq!(model["audioClips"][CAPTURE]["offsetSamples"], 250);
    drop(session);
    let mut reopened =
        Session::new(Engine::default()).with_project_store(RootedProjectStore::new(&dir).unwrap());
    apply(
        &mut reopened,
        "reopen",
        "project.open",
        json!({"path":"base.json"}),
    );
    assert_eq!(
        apply(&mut reopened, "recovered", "project.get", json!({}))["audioClips"][CAPTURE]["fades"],
        wanted
    );
    drop(reopened);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn timeline_edits_round_trip_and_seek_to_a_marker() {
    let dir = std::env::temp_dir().join(format!("xyn-markers-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut session =
        setup(Engine::default()).with_project_store(RootedProjectStore::new(&dir).unwrap());
    apply(
        &mut session,
        "save-legacy",
        "project.save",
        json!({"path":"song.json"}),
    );
    let checkpoint = dir.join("song.json");
    let mut legacy: Value = serde_json::from_slice(&std::fs::read(&checkpoint).unwrap()).unwrap();
    legacy["schemaVersion"] = 11.into();
    std::fs::write(&checkpoint, serde_json::to_vec(&legacy).unwrap()).unwrap();
    apply(
        &mut session,
        "legacy",
        "project.open",
        json!({"path":"song.json"}),
    );
    for (id, route, args) in [
        (
            "set",
            "loop.set",
            json!({"startTick":100,"endTick":400,"enabled":true}),
        ),
        ("clear", "loop.clear", json!({})),
        ("undo-clear", "project.undo", json!({})),
        (
            "one",
            "marker.add",
            json!({"markerId":SCENE,"tick":300,"name":"Later"}),
        ),
        (
            "two",
            "marker.add",
            json!({"markerId":SECOND,"tick":100,"name":"Early"}),
        ),
        (
            "rename",
            "marker.rename",
            json!({"markerId":SCENE,"name":"Verse"}),
        ),
        ("move", "marker.move", json!({"markerId":SCENE,"tick":80})),
        ("remove", "marker.remove", json!({"markerId":SECOND})),
        ("undo", "project.undo", json!({})),
        ("redo", "project.redo", json!({})),
        ("undo-again", "project.undo", json!({})),
    ] {
        apply(&mut session, id, route, args);
    }
    assert_eq!(
        apply(
            &mut session,
            "seek-marker",
            "transport.seek",
            json!({"markerId":SCENE})
        )["positionTicks"],
        80
    );
    let model = apply(&mut session, "model", "project.get", json!({}));
    assert_eq!(model["loop"]["enabled"], true);
    assert_eq!(model["markers"][0]["name"], "Verse");
    assert_eq!(model["markers"][1]["tick"], 100);
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"song.json"}),
    );
    drop(session);
    let mut session =
        Session::new(Engine::default()).with_project_store(RootedProjectStore::new(&dir).unwrap());
    apply(
        &mut session,
        "reopen",
        "project.open",
        json!({"path":"song.json"}),
    );
    let reopened = apply(&mut session, "model", "project.get", json!({}));
    assert_eq!(reopened["markers"], model["markers"]);
    assert_eq!(reopened["loop"], model["loop"]);
    drop(session);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn meter_bars_count_across_meter_changes_and_keep_fixed_bar() {
    let mut session = setup(Engine::default());
    apply(
        &mut session,
        "map",
        "tempoMap.set",
        json!({"points":[
            {"tick":0,"microsPerQuarter":500000,"numerator":4,"denominator":4},
            {"tick":6720,"microsPerQuarter":600000,"numerator":4,"denominator":4}
        ]}),
    );
    apply(
        &mut session,
        "meter",
        "tempoMap.setMeter",
        json!({"tick":0,"numerator":7,"denominator":8}),
    );
    apply(
        &mut session,
        "meter-clip",
        "clip.place",
        json!({"trackId":TRACK,"patternId":PATTERN,"clipId":CAPTURE,"barInMeter":3}),
    );
    apply(
        &mut session,
        "fixed-clip",
        "clip.place",
        json!({"trackId":SIDE,"patternId":PATTERN,"clipId":SECOND,"bar":3}),
    );
    let model = apply(&mut session, "model", "project.get", json!({}));
    assert_eq!(model["clips"][CAPTURE]["startTick"], 10560);
    assert_eq!(model["clips"][SECOND]["startTick"], 11520);
    assert_eq!(model["tempoMap"][1]["microsPerQuarter"], 600000);
}
