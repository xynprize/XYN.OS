//! An instrument track's sound lives in the project (`instrument.set`), and adapters that ask
//! for it get the project after each edit (`EngineControl::wants_project`).

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
};
use xyn_control::{EngineControl, Session, placed_patterns, storage::RootedProjectStore};
use xyn_protocol::{Command, Error, ErrorCode, Response, Status, tool_request};

const KEYS: &str = "00000000-0000-4000-8000-000000000001";
const AUDIO: &str = "00000000-0000-4000-8000-000000000002";
const PATTERN: &str = "00000000-0000-4000-8000-000000000003";
const CLIP: &str = "00000000-0000-4000-8000-000000000004";

/// Records the snapshot handed to each project-aware apply.
#[derive(Debug, Default, Clone)]
struct Engine {
    seen: Rc<RefCell<Vec<Value>>>,
}

impl EngineControl for Engine {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }
    fn apply_transaction(&mut self, _: &[Command]) -> Result<(), (Option<usize>, Error)> {
        Ok(())
    }
    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }
    fn wants_project(&self, commands: &[Command]) -> bool {
        commands
            .iter()
            .any(|command| matches!(command, Command::PatternSetSteps(_) | Command::ClipPlace(_)))
    }
    fn apply_with_project(&mut self, _: &Command, project: &Value) -> Result<(), Error> {
        self.seen.borrow_mut().push(project.clone());
        Ok(())
    }
    fn apply_transaction_with_project(
        &mut self,
        _: &[Command],
        project: &Value,
    ) -> Result<(), (Option<usize>, Error)> {
        self.seen.borrow_mut().push(project.clone());
        Ok(())
    }
}

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "xyn-instrument-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn call(session: &mut Session<Engine>, route: &str, args: Value) -> Response {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let id = format!("{route}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    session.dispatch(tool_request(id, route.into(), args, None))
}
fn apply(session: &mut Session<Engine>, route: &str, args: Value) -> Value {
    let reply = call(session, route, args);
    assert_eq!(reply.status, Status::Applied, "{route}: {reply:?}");
    reply.result.unwrap_or_default()
}
fn fail(session: &mut Session<Engine>, route: &str, args: Value, code: ErrorCode) -> String {
    let reply = call(session, route, args);
    assert_eq!(reply.status, Status::Failed, "{route}: {reply:?}");
    let error = reply.error.unwrap();
    assert_eq!(error.code, code, "{route}: {}", error.message);
    error.message
}
fn sampler(session: &mut Session<Engine>) -> Value {
    apply(session, "project.get", json!({}))["tracks"][KEYS]["sampler"].clone()
}

fn setup(folder: &Folder, engine: Engine) -> (Session<Engine>, String, String) {
    let mut session =
        Session::new(engine).with_project_store(RootedProjectStore::new(&folder.0).unwrap());
    apply(
        &mut session,
        "track.create",
        json!({"trackId":KEYS,"name":"Keys","kind":"instrument"}),
    );
    apply(
        &mut session,
        "track.create",
        json!({"trackId":AUDIO,"name":"Vox"}),
    );
    let mut hashes = Vec::new();
    for (name, data) in [("kick.wav", b"kick".as_slice()), ("snare.wav", b"snare")] {
        fs::write(folder.0.join(name), data).unwrap();
        let hash = format!("{:x}", Sha256::digest(data));
        apply(
            &mut session,
            "asset.register",
            json!({"sha256":hash,"path":name,"sampleRate":48000,"frames":32}),
        );
        hashes.push(hash);
    }
    let snare = hashes.pop().unwrap();
    (session, hashes.pop().unwrap(), snare)
}

#[test]
fn set_replace_and_clear_each_undo_and_redo_exactly() {
    let folder = Folder::new();
    let (mut session, kick, snare) = setup(&folder, Engine::default());
    assert!(sampler(&mut session).is_null());

    apply(
        &mut session,
        "instrument.setSample",
        json!({"trackId":KEYS,"asset":kick}),
    );
    let one = json!({"zones":[{"sha256":kick,"gated":true}]});
    assert_eq!(sampler(&mut session), one);

    // The Xyn Sampler plug-in's own zone shape, advanced fields included.
    let two = json!({"zones":[
        {"sha256":kick,"root_key":36,"keys":[36,36],"velocities":[0,127]},
        {"sha256":snare,"root_key":38,"keys":[38,38],"gated":true,"gain":0.5,"trim":[0,16],
         "envelope":{"delay_ms":3,"attack_ms":2,"hold_ms":0,"decay_ms":0,"sustain":0.5,"release_ms":10},
         "choke_group":1,"start_offset":0.5,"declick":"smooth","filter":{"kind":"low_pass"}}
    ]});
    apply(
        &mut session,
        "instrument.set",
        json!({"trackId":KEYS,"sampler":two}),
    );
    assert_eq!(sampler(&mut session), two);
    apply(
        &mut session,
        "instrument.set",
        json!({"trackId":KEYS,"sampler":null}),
    );
    assert!(sampler(&mut session).is_null());

    apply(&mut session, "project.undo", json!({}));
    assert_eq!(sampler(&mut session), two);
    apply(&mut session, "project.undo", json!({}));
    assert_eq!(sampler(&mut session), one);
    apply(&mut session, "project.redo", json!({}));
    assert_eq!(sampler(&mut session), two);
}

#[test]
fn bad_definitions_are_refused_with_the_right_code() {
    let folder = Folder::new();
    let (mut session, kick, _) = setup(&folder, Engine::default());
    fail(
        &mut session,
        "instrument.setSample",
        json!({"trackId":AUDIO,"asset":kick}),
        ErrorCode::Unsupported,
    );
    fail(
        &mut session,
        "instrument.setSample",
        json!({"trackId":KEYS,"asset":"f".repeat(64)}),
        ErrorCode::NotFound,
    );
    fail(
        &mut session,
        "instrument.setSample",
        json!({"trackId":PATTERN,"asset":kick}),
        ErrorCode::NotFound,
    );
    for bad in [
        json!({"zones":[]}),
        json!({"zones":[{"sha256":kick,"root_key":128}]}),
        json!({"zones":[{"sha256":kick,"keys":[70,60]}]}),
        json!({"zones":[{"sha256":kick,"loop_points":[0,8]}]}),
        json!({"zones":[{"sha256":kick,"colour":"red"}]}),
        json!({"zones":[{"sha256":kick,"asset":"/home/me/kick.wav"}]}),
    ] {
        fail(
            &mut session,
            "instrument.set",
            json!({"trackId":KEYS,"sampler":bad}),
            ErrorCode::InvalidArgument,
        );
    }
    assert!(sampler(&mut session).is_null());
}

#[test]
fn the_sampler_survives_save_open_and_track_clone() {
    let folder = Folder::new();
    let (mut session, kick, _) = setup(&folder, Engine::default());
    apply(
        &mut session,
        "instrument.setSample",
        json!({"trackId":KEYS,"asset":kick}),
    );
    let saved = sampler(&mut session);
    apply(&mut session, "project.save", json!({"path":"song.json"}));
    let file: Value =
        serde_json::from_slice(&fs::read(folder.0.join("song.json")).unwrap()).unwrap();
    assert_eq!(file["schemaVersion"], 16);
    apply(&mut session, "project.new", json!({}));
    assert!(sampler(&mut session).is_null());
    apply(&mut session, "project.open", json!({"path":"song.json"}));
    assert_eq!(sampler(&mut session), saved);

    let clone = "00000000-0000-4000-8000-000000000009";
    apply(
        &mut session,
        "track.clone",
        json!({"sourceTrackId":KEYS,"newTrackId":clone,"instanceIds":{},"routeIds":{}}),
    );
    let project = apply(&mut session, "project.get", json!({}));
    assert_eq!(project["tracks"][clone]["sampler"], saved);
}

#[test]
fn a_project_aware_engine_sees_the_project_after_the_edit() {
    let folder = Folder::new();
    let engine = Engine::default();
    let seen = Rc::clone(&engine.seen);
    let (mut session, _, _) = setup(&folder, engine);
    apply(
        &mut session,
        "pattern.create",
        json!({"patternId":PATTERN,"name":"Beat","lengthSteps":4}),
    );
    apply(
        &mut session,
        "clip.place",
        json!({"clipId":CLIP,"patternId":PATTERN,"trackId":KEYS,"startTick":1920}),
    );
    apply(
        &mut session,
        "pattern.setSteps",
        json!({"patternId":PATTERN,"steps":[100,0,90,0]}),
    );
    let seen = seen.borrow();
    assert_eq!(seen.len(), 2, "track and asset edits use plain apply");
    let placed = placed_patterns(&seen[0]).unwrap();
    assert_eq!(placed.len(), 1);
    assert!(
        placed[0].events.is_empty(),
        "an empty pattern plays nothing"
    );
    let placed = placed_patterns(&seen[1]).unwrap();
    assert_eq!(placed[0].clip_id, CLIP);
    assert_eq!(placed[0].track_id, KEYS);
    assert_eq!((placed[0].start_tick, placed[0].length_ticks), (1920, 960));
    let ticks: Vec<_> = placed[0]
        .events
        .iter()
        .map(|event| (event.tick, event.key, event.velocity))
        .collect();
    assert_eq!(
        ticks,
        [(0, 60, 100), (240, 60, 0), (480, 60, 90), (720, 60, 0)]
    );
}
