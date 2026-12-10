#![cfg(unix)]

use std::{fs, os::unix::fs::symlink, time::Instant};

use serde_json::{Value, json};
use xyn_input::{
    Action, ActionCatalog, ActionKind, Chord, KeyCode, KeymapFile, MAX_RECORD_TIME, MAX_STEPS,
    MacroError, MacroRecorder, Mode, Modifiers, Preset, RecordedAction, ScriptContext,
    ScriptDirectory, ScriptError, ScriptHost, Target, load_keymap,
};

#[derive(Default)]
struct Host {
    next: u32,
    sent: Vec<Value>,
}

fn context() -> ScriptContext {
    ScriptContext {
        snapshot: serde_json::from_str(include_str!("fixtures/macro-project.json")).unwrap(),
        bindings: json!({"channels":{"1":"track-a"}, "plugins":{"eq":{"pluginId":"eq","manifest":null}}}),
    }
}

impl ScriptHost for Host {
    fn context(&mut self) -> Result<ScriptContext, ScriptError> {
        Ok(context())
    }
    fn request_id(&mut self) -> String {
        self.next += 1;
        format!("run-{}", self.next)
    }
    fn fresh_id(&mut self) -> String {
        self.next += 1;
        format!("id-{}", self.next)
    }
    fn dispatch(&mut self, request: Value) -> Result<(), ScriptError> {
        self.sent.push(request);
        Ok(())
    }
}

struct Catalog;
impl ActionCatalog for Catalog {
    fn lookup(&self, _kind: ActionKind, _name: &str) -> Option<Action> {
        None
    }
}

fn step(command: &str, args: Value) -> RecordedAction {
    RecordedAction {
        command: command.into(),
        args,
    }
}

#[test]
fn scripts_reject_escapes_symlinks_and_large_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("scripts");
    fs::create_dir(&root).unwrap();
    let escape = temp.path().join("escape.xyn");
    fs::write(&escape, "bpm = 120").unwrap();
    symlink(&escape, root.join("alias.xyn")).unwrap();
    fs::write(root.join("huge.xyn"), vec![b' '; 64 * 1024 + 1]).unwrap();
    let mut scripts = ScriptDirectory::open(&root).unwrap();
    let mut host = Host::default();
    for name in ["../escape", "a/b", "/escape", "a..b", "", "a\\b"] {
        assert!(matches!(
            scripts.run(name, &mut host),
            Err(ScriptError::InvalidName)
        ));
    }
    assert!(scripts.run("alias", &mut host).is_err());
    assert!(matches!(
        scripts.run("huge", &mut host),
        Err(ScriptError::TooLarge)
    ));
    assert!(host.sent.is_empty());
}

#[test]
fn cached_script_reloads_and_lowering_error_preserves_script_name_and_span() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("play.xyn");
    let mut scripts = ScriptDirectory::open(temp.path()).unwrap();
    let mut host = Host::default();
    fs::write(&path, "bpm = 120").unwrap();
    scripts.run("play", &mut host).unwrap();
    scripts.run("play", &mut host).unwrap();
    assert_eq!(host.sent[0]["args"]["bpm"], 120.0);
    assert_ne!(host.sent[0]["requestId"], host.sent[1]["requestId"]);
    fs::write(&path, "bpm = 130.5").unwrap();
    scripts.run("play", &mut host).unwrap();
    assert_eq!(host.sent[2]["args"]["bpm"], 130.5);
    fs::write(&path, "bpm = 1000").unwrap();
    match scripts.run("play", &mut host).unwrap_err() {
        ScriptError::Lower { name, error } => {
            assert_eq!(name, "play");
            assert_eq!(error.span.start, 6);
            assert_eq!(error.span.end, 10);
        }
        other => panic!("unexpected error: {other}"),
    }
}

#[test]
fn recorded_supported_actions_round_trip_through_the_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let mut scripts = ScriptDirectory::open(temp.path()).unwrap();
    let actions = [
        step("track.set", json!({"trackId":"track-a","gainDb":-6.0})),
        step(
            "fx.add",
            json!({"trackId":"track-a","instanceId":"recorded-fx","pluginId":"eq","slot":null}),
        ),
        step(
            "fx.remove",
            json!({"trackId":"track-a","instanceId":"old-fx"}),
        ),
        step(
            "bus.create",
            json!({"trackId":"recorded-bus","name":"New bus"}),
        ),
        step(
            "route.connect",
            json!({"routeId":"recorded-route","source":{"kind":"track","trackId":"track-a","channel":0},"destination":{"kind":"track","trackId":"track-b","channel":0}}),
        ),
        step(
            "loop.set",
            json!({"startTick":0,"endTick":3840,"enabled":true}),
        ),
        step("loop.clear", json!({})),
        step(
            "marker.add",
            json!({"markerId":"marker-a","tick":960,"name":"Start"}),
        ),
        step("marker.move", json!({"markerId":"marker-a","tick":1920})),
        step(
            "marker.rename",
            json!({"markerId":"marker-a","name":"Second"}),
        ),
        step("marker.remove", json!({"markerId":"marker-a"})),
        step(
            "tempoMap.setMeter",
            json!({"tick":3840,"numerator":3,"denominator":4}),
        ),
    ];
    let now = Instant::now();
    let mut recorder = MacroRecorder::start(context(), now);
    for action in actions.iter().cloned() {
        recorder.record(Mode::Studio, now, action).unwrap();
    }
    let verified = recorder.stop("edit", now).unwrap();
    verified.save(&scripts, false).unwrap();
    let mut host = Host::default();
    scripts.run("edit", &mut host).unwrap();
    scripts.run("edit", &mut host).unwrap();
    let commands = host.sent[0]["args"]["commands"].as_array().unwrap();
    assert_eq!(
        commands
            .iter()
            .map(|command| command["command"].as_str().unwrap())
            .collect::<Vec<_>>(),
        actions
            .iter()
            .map(|action| action.command.as_str())
            .collect::<Vec<_>>()
    );
    assert_ne!(
        host.sent[0]["args"]["commands"][1]["args"]["instanceId"],
        host.sent[1]["args"]["commands"][1]["args"]["instanceId"]
    );

    for action in [
        step("transport.setTempo", json!({"bpm":120.0})),
        step("transport.seek", json!({"markerId":"marker-a"})),
    ] {
        let mut recorder = MacroRecorder::start(context(), now);
        recorder.record(Mode::Studio, now, action).unwrap();
        recorder.stop("singleton", now).unwrap();
    }
}

#[test]
fn refuses_unsupported_or_lossy_steps_and_never_records_typing() {
    let now = Instant::now();
    let mut recorder = MacroRecorder::start(context(), now);
    recorder
        .record(Mode::Typing, now, step("transport.play", json!({})))
        .unwrap();
    recorder
        .record(Mode::Studio, now, step("loop.clear", json!({})))
        .unwrap();
    assert_eq!(
        recorder.stop("clean", now).unwrap().source(),
        "loop.clear()\n"
    );

    let mut recorder = MacroRecorder::start(context(), now);
    recorder
        .record(Mode::Studio, now, step("loop.clear", json!({})))
        .unwrap();
    recorder
        .record(Mode::Studio, now, step("transport.play", json!({})))
        .unwrap();
    assert!(
        matches!(recorder.stop("unsupported", now), Err(MacroError::Unsupported(names)) if names == ["transport.play"])
    );

    let mut recorder = MacroRecorder::start(context(), now);
    recorder
        .record(
            Mode::Studio,
            now,
            step(
                "track.set",
                json!({"trackId":"track-a","gainDb":-6.0,"arm":true}),
            ),
        )
        .unwrap();
    assert!(
        matches!(recorder.stop("lossy", now), Err(MacroError::Unsupported(names)) if names == ["track.set"])
    );
}

#[test]
fn macro_save_is_no_clobber_and_user_binding_preserves_comments() {
    let temp = tempfile::tempdir().unwrap();
    let scripts = ScriptDirectory::open(temp.path()).unwrap();
    let target = temp.path().join("edit.xyn");
    let keymap = temp.path().join("user.toml");
    fs::write(&target, "bpm = 110").unwrap();
    fs::write(&keymap, "# keep this\n[studio]\nT = \"none\"\n").unwrap();
    let now = Instant::now();
    let mut recorder = MacroRecorder::start(context(), now);
    recorder
        .record(Mode::Studio, now, step("loop.clear", json!({})))
        .unwrap();
    let verified = recorder.stop("edit", now).unwrap();
    assert!(verified.save(&scripts, false).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "bpm = 110");
    verified.save(&scripts, true).unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "loop.clear()\n");
    let preset = Preset::default().file();
    verified.bind(&keymap, "Ctrl+M", preset, &Catalog).unwrap();
    let text = fs::read_to_string(&keymap).unwrap();
    assert!(text.contains("# keep this"));
    let loaded = load_keymap(
        preset,
        Some(KeymapFile {
            name: "user.toml",
            text: &text,
        }),
        &Catalog,
    )
    .unwrap();
    let target = loaded
        .keymap
        .lookup(Mode::Studio, Chord::new(KeyCode::KEY_M, Modifiers::CTRL))
        .unwrap();
    assert!(matches!(target, Target::Macro(_)));
    assert_eq!(loaded.invocation_name(target), Some("edit"));
    assert!(verified.bind(&keymap, "Super+T", preset, &Catalog).is_err());
    assert_eq!(fs::read_to_string(&keymap).unwrap(), text);
}

#[test]
fn recorder_limits_end_the_recording_without_a_partial_macro() {
    let now = Instant::now();
    let mut recorder = MacroRecorder::start(context(), now);
    for _ in 0..MAX_STEPS {
        recorder
            .record(Mode::Studio, now, step("loop.clear", json!({})))
            .unwrap();
    }
    assert!(matches!(
        recorder.record(Mode::Studio, now, step("loop.clear", json!({}))),
        Err(MacroError::StepLimit)
    ));
    assert!(matches!(
        recorder.stop("too_many", now),
        Err(MacroError::StepLimit)
    ));
    let recorder = MacroRecorder::start(context(), now);
    assert!(matches!(
        recorder.stop("too_long", now + MAX_RECORD_TIME),
        Err(MacroError::TimeLimit)
    ));
}

#[test]
fn script_binding_name_survives_installation_in_resolver() {
    use xyn_input::{Event, KeyAction, KeyEvent, Resolution, Resolver};

    let preset = Preset::default().file();
    let user = "[studio]\nF11 = \"script:demo\"\n";
    let map = load_keymap(
        preset,
        Some(KeymapFile {
            name: "user.toml",
            text: user,
        }),
        &Catalog,
    )
    .unwrap();
    let mut resolver = Resolver::new(map.keymap);
    let result = resolver.handle(Event::Key(KeyEvent {
        chord: Chord::new(KeyCode::KEY_F11, Modifiers::NONE),
        action: KeyAction::Press,
        text_owned: false,
    }));
    let Resolution::Consumed(target @ Target::Script(_)) = result else {
        panic!("{result:?}")
    };
    assert_eq!(resolver.invocation_name(target), Some("demo"));
    let escaped = "[studio]\nF11 = \"script:../outside\"\n";
    assert!(
        load_keymap(
            preset,
            Some(KeymapFile {
                name: "user.toml",
                text: escaped
            }),
            &Catalog
        )
        .is_err()
    );
}
