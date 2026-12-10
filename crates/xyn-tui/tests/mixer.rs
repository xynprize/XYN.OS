use std::{
    fs,
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use serde_json::{Value, json};
use xyn_cli::SocketClient;
use xyn_control::{
    EngineControl, Session,
    storage::RootedProjectStore,
    unix::{LocalListener, serve_client},
};
use xyn_protocol::{Command, Error, Status, tool_request};
use xyn_tui::{Action, Mixer};

const TRACK: &str = "00000000-0000-4000-8000-000000000001";

struct Mock;
impl EngineControl for Mock {
    fn has_plugin_descriptor(&self, _: &str) -> bool {
        true
    }

    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }

    fn apply_transaction(&mut self, _: &[Command]) -> Result<(), (Option<usize>, Error)> {
        Ok(())
    }

    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }
}

#[test]
fn mixer_socket_actions_match_the_same_native_edits() {
    let root = std::env::temp_dir().join(format!("xyn-tui-mixer-{}", std::process::id()));
    let listener = LocalListener::bind(&root).unwrap();
    let socket = listener.path().to_owned();
    // Schema 6 did not have mute state.
    fs::write(root.join("legacy.json"), json!({"schemaVersion":6,"revision":1,"project":{
        "tracks":{
            (TRACK):{"kind":"audio","name":"Drums","armed":false,"gainDb":0,"effects":{},"effectChain":[]},
            "00000000-0000-0000-0000-000000000000":{"kind":"master","name":"Master","armed":false,"gainDb":0,"effects":{},"effectChain":[]}
        },
        "patterns":{},"clips":{},"routes":{},"sends":{},"assets":{},"audioClips":{},
        "tempoMap":xyn_protocol::TempoMap::default(),"automationLanes":{}
    }}).to_string()).unwrap();
    let storage = RootedProjectStore::new(&root).unwrap();
    let exit = Arc::new(AtomicBool::new(false));
    let worker_exit = exit.clone();
    let worker = thread::spawn(move || {
        let mut session = Session::new(Mock).with_project_store(storage);
        let open = session.dispatch(tool_request(
            "open".into(),
            "project.open".into(),
            json!({"path":"legacy.json"}),
            None,
        ));
        assert_eq!(open.status, Status::Applied, "{open:?}");
        while let Ok(stream) = listener.accept() {
            if worker_exit.load(Ordering::Acquire) {
                break;
            }
            serve_client(stream, &mut session).unwrap();
        }
    });

    let remote = SocketClient::new(socket.clone());
    let state = || remote.query("project.get").unwrap().result.unwrap();
    let mut mixer = Mixer::connect(SocketClient::new(socket.clone())).unwrap();
    let paths = mixer
        .call_route("service.paths", json!({}))
        .unwrap()
        .unwrap();
    assert_eq!(
        paths["sampleImportDir"],
        json!(root.canonicalize().unwrap().join("Samples"))
    );
    let refused = mixer
        .call_route("plugin.scan", json!({"candidateId":"fixture"}))
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("Plugin scanner is not configured")
    );
    let edits = json!({"commands":[
        {"command":"track.set","args":{"trackId":TRACK,"gainDb":-3}},
        {"command":"track.set","args":{"trackId":TRACK,"muted":true}}
    ]});
    let before = state();
    let preview = mixer
        .call_route("project.preview", edits.clone())
        .unwrap()
        .unwrap();
    assert_eq!(preview["wouldApply"], true, "{preview}");
    assert_eq!(state(), before);
    mixer.call_route("project.transaction", edits).unwrap();
    assert_eq!(state()["tracks"][TRACK]["gainDb"], -3.0);
    assert!(mixer.tracks[TRACK].muted);
    mixer.apply(Action::Undo).unwrap();
    assert_eq!(state()["tracks"], before["tracks"]);
    mixer.select(1);
    assert!(!mixer.tracks[TRACK].muted);

    for action in [
        Action::Gain(-1.0),
        Action::ToggleMute,
        Action::ToggleArm,
        Action::Insert("fixture:eq".into()),
    ] {
        mixer.apply(action).unwrap();
    }
    let with_insert = state();
    let instance = with_insert["tracks"][TRACK]["effectChain"][0]
        .as_str()
        .unwrap();
    mixer.apply(mixer.removal(1).unwrap()).unwrap();
    mixer.apply(Action::Undo).unwrap();
    assert_eq!(state()["tracks"], with_insert["tracks"]);
    mixer.apply(Action::Redo).unwrap();
    let tui = state();

    let mut direct = Session::new(Mock);
    for (idx, (route, args)) in [
        ("track.create", json!({"trackId":TRACK,"name":"Drums"})),
        ("track.set", json!({"trackId":TRACK,"gainDb":-1})),
        ("track.set", json!({"trackId":TRACK,"muted":true})),
        ("track.set", json!({"trackId":TRACK,"arm":true})),
        (
            "fx.add",
            json!({"trackId":TRACK,"instanceId":instance,"pluginId":"fixture:eq"}),
        ),
        ("fx.remove", json!({"trackId":TRACK,"instanceId":instance})),
        ("project.undo", json!({})),
        ("project.redo", json!({})),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = direct.dispatch(tool_request(
            format!("direct-{idx}"),
            route.into(),
            args,
            None,
        ));
        assert_eq!(reply.status, Status::Applied, "{reply:?}");
    }
    let api = direct
        .dispatch(tool_request(
            "get".into(),
            "project.get".into(),
            json!({}),
            None,
        ))
        .result
        .unwrap();
    assert_eq!(tui["tracks"], api["tracks"]);
    assert_eq!(tui["redoDepth"], api["redoDepth"]);
    assert_eq!(
        tui["undoDepth"].as_u64().unwrap() + 1,
        api["undoDepth"].as_u64().unwrap()
    );
    assert_eq!(tui["tracks"][TRACK]["muted"], true);
    remote
        .command("project.save", json!({"path":"new.json"}), None)
        .unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(root.join("new.json")).unwrap()).unwrap();
    assert_eq!(saved["schemaVersion"], 16);
    assert_eq!(saved["project"]["tracks"][TRACK]["muted"], true);
    remote
        .command("project.open", json!({"path":"new.json"}), None)
        .unwrap();
    assert_eq!(state()["tracks"], tui["tracks"]);
    assert!(
        mixer
            .apply(Action::ToggleMute)
            .unwrap_err()
            .to_string()
            .contains("REVISION_CONFLICT")
    );
    assert_eq!(state()["tracks"], tui["tracks"]);

    for gain in [24, 23] {
        remote
            .command("track.set", json!({"trackId":TRACK,"gainDb":gain}), None)
            .unwrap();
    }
    remote.command("project.undo", json!({}), None).unwrap();
    mixer.refresh().unwrap();
    let before = remote.query("project.get").unwrap();
    assert_eq!(before.result.as_ref().unwrap()["redoDepth"], 1);
    mixer.apply(Action::Gain(1.0)).unwrap();
    let after = remote.query("project.get").unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(after.result, before.result);

    for slot in 1..=12 {
        mixer
            .apply(Action::Insert(format!("fixture:{slot}")))
            .unwrap();
    }
    mixer.apply(mixer.removal(12).unwrap()).unwrap();
    assert_eq!(
        mixer.tracks[TRACK].effects().last().unwrap().plugin_id,
        "fixture:11"
    );

    // The user picks slot 1, then another client moves slot 2 to the front
    // before the removal reaches the service: the chosen effect goes.
    let chain = |mixer: &Mixer| {
        mixer.tracks[TRACK]
            .effects()
            .map(|effect| effect.plugin_id.clone())
            .collect::<Vec<_>>()
    };
    let chosen = mixer.removal(1).unwrap();
    let second = mixer.tracks[TRACK].effect_ids()[1].clone();
    remote
        .command(
            "fx.move",
            json!({"trackId":TRACK,"instanceId":second,"slot":0}),
            None,
        )
        .unwrap();
    mixer.refresh().unwrap();
    assert_eq!(chain(&mixer)[..2], ["fixture:2", "fixture:1"]);
    mixer.apply(chosen.clone()).unwrap();
    assert_eq!(chain(&mixer)[0], "fixture:2");
    assert!(!chain(&mixer).contains(&"fixture:1".to_string()));
    // A target that has gone is refused rather than resolved to another slot.
    assert!(
        mixer
            .apply(chosen)
            .unwrap_err()
            .to_string()
            .contains("no longer on the track")
    );

    mixer
        .apply(Action::CreateTrack(json!({
            "name":"Bass","colour":"#AB45FF","displayOrder":9
        })))
        .unwrap();
    let (bass, track) = mixer.ordered_tracks().last().unwrap();
    assert_eq!(track.name, "Bass");
    assert_eq!(track.colour.as_deref(), Some("#AB45FF"));
    assert_eq!(track.display_order, 9);
    let bass = bass.clone();
    mixer.select(1);
    assert_eq!(mixer.selected_track().unwrap().0, &bass);
    let input = xyn_protocol::TrackInput::Hardware { channels: [4, 5] };
    mixer
        .apply(Action::SetTrackInput {
            track_id: bass.clone(),
            input: Some(input),
        })
        .unwrap();
    mixer.apply(Action::ReorderTrack(-1)).unwrap();
    assert_eq!(mixer.selected_track().unwrap().0, &bass);
    assert_eq!(mixer.tracks[&bass].display_order, 0);
    assert_eq!(mixer.tracks[TRACK].display_order, 1);
    assert_eq!(mixer.tracks[&bass].input, Some(input));

    exit.store(true, Ordering::Release);
    UnixStream::connect(socket).unwrap();
    worker.join().unwrap();
    fs::remove_dir_all(root).unwrap();
}
