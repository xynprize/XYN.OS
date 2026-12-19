use serde_json::{Value, json};
use xyn_control::{EngineControl, Session};
use xyn_protocol::{
    Command, Error, ErrorCode, PluginManifest, Request, Response, Status, TransportCommand,
    TransportState, tool_request,
};
use xyn_script::{Bindings, PluginBinding, lower};

const COMPRESSOR: &str = include_str!("../../xyn-control/tests/manifests/orbit-compressor.json");
const EQ: &str = include_str!("../../xyn-control/tests/manifests/prism-eq.json");
const COMPRESSOR_ID: &str = "fixture:orbit-compressor";
const EQ_ID: &str = "fixture:prism-eq";

#[derive(Debug, Default)]
struct MockEngine {
    transport: TransportState,
}

impl EngineControl for MockEngine {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }
    fn apply_transaction(&mut self, _: &[Command]) -> Result<(), (Option<usize>, Error)> {
        Ok(())
    }
    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }
    fn transport(&mut self, action: TransportCommand) -> Result<TransportState, Error> {
        let TransportCommand::SetTempo(bpm) = action else {
            panic!("unexpected transport action");
        };
        self.transport.bpm = bpm;
        Ok(self.transport)
    }
}

fn uuid(number: usize) -> String {
    format!("00000000-0000-4000-8000-{number:012}")
}

fn snapshot(session: &mut Session<MockEngine>) -> Response {
    session.dispatch(tool_request(
        "snapshot".into(),
        "project.get".into(),
        json!({}),
        None,
    ))
}

fn direct(
    session: &mut Session<MockEngine>,
    request: &str,
    command: &str,
    args: Value,
) -> Response {
    session.dispatch(tool_request(request.into(), command.into(), args, None))
}

fn transaction(edits: Vec<Value>, revision: u64) -> Request {
    let mut request = tool_request(
        "direct-batch".into(),
        "project.transaction".into(),
        json!({"commands":edits}),
        Some(revision),
    );
    request.transaction_id = Some("direct-batch".into());
    request
}

fn setup() -> (Session<MockEngine>, Bindings) {
    let mut session = Session::new(MockEngine::default());
    let mut bindings = Bindings {
        default_compressor: Some("comp".into()),
        ..Bindings::default()
    };
    for (slot, number, name) in [(2, 1, "Kick"), (8, 2, "Drum bus")] {
        let reply = direct(
            &mut session,
            &format!("track-{number}"),
            "track.create",
            json!({"trackId":uuid(number),"name":name}),
        );
        assert_eq!(reply.status, Status::Applied);
        bindings.channels.insert(slot, uuid(number));
    }
    for (alias, fixture) in [("comp", COMPRESSOR), ("egg", EQ)] {
        let manifest: PluginManifest = serde_json::from_str(fixture).unwrap();
        session
            .register_plugin_manifest(manifest.clone(), "1.0.0")
            .unwrap();
        bindings.plugins.insert(
            alias.into(),
            PluginBinding {
                plugin_id: manifest.plugin_id.clone(),
                manifest: Some(manifest),
            },
        );
    }
    (session, bindings)
}

fn script(source: &str, snapshot: &Response, bindings: &Bindings, request: &str) -> Request {
    let mut serial = 100..;
    lower(source, snapshot, bindings, request.into(), || {
        uuid(serial.next().unwrap())
    })
    .unwrap()
}

#[test]
fn track_alias_keeps_the_existing_route_method() {
    let (mut session, bindings) = setup();
    let before = snapshot(&mut session);
    let aliased = script(
        "let track = channel2; track.route(channel8)",
        &before,
        &bindings,
        "alias",
    );
    let direct = script("channel2.route(channel8)", &before, &bindings, "direct");
    assert_eq!(aliased.args, direct.args);
    let response = session.dispatch(aliased);
    assert_eq!(response.status, Status::Applied, "{response:?}");
}

#[test]
fn script_and_direct_control_edits_build_the_same_kick_channel_in_one_undo_record() {
    let (mut session, bindings) = setup();
    let before = snapshot(&mut session);
    let (mut api, _) = setup();
    let text = r#"
ch2 vol -6
ch2 add egg
channel2.fx[1].replace(egg)
channel2.insert(egg)
channel2.fx.remove(2)
channel2.compress(threshold=-24db, ratio=5:1, mix=100%)
channel2.route(mixer[8])
channel3 = channel2.except(comp)
channel4 = channel3
"#;
    let request = script(text, &before, &bindings, "script");
    assert_eq!(request.command, "project.transaction");
    assert_eq!(request.expected_revision, Some(2));
    let applied = session.dispatch(request);
    assert_eq!(applied.status, Status::Applied, "{applied:?}");
    assert_eq!(applied.revision, 3);

    let (kick, bus) = (uuid(1), uuid(2));
    let item = |command, args| json!({"command":command,"args":args});
    let fx_add = |id, plugin| {
        item(
            "fx.add",
            json!({"trackId":kick,"instanceId":uuid(id),"pluginId":plugin}),
        )
    };
    let fx_remove = |id| item("fx.remove", json!({"trackId":kick,"instanceId":uuid(id)}));
    let param = |parameter, value| {
        item(
            "fx.setParam",
            json!({
                "trackId":kick,"instanceId":uuid(103),"parameterId":parameter,"value":value
            }),
        )
    };
    let route = |id, from| {
        item(
            "route.connect",
            json!({
                "routeId":uuid(id),"source":{"kind":"track","trackId":from,"channel":0},
                "destination":{"kind":"track","trackId":bus,"channel":0}
            }),
        )
    };
    let reference = api.dispatch(transaction(vec![
        item("track.set", json!({"trackId":kick,"gainDb":-6})),
        fx_add(100, EQ_ID), fx_remove(100), fx_add(101, EQ_ID), fx_add(102, EQ_ID), fx_remove(102),
        fx_add(103, COMPRESSOR_ID), param("threshold", 0.5), param("ratio", 0.5), param("mix", 1.0),
        route(104, &kick),
        item("track.clone", json!({"sourceTrackId":kick,"newTrackId":uuid(105),
            "instanceIds":{(uuid(101)):uuid(106)},"routeIds":{(uuid(104)):uuid(107)},"exceptInstanceIds":[uuid(103)]})),
        item("track.clone", json!({"sourceTrackId":uuid(105),"newTrackId":uuid(108),
            "instanceIds":{(uuid(106)):uuid(109)},"routeIds":{(uuid(107)):uuid(110)}})),
    ], 2));
    assert_eq!(reference.status, Status::Applied, "{reference:?}");
    let result = snapshot(&mut session).result.unwrap();
    assert_eq!(snapshot(&mut api).result.unwrap(), result);
    assert_eq!(result["undoDepth"], 3);
    assert_eq!(
        direct(&mut session, "undo", "project.undo", json!({})).status,
        Status::Applied
    );
    let undone = snapshot(&mut session).result.unwrap();
    assert_eq!(undone["tracks"], before.result.unwrap()["tracks"]);
    assert_eq!(undone["routes"], json!({}));
}

#[test]
fn scripts_reject_mixed_transport_and_keep_failed_transactions_atomic() {
    let (mut session, bindings) = setup();
    let before = snapshot(&mut session);
    let mixed = lower(
        "ch2 vol -6\nbpm 140",
        &before,
        &bindings,
        "mixed".into(),
        || uuid(100),
    )
    .unwrap_err();
    assert!(mixed.message.contains("submitted alone"));
    assert_eq!(mixed.span.start, 11);
    for source in ["bpm 140", "bpm = 140"] {
        let request = script(source, &before, &bindings, "tempo");
        assert_eq!(request.command, "transport.setTempo");
        assert_eq!(request.args["bpm"], 140.0);
        assert!(request.transaction_id.is_none());
    }
    let invalid = script(
        "ch2 add egg\nchannel2.compress(threshold=5Hz)",
        &before,
        &bindings,
        "invalid",
    );
    let result = session.dispatch(invalid);
    assert_eq!(result.error.unwrap().code, ErrorCode::InvalidArgument);
    assert_eq!(result.revision, before.revision);
    assert_eq!(snapshot(&mut session).result, before.result);
    let tempo = session.dispatch(script("bpm 140", &before, &bindings, "tempo"));
    assert_eq!(tempo.status, Status::Applied);
    assert_eq!(tempo.result.unwrap()["bpm"], 140.0);
    assert_eq!(snapshot(&mut session).result.unwrap()["undoDepth"], 2);
}

#[test]
fn aliases_and_calls_match_and_limits_reject_unavailable_operations() {
    let (mut session, bindings) = setup();
    let before = snapshot(&mut session);
    assert_eq!(
        script("ch2 add egg", &before, &bindings, "edit"),
        script("channel2.fx.add(egg)", &before, &bindings, "edit")
    );
    assert_eq!(
        script("ch2 add egg", &before, &bindings, "edit"),
        script("channel2.insert(egg)", &before, &bindings, "edit")
    );
    for source in [
        "sample(\"/tmp/kick.wav\")",
        "ch2 add \"/tmp/plugin\"",
        "channel2 = channel8",
    ] {
        assert!(lower(source, &before, &bindings, "bad".into(), || uuid(100)).is_err());
    }
    let over_limit = "ch2 vol -6\n".repeat(33);
    assert!(
        lower(&over_limit, &before, &bindings, "limit".into(), || uuid(
            100
        ))
        .unwrap_err()
        .message
        .contains("statement limit")
    );
    let over_commands = "channel2.compress(threshold=-24db, ratio=5:1, mix=100%)\n".repeat(11);
    assert!(
        lower(&over_commands, &before, &bindings, "limit".into(), || uuid(
            100
        ))
        .unwrap_err()
        .message
        .contains("command limit")
    );
    let stale = script("ch2 vol -6", &before, &bindings, "stale");
    let reply = direct(
        &mut session,
        "intervening-edit",
        "track.set",
        json!({"trackId":uuid(1),"arm":true}),
    );
    assert_eq!(reply.status, Status::Applied);
    assert_eq!(
        session.dispatch(stale).error.unwrap().code,
        ErrorCode::RevisionConflict
    );
}

#[test]
fn arrangement_statements_apply_together_through_the_mock_service() {
    use std::fs;
    use xyn_control::storage::RootedProjectStore;
    let root = std::env::temp_dir().join(format!("xyn-script-arrangement-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    fs::write(root.join("kick.raw"), b"abc").unwrap();
    let (session, bindings) = setup();
    let mut session = session.with_project_store(RootedProjectStore::new(&root).unwrap());
    assert_eq!(
        direct(
            &mut session,
            "asset",
            "asset.register",
            json!({
                "sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
                "path":"kick.raw","sampleRate":48000,"frames":300
            })
        )
        .status,
        Status::Applied
    );
    let source = format!(
        r#"
bus "Room"
let plate = bus("Plate")
ch2 send "Room"
Kick.send(plate, -6db, preFader)
send("{}").sendSet(-12db, postFader)
send("{}").sendRemove()
sample("kick.raw").place(Kick, 0samples, 0samples, 240samples)
clip("{}").trim(10samples, 200samples)
clip("{}").fade(30samples, 10samples, equalPower)
clip("{}").split(80samples)
Kick.insert(comp)
Kick.fx[1].automate(threshold, linear, [[0, -24db], [960, 0.75]])
Kick.automate(step, [[0, -144db], [960, 1]])
Kick.clearAutomation()
"#,
        uuid(103),
        uuid(102),
        uuid(104),
        uuid(104),
        uuid(104)
    );
    let before = snapshot(&mut session);
    let request = script(&source, &before, &bindings, "arrange");
    let reply = session.dispatch(request);
    assert_eq!(reply.status, Status::Applied, "{reply:?}");
    assert_eq!(reply.revision, before.revision + 1);
    let result = snapshot(&mut session).result.unwrap();
    assert_eq!(result["sends"][uuid(103)]["gainDb"], -12.0);
    assert!(result["sends"].get(uuid(102)).is_none());
    assert_eq!(result["audioClips"][uuid(105)]["lengthSamples"], 80);
    assert_eq!(result["audioClips"][uuid(106)]["offsetSamples"], 90);
    assert_eq!(
        result["audioClips"][uuid(106)]["fades"]["fadeIn"]["curve"],
        "equalPower"
    );
    assert_eq!(
        result["automationLanes"][format!("fx:{}:threshold", uuid(107))]["points"][0]["value"],
        0.5
    );
    assert_eq!(
        direct(&mut session, "undo", "project.undo", json!({})).status,
        Status::Applied
    );
    let after = snapshot(&mut session).result.unwrap();
    for key in ["tracks", "sends", "audioClips", "automationLanes"] {
        assert_eq!(after[key], before.result.as_ref().unwrap()[key]);
    }
    assert!(
        lower(
            "let master = channel2\nmaster.insert(egg)",
            &before,
            &bindings,
            "reserved".into(),
            String::new
        )
        .unwrap_err()
        .message
        .contains("built-in")
    );
}

#[test]
fn aliases_resolve_ascii_case_insensitively_before_track_names() {
    let (mut session, bindings) = setup();
    let before = snapshot(&mut session);
    let request = script(
        "let KICK = channel8\nkick.compress(threshold=-24db)",
        &before,
        &bindings,
        "alias",
    );
    assert_eq!(session.dispatch(request).status, Status::Applied);
    let after = snapshot(&mut session).result.unwrap();
    assert_eq!(after["tracks"][uuid(1)]["effects"], json!({}));
    assert_eq!(
        after["tracks"][uuid(2)]["effects"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn aliases_reject_names_that_differ_only_by_ascii_case() {
    let (mut session, bindings) = setup();
    let duplicate = lower(
        "let KICK = channel8\nlet kick = channel2\nkick.compress(threshold=-24db)",
        &snapshot(&mut session),
        &bindings,
        "duplicate".into(),
        || uuid(100),
    )
    .unwrap_err();
    assert!(duplicate.message.contains("track alias is already bound"));
}

#[test]
fn quoted_track_references_prefer_ids_and_require_exact_unique_labels() {
    let (mut session, bindings) = setup();
    direct(
        &mut session,
        "lowercase",
        "track.create",
        json!({"trackId":uuid(3),"name":"kick"}),
    );
    let before = snapshot(&mut session);
    for (slot, name, id) in [
        (2, "Drum bus".into(), uuid(2)),
        (2, uuid(2), uuid(2)),
        (8, "Kick".into(), uuid(1)),
        (8, "kick".into(), uuid(3)),
    ] {
        let request = script(
            &format!(r#"channel{slot}.route("{name}")"#),
            &before,
            &bindings,
            "lookup",
        );
        assert_eq!(
            request.args["commands"][0]["args"]["destination"]["trackId"],
            id
        );
    }
    direct(
        &mut session,
        "remove",
        "track.remove",
        json!({"trackId":uuid(1)}),
    );
    let unknown = lower(
        r#"channel8.route("Kick")"#,
        &snapshot(&mut session),
        &bindings,
        "missing".into(),
        || uuid(100),
    )
    .unwrap_err();
    assert!(unknown.message.contains("unknown track"));
    direct(
        &mut session,
        "duplicate",
        "track.create",
        json!({"trackId":uuid(4),"name":"kick"}),
    );
    let duplicate = lower(
        r#"channel8.route("kick")"#,
        &snapshot(&mut session),
        &bindings,
        "dup".into(),
        || uuid(100),
    )
    .unwrap_err();
    assert!(duplicate.message.contains("ambiguous track"));
}

#[test]
fn indexed_mixer_automation_sets_and_clears_track_gain() {
    let (mut session, bindings) = setup();
    for (request_id, source, present) in [
        ("enable", "mixer[2].automate(step, [[0, 0.5]])", true),
        ("clear", "mixer[2].clearAutomation()", false),
    ] {
        let before = snapshot(&mut session);
        let reply = session.dispatch(script(source, &before, &bindings, request_id));
        assert_eq!(reply.status, Status::Applied, "{reply:?}");
        let model = snapshot(&mut session).result.unwrap();
        assert_eq!(
            model["automationLanes"].as_object().unwrap().len(),
            usize::from(present)
        );
        if present {
            let lane = model["automationLanes"]
                .as_object()
                .unwrap()
                .values()
                .next()
                .unwrap();
            assert_eq!(lane["target"]["kind"], "trackGain");
        }
    }
}

#[test]
fn sends_resolve_bus_names_independently_of_audio_track_names() {
    let (mut session, bindings) = setup();
    let bus = uuid(51);
    let track = uuid(52);
    for (route, id) in [("bus.create", &bus), ("track.create", &track)] {
        let reply = direct(
            &mut session,
            route,
            route,
            json!({"trackId":id,"name":"Room"}),
        );
        assert_eq!(reply.status, Status::Applied, "{reply:?}");
    }
    let before = snapshot(&mut session);
    let reply = session.dispatch(script(r#"ch2 send "Room""#, &before, &bindings, "room"));
    assert_eq!(reply.status, Status::Applied, "{reply:?}");
    let model = snapshot(&mut session).result.unwrap();
    assert_eq!(
        model["sends"].as_object().unwrap().values().next().unwrap()["targetBusId"],
        bus
    );

    let by_id = format!(r#"ch2 send "{track}""#);
    let error = lower(&by_id, &before, &bindings, "audio-id".into(), || uuid(99)).unwrap_err();
    assert!(error.message.contains("must be a bus"));
    let reply = direct(
        &mut session,
        "another-bus",
        "bus.create",
        json!({"trackId":uuid(53),"name":"Room"}),
    );
    assert_eq!(reply.status, Status::Applied, "{reply:?}");
    let error = lower(
        r#"ch2 send "Room""#,
        &snapshot(&mut session),
        &bindings,
        "two".into(),
        || uuid(99),
    )
    .unwrap_err();
    assert!(error.message.contains("ambiguous"));
}

#[test]
fn quick_note_forms_share_one_mock_service_transaction() {
    let (mut session, bindings) = setup();
    let pattern = uuid(54);
    let note = uuid(55);
    let reply = direct(
        &mut session,
        "verse",
        "pattern.create",
        json!({"patternId":pattern,"name":"Verse"}),
    );
    assert_eq!(reply.status, Status::Applied);
    let source = format!(
        "notes Verse add(\"{note}\", 101, 100, 60, 96)\nnotes Verse move(\"{note}\", 10, -1)\nnotes Verse quantize(\"{note}\", 120, 100)\nnotes Verse transpose([\"{note}\"], 2)"
    );
    let before = snapshot(&mut session);
    let reply = session.dispatch(script(&source, &before, &bindings, "notes"));
    assert_eq!(reply.status, Status::Applied, "{reply:?}");
    let after = snapshot(&mut session);
    assert_eq!(after.revision, before.revision + 1);
    assert_eq!(
        after.result.unwrap()["patterns"][pattern]["notes"][0],
        json!({
            "noteId":note,"startTick":120,"lengthTicks":100,"pitch":61,"velocity":96
        })
    );
}

#[test]
fn a_track_named_notes_keeps_ordinary_member_calls() {
    let (mut session, bindings) = setup();
    let track = uuid(55);
    let reply = direct(
        &mut session,
        "notes-track",
        "track.create",
        json!({"trackId":track,"name":"notes"}),
    );
    assert_eq!(reply.status, Status::Applied);
    let before = snapshot(&mut session);
    let reply = session.dispatch(script("notes.insert(egg)", &before, &bindings, "insert"));
    assert_eq!(reply.status, Status::Applied, "{reply:?}");
    let after = snapshot(&mut session).result.unwrap();
    assert_eq!(
        after["tracks"][track]["effectChain"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_reopened_bundle_keeps_the_original_sample_selector() {
    use xyn_control::storage::RootedProjectStore;
    let folder = std::env::temp_dir().join(format!("xyn-script-bundle-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("kick.raw"), b"data").unwrap();
    let hash = "3a6eb0790f39ac87c94f3856b2dd2c5d110e6811602261a9a923d3bb23adc8b7";
    let (session, bindings) = setup();
    let mut session = session.with_project_store(RootedProjectStore::new(&folder).unwrap());
    for (id, command, args) in [
        (
            "asset",
            "asset.register",
            json!({"sha256":hash,"path":"kick.raw","sampleRate":48000,"frames":256}),
        ),
        ("export", "project.saveAs", json!({"path":"Song.xyn"})),
        ("reopen", "project.open", json!({"path":"Song.xyn"})),
        ("reexport", "project.saveAs", json!({"path":"Copy.xyn"})),
        ("reopen-copy", "project.open", json!({"path":"Copy.xyn"})),
    ] {
        let reply = direct(&mut session, id, command, args);
        assert_eq!(reply.status, Status::Applied, "{reply:?}");
    }
    std::fs::remove_file(folder.join("kick.raw")).unwrap();
    let before = snapshot(&mut session);
    let source = r#"sample("kick.raw").place(Kick, 0samples, 0samples, 240samples)"#;
    let lowered = lower(source, &before, &bindings, "lay-sample".into(), || {
        uuid(101)
    });
    let result = lowered.map(|request| session.dispatch(request));
    drop(session);
    std::fs::remove_dir_all(folder).unwrap();
    let reply = result.unwrap();
    assert_eq!(reply.status, Status::Applied, "{reply:?}");
    assert_eq!(
        before.result.unwrap()["assets"][hash]["path"],
        format!("assets/{hash}")
    );
}

#[test]
fn loop_set_takes_bare_and_quoted_booleans() {
    let (mut session, bindings) = setup();
    for (source, enabled) in [
        ("loop.set(0, 3840, true)", true),
        ("loop.set(0, 3840, false)", false),
        ("loop.set(0, 1920, \"true\")", true),
    ] {
        let request = script(source, &snapshot(&mut session), &bindings, source);
        assert_eq!(request.command, "project.transaction", "{source}");
        let edit = &request.args["commands"][0];
        assert_eq!(edit.to_string().matches("loop.set").count(), 1, "{edit}");
        assert_eq!(
            edit.pointer("/args/enabled"),
            Some(&json!(enabled)),
            "{edit}"
        );
        assert_eq!(
            session.dispatch(request).status,
            Status::Applied,
            "{source}"
        );
    }
}

#[test]
fn instrument_set_sample_names_the_track_and_the_asset() {
    let (mut session, bindings) = setup();
    let hash = "c".repeat(64);
    let source = format!("instrument.setSample(Kick, \"{hash}\")");
    let request = script(&source, &snapshot(&mut session), &bindings, "set-sample");
    let edit = &request.args["commands"][0];
    assert_eq!(edit["command"], "instrument.setSample", "{edit}");
    assert_eq!(edit["args"], json!({"trackId":uuid(1),"asset":hash}));
    // Kick is an audio track: the session refuses, the script layer does not guess.
    let reply = session.dispatch(request);
    assert_eq!(reply.status, Status::Failed);
}

#[test]
fn clip_script_forms_lower_to_the_native_edit_routes() {
    let (mut session, bindings) = setup();
    let clip = uuid(42);
    for (source, route, args) in [
        (
            format!("clip.move(\"{clip}\", 960, channel2)"),
            "clip.move",
            json!({"clipId":clip,"startTick":960,"trackId":uuid(1)}),
        ),
        (
            format!("clip.resize(\"{clip}\", offsetTicks=5, lengthTicks=null)"),
            "clip.resize",
            json!({"clipId":clip,"offsetTicks":5,"lengthTicks":null}),
        ),
        (
            format!("clip.remove(\"{clip}\")"),
            "clip.remove",
            json!({"clipId":clip}),
        ),
        (
            format!("audioClip.move(\"{clip}\", 4800, channel2)"),
            "audioClip.move",
            json!({"clipId":clip,"startSample":4800,"trackId":uuid(1)}),
        ),
    ] {
        let request = script(&source, &snapshot(&mut session), &bindings, &source);
        assert_eq!(
            request.args["commands"][0],
            json!({"command":route,"args":args}),
            "{source}"
        );
    }
}

#[test]
fn mixer_track_forms_lower_and_apply_together() {
    let (mut session, bindings) = setup();
    let request = script(
        r##"
let vocals = track.create("Vocals", colour="#BC5577", displayOrder=-3)
track.setInput(vocals, 1, 4)
track.reorder(channel8, vocals, channel2)
"##,
        &snapshot(&mut session),
        &bindings,
        "new-strip",
    );
    let id = uuid(100);
    assert_eq!(
        request.args["commands"],
        json!([
            {"command":"track.create","args":{"trackId":id,"name":"Vocals","colour":"#BC5577","displayOrder":-3}},
            {"command":"track.setInput","args":{"trackId":id,"input":{"kind":"hardware","channels":[1,4]}}},
            {"command":"track.reorder","args":{"trackIds":[uuid(2),id,uuid(1)]}}
        ])
    );
    let reply = session.dispatch(request);
    assert_eq!(reply.status, Status::Applied, "{reply:?}");
    let view = snapshot(&mut session).result.unwrap();
    assert_eq!(view["tracks"][&id]["colour"], "#BC5577");
    assert_eq!(view["tracks"][&id]["displayOrder"], 1);
    assert_eq!(view["tracks"][&id]["input"]["channels"], json!([1, 4]));
}
