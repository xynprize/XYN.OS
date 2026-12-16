use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering},
};
use xyn_control::{EngineControl, Session, storage::RootedProjectStore};
use xyn_protocol::{Command, Error, ErrorCode, PluginManifest, Response, Status, tool_request};

const TRACK: &str = "00000000-0000-4000-8000-000000000001";
const AVAILABLE: &str = "00000000-0000-4000-8000-000000000002";
const MISSING: &str = "00000000-0000-4000-8000-000000000003";
const BUILD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[derive(Default)]
struct Engine {
    restores: Rc<RefCell<Vec<Value>>>,
    contexts: Rc<RefCell<Vec<xyn_control::ProjectContext>>>,
    locations: Rc<RefCell<Vec<xyn_control::PluginLocation>>>,
    edits: Rc<RefCell<Vec<Command>>>,
}
impl EngineControl for Engine {
    fn apply(&mut self, command: &Command) -> Result<(), Error> {
        self.edits.borrow_mut().push(command.clone());
        Ok(())
    }
    fn apply_transaction(&mut self, commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        self.edits.borrow_mut().extend_from_slice(commands);
        Ok(())
    }
    fn restore_project(&mut self, snapshot: &Value) -> Result<(), Error> {
        self.restores.borrow_mut().push(snapshot.clone());
        Ok(())
    }
    fn restore_project_with_context(
        &mut self,
        snapshot: &Value,
        context: &xyn_control::ProjectContext,
        _: bool,
    ) -> Result<(), Error> {
        self.project_context_changed(context);
        self.restore_project(snapshot)
    }
    fn project_context_changed(&mut self, context: &xyn_control::ProjectContext) {
        self.contexts.borrow_mut().push(context.clone());
    }
    fn resolve_plugin(&mut self, location: &xyn_control::PluginLocation) {
        self.locations.borrow_mut().push(location.clone());
    }
}

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "xyn-bundle-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn session(&self, engine: Engine) -> Session<Engine> {
        Session::new(engine).with_project_store(RootedProjectStore::new(&self.0).unwrap())
    }
    fn json(&self, path: &str) -> Value {
        serde_json::from_slice(&fs::read(self.0.join(path)).unwrap()).unwrap()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn call(session: &mut Session<Engine>, id: &str, route: &str, args: Value) -> Response {
    session.dispatch(tool_request(id.into(), route.into(), args, None))
}
fn apply(session: &mut Session<Engine>, id: &str, route: &str, args: Value) -> Value {
    let reply = call(session, id, route, args);
    assert_eq!(reply.status, Status::Applied, "{reply:?}");
    reply.result.unwrap_or_default()
}
fn fail(session: &mut Session<Engine>, id: &str, route: &str, args: Value, code: ErrorCode) {
    let reply = call(session, id, route, args);
    assert_eq!(reply.error.unwrap().code, code);
}
fn asset(folder: &Folder, session: &mut Session<Engine>, path: &str, data: &[u8]) -> String {
    fs::write(folder.0.join(path), data).unwrap();
    let hash = format!("{:x}", Sha256::digest(data));
    apply(
        session,
        path,
        "asset.register",
        json!({"sha256":hash,"path":path,"sampleRate":48000,"frames":32}),
    );
    hash
}

#[test]
fn save_as_copies_assets_and_keeps_missing_plugin_state_on_reopen_and_save() {
    let folder = Folder::new();
    let engine = Engine::default();
    let restores = engine.restores.clone();
    let mut session = folder.session(engine);
    let manifest: PluginManifest = serde_json::from_value(json!({
        "schemaVersion":1,"pluginId":"fixture:available","displayName":"Available",
        "compatiblePluginVersions":["1"],"parameters":{},"inputs":[],
        "role":"other","instanceScope":"track","mcpParameterControl":false
    }))
    .unwrap();
    session.register_plugin_build(manifest, "1", BUILD).unwrap();
    let hash = asset(&folder, &mut session, "kick.raw", b"data");
    apply(
        &mut session,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Kick"}),
    );
    for (id, descriptor) in [
        (AVAILABLE, "fixture:available"),
        (MISSING, "fixture:missing"),
    ] {
        apply(
            &mut session,
            id,
            "fx.add",
            json!({"trackId":TRACK,"instanceId":id,"pluginId":descriptor}),
        );
    }
    apply(
        &mut session,
        "parameter",
        "fx.setParam",
        json!({"trackId":TRACK,"instanceId":MISSING,"parameterId":"mix","value":0.5}),
    );
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"bare.json"}),
    );
    let mut bare = folder.json("bare.json");
    // Exercise an older bare file produced before notes and scenes were added.
    bare["schemaVersion"] = 7.into();
    bare["project"]["assets"][&hash]
        .as_object_mut()
        .unwrap()
        .remove("rootRelative");
    let project = bare["project"].as_object_mut().unwrap();
    project.remove("scenes");
    project.remove("sceneOrder");
    bare["project"]["tracks"][TRACK]["effects"][MISSING]["stateRef"] =
        json!({"sha256":BUILD,"opaque":"plug-in state"});
    fs::write(
        folder.0.join("legacy.json"),
        serde_json::to_vec(&bare).unwrap(),
    )
    .unwrap();
    apply(
        &mut session,
        "open-legacy",
        "project.open",
        json!({"path":"legacy.json"}),
    );
    apply(
        &mut session,
        "bundle",
        "project.saveAs",
        json!({"path":"Song.xyn"}),
    );
    let env = folder.json("Song.xyn/environment.lock.json");
    assert_eq!(env["sampleRate"], 48000);
    assert_eq!(env["schemaVersion"], 16);
    assert_eq!(env["assets"], json!([hash]));
    assert_eq!(
        env["plugins"][0],
        json!({"pluginId":"fixture:available","buildHash":BUILD,"manifestVersion":1})
    );
    assert_eq!(env["plugins"][1]["buildHash"], Value::Null);
    assert_eq!(
        fs::read(folder.0.join(format!("Song.xyn/assets/{hash}"))).unwrap(),
        b"data"
    );
    assert!(folder.0.join("Song.xyn/history").is_dir());
    fs::remove_file(folder.0.join("kick.raw")).unwrap();
    apply(
        &mut session,
        "open",
        "project.open",
        json!({"path":"Song.xyn"}),
    );
    assert!(folder.0.join("Song.xyn/.xyn-locks/project.json").is_file());
    let stored = folder.json("Song.xyn/project.json");
    let original = &stored["project"]["tracks"][TRACK]["effects"][MISSING];
    assert_eq!(
        original["stateRef"],
        bare["project"]["tracks"][TRACK]["effects"][MISSING]["stateRef"]
    );
    assert_eq!(original["parameters"]["mix"], 0.5);
    assert_eq!(
        restores.borrow().last().unwrap()["tracks"][TRACK]["effects"][MISSING]["bypass"],
        true
    );
    let view = apply(&mut session, "state", "project.get", json!({}));
    assert_eq!(view["tracks"][TRACK]["effects"][MISSING]["missing"], true);
    assert!(
        view["tracks"][TRACK]["effects"][AVAILABLE]
            .get("missing")
            .is_none()
    );
    fail(
        &mut session,
        "refuse",
        "fx.setParam",
        json!({"trackId":TRACK,"instanceId":MISSING,"parameterId":"mix","value":0.25}),
        ErrorCode::Unsupported,
    );
    apply(
        &mut session,
        "gain",
        "track.set",
        json!({"trackId":TRACK,"gainDb":-2}),
    );
    assert!(folder.0.join("Song.xyn/history/journal").is_file());
    apply(
        &mut session,
        "save-bundle",
        "project.save",
        json!({"path":"Song.xyn"}),
    );
    let updated = folder.json("Song.xyn/project.json");
    assert_eq!(
        serde_json::to_vec(&updated["project"]["tracks"][TRACK]["effects"][MISSING]).unwrap(),
        serde_json::to_vec(original).unwrap()
    );
    let audit = apply(&mut session, "audit", "project.audit", json!({}));
    assert_eq!(audit["assets"], json!([]));
    assert_eq!(audit["missingPlugins"][0]["instanceId"], MISSING);
    apply(
        &mut session,
        "remove",
        "fx.remove",
        json!({"trackId":TRACK,"instanceId":MISSING}),
    );
    assert_eq!(
        apply(&mut session, "audit", "project.audit", json!({}))["missingPlugins"],
        json!([])
    );
}

#[test]
fn snapshots_are_read_only_copies_and_enforce_the_limit() {
    let folder = Folder::new();
    let mut session = folder.session(Engine::default());
    apply(
        &mut session,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Kick"}),
    );
    apply(
        &mut session,
        "copy",
        "project.saveAs",
        json!({"path":"Song.xyn"}),
    );
    apply(
        &mut session,
        "open",
        "project.open",
        json!({"path":"Song.xyn"}),
    );
    let info = apply(
        &mut session,
        "snapshot",
        "project.snapshot.create",
        json!({"name":"Before edits"}),
    );
    assert_eq!(info["name"], "Before edits");
    assert!(info["createdUnixSeconds"].as_u64().unwrap() > 0);
    fail(
        &mut session,
        "duplicate",
        "project.snapshot.create",
        json!({"name":"Before edits"}),
        ErrorCode::InvalidArgument,
    );
    fail(
        &mut session,
        "bad-label",
        "project.snapshot.create",
        json!({"name":"../escape"}),
        ErrorCode::InvalidArgument,
    );
    for i in 1..256 {
        apply(
            &mut session,
            &format!("snap-{i}"),
            "project.snapshot.create",
            json!({"name":format!("Version {i:03}")}),
        );
    }
    fail(
        &mut session,
        "over",
        "project.snapshot.create",
        json!({"name":"Too many"}),
        ErrorCode::ResourceLimit,
    );
    let list = apply(&mut session, "list", "project.snapshot.list", json!({}));
    assert_eq!(list["snapshots"].as_array().unwrap().len(), 256);
    assert_eq!(list["snapshots"][0], info);
    let entry = fs::read_dir(folder.0.join("Song.xyn/history"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        fs::metadata(entry.join("project.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o400
    );
    apply(
        &mut session,
        "gain",
        "track.set",
        json!({"trackId":TRACK,"gainDb":-9}),
    );
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"Song.xyn"}),
    );
    let path = folder.0.join("Song.xyn/project.json");
    let original = fs::read(&path).unwrap();
    let reply = apply(
        &mut session,
        "restore",
        "project.snapshot.restore",
        json!({"name":"Before edits"}),
    );
    assert_eq!(reply["unsaved"], true);
    assert_eq!(
        apply(&mut session, "view", "project.get", json!({}))["tracks"][TRACK]["gainDb"],
        0.0
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    fail(
        &mut session,
        "overwrite",
        "project.save",
        json!({"path":"Song.xyn"}),
        ErrorCode::InvalidArgument,
    );
    apply(
        &mut session,
        "new-path",
        "project.saveAs",
        json!({"path":"Restored.xyn"}),
    );
    assert_eq!(
        folder.json("Restored.xyn/project.json")["project"]["tracks"][TRACK]["gainDb"],
        0.0
    );
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn audit_distinguishes_moved_missing_and_changed_and_rejects_unsafe_paths() {
    let folder = Folder::new();
    let mut session = folder.session(Engine::default());
    let changed = asset(&folder, &mut session, "changed.raw", b"original");
    let moved = asset(&folder, &mut session, "moved.raw", b"moving");
    let missing = asset(&folder, &mut session, "missing.raw", b"disappears");
    fs::write(folder.0.join("changed.raw"), b"changed").unwrap();
    fs::rename(folder.0.join("moved.raw"), folder.0.join("renamed.raw")).unwrap();
    fs::remove_file(folder.0.join("missing.raw")).unwrap();
    let before = call(&mut session, "state", "project.get", json!({}));
    let audit = apply(&mut session, "audit", "project.audit", json!({}));
    let status = |hash: &str| {
        audit["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["sha256"] == hash)
            .unwrap()
    };
    assert_eq!(status(&changed)["status"], "changed");
    assert_eq!(status(&missing)["status"], "missing");
    assert_eq!(status(&moved)["status"], "moved");
    assert_eq!(status(&moved)["foundPath"], "renamed.raw");
    assert_eq!(
        call(&mut session, "state", "project.get", json!({})),
        before
    );

    fail(
        &mut session,
        "bad-copy",
        "project.saveAs",
        json!({"path":"Incomplete.xyn"}),
        ErrorCode::IoError,
    );
    assert!(!folder.0.join("Incomplete.xyn").exists());
    assert!(fs::read_dir(&folder.0).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".xyn-save-")
    }));
    let outside = Folder::new();
    symlink(&outside.0, folder.0.join("linked")).unwrap();
    for (id, path) in [("traversal", "../Bad.xyn"), ("link", "linked/Bad.xyn")] {
        fail(
            &mut session,
            id,
            "project.saveAs",
            json!({"path":path}),
            ErrorCode::PermissionDenied,
        );
    }
    apply(&mut session, "new", "project.new", json!({}));
    apply(
        &mut session,
        "bundle",
        "project.saveAs",
        json!({"path":"Good.xyn"}),
    );
    symlink(folder.0.join("Good.xyn"), folder.0.join("Alias.xyn")).unwrap();
    fail(
        &mut session,
        "alias",
        "project.open",
        json!({"path":"Alias.xyn"}),
        ErrorCode::PermissionDenied,
    );
    fail(
        &mut session,
        "internal",
        "project.save",
        json!({"path":"Good.xyn/project.json"}),
        ErrorCode::PermissionDenied,
    );
    fail(
        &mut session,
        "exists",
        "project.saveAs",
        json!({"path":"Good.xyn"}),
        ErrorCode::InvalidArgument,
    );
    assert!(outside.0.read_dir().unwrap().next().is_none());
}

#[test]
fn save_cannot_overwrite_an_exported_bundle_without_its_active_writer() {
    let folder = Folder::new();
    let mut session = folder.session(Engine::default());
    let hash = asset(&folder, &mut session, "kick.raw", b"data");
    apply(
        &mut session,
        "export",
        "project.saveAs",
        json!({"path":"Song.xyn"}),
    );
    let before = fs::read(folder.0.join("Song.xyn/project.json")).unwrap();
    let environment = fs::read(folder.0.join("Song.xyn/environment.lock.json")).unwrap();
    fail(
        &mut session,
        "overwrite",
        "project.save",
        json!({"path":"Song.xyn"}),
        ErrorCode::PermissionDenied,
    );
    assert_eq!(
        fs::read(folder.0.join("Song.xyn/project.json")).unwrap(),
        before
    );
    assert_eq!(
        fs::read(folder.0.join("Song.xyn/environment.lock.json")).unwrap(),
        environment
    );
    fs::remove_file(folder.0.join("kick.raw")).unwrap();
    assert_eq!(
        fs::read(folder.0.join(format!("Song.xyn/assets/{hash}"))).unwrap(),
        b"data"
    );
    apply(
        &mut session,
        "open",
        "project.open",
        json!({"path":"Song.xyn"}),
    );
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"Song.xyn"}),
    );
    assert_eq!(
        apply(&mut session, "audit", "project.audit", json!({}))["assets"],
        json!([])
    );
}

#[test]
fn a_regular_legacy_xyn_file_opens_and_saves_as_a_bare_checkpoint() {
    let folder = Folder::new();
    let mut session = folder.session(Engine::default());
    apply(
        &mut session,
        "save-json",
        "project.save",
        json!({"path":"legacy.json"}),
    );
    fs::rename(folder.0.join("legacy.json"), folder.0.join("Song.xyn")).unwrap();
    apply(
        &mut session,
        "open",
        "project.open",
        json!({"path":"Song.xyn"}),
    );
    fail(
        &mut session,
        "not-bundle",
        "project.snapshot.list",
        json!({}),
        ErrorCode::Unsupported,
    );
    apply(
        &mut session,
        "save-xyn",
        "project.save",
        json!({"path":"Song.xyn"}),
    );
    assert!(folder.0.join("Song.xyn").is_file());
    assert!(folder.0.join(".xyn-locks/Song.xyn").is_file());
    symlink("Song.xyn", folder.0.join("Link.xyn")).unwrap();
    fail(
        &mut session,
        "no-follow",
        "project.open",
        json!({"path":"Link.xyn"}),
        ErrorCode::PermissionDenied,
    );
}

#[test]
fn root_asset_registration_with_a_legacy_bundle_replays_and_reexports() {
    let folder = Folder::new();
    let mut session = folder.session(Engine::default());
    let bundled = asset(&folder, &mut session, "kick.raw", b"bundled");
    apply(
        &mut session,
        "export",
        "project.saveAs",
        json!({"path":"Song.xyn"}),
    );
    fs::remove_file(folder.0.join("kick.raw")).unwrap();
    let mut v10 = folder.json("Song.xyn/project.json");
    v10["schemaVersion"] = 10.into();
    v10["project"]["assets"][&bundled]
        .as_object_mut()
        .unwrap()
        .remove("originalPath");
    fs::write(
        folder.0.join("Song.xyn/project.json"),
        serde_json::to_vec(&v10).unwrap(),
    )
    .unwrap();
    apply(
        &mut session,
        "open",
        "project.open",
        json!({"path":"Song.xyn"}),
    );

    fs::write(folder.0.join("Song.xyn/take.raw"), b"wrong namespace").unwrap();
    let linked = asset(&folder, &mut session, "take.raw", b"root source");
    assert_eq!(
        apply(&mut session, "live-audit", "project.audit", json!({}))["assets"],
        json!([])
    );
    drop(session);
    let mut resumed = folder.session(Engine::default());
    assert_eq!(
        apply(
            &mut resumed,
            "reopen",
            "project.open",
            json!({"path":"Song.xyn"})
        )["recoveredEdits"],
        1
    );
    assert_eq!(
        apply(&mut resumed, "recovered-audit", "project.audit", json!({}))["assets"],
        json!([])
    );
    apply(
        &mut resumed,
        "save-root-link",
        "project.save",
        json!({"path":"Song.xyn"}),
    );
    let saved = folder.json("Song.xyn/project.json");
    assert_eq!(saved["schemaVersion"], 16);
    assert_eq!(saved["project"]["assets"][&linked]["rootRelative"], true);
    apply(
        &mut resumed,
        "reopen-saved",
        "project.open",
        json!({"path":"Song.xyn"}),
    );
    apply(
        &mut resumed,
        "copy",
        "project.saveAs",
        json!({"path":"Copy.xyn"}),
    );
    for (digest, bytes) in [(&bundled, &b"bundled"[..]), (&linked, &b"root source"[..])] {
        assert_eq!(
            fs::read(folder.0.join(format!("Copy.xyn/assets/{digest}"))).unwrap(),
            bytes
        );
    }
}

#[test]
fn asset_audit_bounds_total_sibling_hashing_and_reports_unverified() {
    let folder = Folder::new();
    let mut session = folder.session(Engine::default());
    let original = asset(&folder, &mut session, "original.raw", b"small source");
    fs::remove_file(folder.0.join("original.raw")).unwrap();
    // Each file fits the budget on its own, and together they exceed it.
    for name in ["first.raw", "second.raw"] {
        fs::File::create(folder.0.join(name))
            .unwrap()
            .set_len(9 * 1024 * 1024)
            .unwrap();
    }
    let before = call(&mut session, "state", "project.get", json!({}));
    let audit = apply(&mut session, "audit", "project.audit", json!({}));
    assert_eq!(
        audit["assets"],
        json!([{"sha256":original,"path":"original.raw","status":"unverified"}])
    );
    assert!(audit["nextCursor"].is_null());
    assert_eq!(
        call(&mut session, "state", "project.get", json!({})),
        before
    );
}

#[test]
fn opening_bundle_resolves_audio_against_the_engine_asset_base() {
    let folder = Folder::new();
    let engine = Engine::default();
    let contexts = engine.contexts.clone();
    let restores = engine.restores.clone();
    let mut session = folder.session(engine);
    apply(
        &mut session,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Audio"}),
    );
    let hash = asset(&folder, &mut session, "take.raw", b"fixture audio");
    apply(
        &mut session,
        "place",
        "audioClip.place",
        json!({"clipId":AVAILABLE,"trackId":TRACK,"assetSha256":hash,"startSample":7,"offsetSamples":1,"lengthSamples":10}),
    );
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"Bare.json"}),
    );
    assert!(!contexts.borrow().last().unwrap().bundle);
    apply(
        &mut session,
        "copy",
        "project.saveAs",
        json!({"path":"Song.xyn"}),
    );
    assert_eq!(contexts.borrow().len(), 1);
    apply(
        &mut session,
        "open",
        "project.open",
        json!({"path":"Song.xyn"}),
    );
    {
        let contexts = contexts.borrow();
        let context = contexts.last().unwrap();
        assert!(context.bundle);
        assert_eq!(
            context.asset_root.as_deref(),
            Some(folder.0.canonicalize().unwrap().join("Song.xyn").as_path())
        );
        let payloads = restores.borrow();
        let payload = payloads.last().unwrap();
        assert_eq!(payload["audioClips"][AVAILABLE]["assetSha256"], hash);
        let path = payload["assets"][&hash]["path"].as_str().unwrap();
        assert_eq!(path, format!("assets/{hash}"));
        assert_eq!(
            context.project_root.as_deref(),
            Some(folder.0.canonicalize().unwrap().as_path())
        );
        assert_eq!(
            fs::read(context.asset_root.as_ref().unwrap().join(path)).unwrap(),
            b"fixture audio"
        );
    }
    let model = apply(&mut session, "view", "project.get", json!({}));
    assert_eq!(model["assets"][&hash]["path"], format!("assets/{hash}"));
    apply(&mut session, "new", "project.new", json!({}));
    assert!(!contexts.borrow().last().unwrap().bundle);
}

#[test]
fn removing_audio_is_acknowledged_undoable_and_replayed_with_exact_clip_metadata() {
    let folder = Folder::new();
    let engine = Engine::default();
    let edits = engine.edits.clone();
    let mut session = folder.session(engine);
    apply(
        &mut session,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Audio"}),
    );
    let hash = asset(&folder, &mut session, "take.raw", b"fixture audio");
    apply(
        &mut session,
        "place",
        "audioClip.place",
        json!({"clipId":AVAILABLE,"trackId":TRACK,"assetSha256":hash,"startSample":7,"offsetSamples":1,"lengthSamples":10,
        "fades":{"startSample":1,"endSample":11,"fadeIn":{"lengthSamples":2,"curve":"linear"}}}),
    );
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"Song.json"}),
    );
    let before =
        apply(&mut session, "before", "project.get", json!({}))["audioClips"][AVAILABLE].clone();
    apply(
        &mut session,
        "remove",
        "audioClip.remove",
        json!({"clipId":AVAILABLE}),
    );
    assert!(
        matches!(edits.borrow().last(), Some(Command::AudioClipRemove(args)) if args.clip_id == AVAILABLE)
    );
    fail(
        &mut session,
        "absent",
        "audioClip.remove",
        json!({"clipId":AVAILABLE}),
        ErrorCode::NotFound,
    );
    apply(&mut session, "undo", "project.undo", json!({}));
    let undone = apply(&mut session, "undone", "project.get", json!({}));
    assert_eq!(undone["audioClips"][AVAILABLE], before);
    apply(&mut session, "redo", "project.redo", json!({}));
    let redone = apply(&mut session, "redone", "project.get", json!({}));
    assert!(redone["audioClips"].get(AVAILABLE).is_none());
    drop(session);
    let mut recovered = folder.session(Engine::default());
    apply(
        &mut recovered,
        "open",
        "project.open",
        json!({"path":"Song.json"}),
    );
    let model = apply(&mut recovered, "get", "project.get", json!({}));
    assert!(model["audioClips"].get(AVAILABLE).is_none());
    assert_eq!(model["assets"][&hash]["path"], "take.raw");
}

#[test]
fn installed_registry_lookups_precede_engine_edits_and_restore_missing_placeholders() {
    use std::collections::BTreeMap;
    use xyn_plugin_scan::{
        Failure, Supervisor,
        queue::{Limits, ScanQueue},
        state::{Entry, SavedStatus, Snapshot},
    };
    let folder = Folder::new();
    let engine = Engine::default();
    let edits = engine.edits.clone();
    let resolved = engine.locations.clone();
    let restored = engine.restores.clone();
    let mut session = folder.session(engine);
    apply(
        &mut session,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Audio"}),
    );
    apply(
        &mut session,
        "old-fx",
        "fx.add",
        json!({"trackId":TRACK,"pluginId":"fixture:missing","instanceId":MISSING}),
    );

    let approved = folder.0.join("available.clap");
    let blocked = folder.0.join("blocked.clap");
    let entry = |id: &str, path: &PathBuf, sha256| {
        json!({
            "path": path.as_os_str().as_encoded_bytes(), "hash": sha256,
            "manifest":{"vendor":"Test","name":id,"format":"CLAP","uid":id,"version":"1","parameters":[]}
        })
    };
    let registry = folder.0.join("plugins.json");
    fs::write(&registry, json!({"version":1,"entries":[
        entry("fixture:available", &approved, [3u8;32]), entry("fixture:blocked", &blocked, [5u8;32])
    ]}).to_string()).unwrap();
    let libraries = session.libraries_mut();
    libraries.load_registry(&registry).unwrap();
    let worker = Supervisor::new("/bin/false".into(), Default::default()).unwrap();
    let mut queue = ScanQueue::new(
        worker,
        Limits {
            max_jobs: 3,
            max_attempts: 2,
            initial_backoff_ms: 1,
            max_backoff_ms: 2,
            batch_attempt_budget: 3,
        },
    );
    queue
        .restore(
            Snapshot {
                entries: vec![Entry {
                    path: blocked,
                    hash: [5; 32],
                    state: SavedStatus::Quarantined {
                        attempts: 1,
                        reason: Failure::BadManifest,
                    },
                }],
            },
            0,
        )
        .unwrap();
    libraries.set_scanner(queue, BTreeMap::new());

    let count = edits.borrow().len();
    fail(
        &mut session,
        "unknown",
        "fx.add",
        json!({"trackId":TRACK,"pluginId":"fixture:unknown","instanceId":AVAILABLE}),
        ErrorCode::NotFound,
    );
    fail(
        &mut session,
        "quarantined",
        "fx.add",
        json!({"trackId":TRACK,"pluginId":"fixture:blocked","instanceId":AVAILABLE}),
        ErrorCode::PermissionDenied,
    );
    assert!(resolved.borrow().is_empty());
    assert_eq!(edits.borrow().len(), count);
    apply(
        &mut session,
        "fx",
        "fx.add",
        json!({"trackId":TRACK,"pluginId":"fixture:available","instanceId":AVAILABLE}),
    );
    apply(
        &mut session,
        "instrument",
        "track.create",
        json!({"trackId":MISSING,"name":"Instrument","kind":"instrument","pluginId":"fixture:available"}),
    );
    let expected = xyn_control::PluginLocation {
        plugin_id: "fixture:available".into(),
        format: xyn_control::PluginFormat::Clap,
        path: approved,
        sha256: [3; 32],
        quarantined: false,
    };
    assert_eq!(
        resolved.borrow().as_slice(),
        &[expected.clone(), expected.clone()]
    );
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"Song.json"}),
    );
    apply(
        &mut session,
        "open",
        "project.open",
        json!({"path":"Song.json"}),
    );
    assert_eq!(resolved.borrow().last(), Some(&expected));
    let snapshots = restored.borrow();
    let model = snapshots.last().unwrap();
    assert_eq!(model["tracks"][TRACK]["effects"][MISSING]["bypass"], true);
    assert_eq!(model["tracks"][TRACK]["effects"][MISSING]["missing"], true);
    assert_eq!(model["tracks"][MISSING]["pluginId"], "fixture:available");
}
fn fixture_id(number: u32) -> String {
    format!("00000000-0000-4000-8000-{number:012}")
}

#[test]
fn clip_edits_preserve_geometry_across_undo_redo_and_journal_replay() {
    let folder = Folder::new();
    let engine = Engine::default();
    let edits = engine.edits.clone();
    let mut session = folder.session(engine);
    let pattern = fixture_id(60);
    let clip = fixture_id(61);
    let second = fixture_id(62);
    let audio = fixture_id(63);
    let other_audio = fixture_id(64);
    for (i, (id, kind)) in [
        (TRACK, "audio"),
        (&other_audio, "audio"),
        (AVAILABLE, "instrument"),
        (MISSING, "instrument"),
    ]
    .into_iter()
    .enumerate()
    {
        apply(
            &mut session,
            &format!("track-{i}"),
            "track.create",
            json!({"trackId":id,"name":"Track","kind":kind}),
        );
    }
    let asset_hash = asset(
        &folder,
        &mut session,
        "clip-source.raw",
        b"clip edit source",
    );
    apply(
        &mut session,
        "pattern",
        "pattern.create",
        json!({"patternId":pattern,"name":"Pattern","lengthSteps":4}),
    );
    apply(
        &mut session,
        "place",
        "clip.place",
        json!({"clipId":clip,"trackId":AVAILABLE,"patternId":pattern,"startTick":1000,"offsetTicks":60,"lengthTicks":300}),
    );
    apply(
        &mut session,
        "second",
        "clip.place",
        json!({"clipId":second,"trackId":MISSING,"patternId":pattern,"startTick":5000}),
    );
    apply(
        &mut session,
        "audio",
        "audioClip.place",
        json!({"clipId":audio,"trackId":TRACK,"assetSha256":asset_hash,"startSample":5,"offsetSamples":1,"lengthSamples":12,
        "fades":{"startSample":1,"endSample":13,"fadeIn":{"lengthSamples":2,"curve":"linear"}}}),
    );
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"Song.json"}),
    );

    let invalid = [
        (
            "clip.move",
            json!({"clipId":clip,"startTick":5000,"trackId":MISSING}),
        ),
        (
            "clip.move",
            json!({"clipId":clip,"startTick":1500,"trackId":TRACK}),
        ),
        ("clip.resize", json!({"clipId":clip,"lengthTicks":0})),
        ("clip.resize", json!({"clipId":clip,"offsetTicks":-1})),
        ("clip.resize", json!({"clipId":clip})),
        (
            "audioClip.move",
            json!({"clipId":audio,"startSample":30,"trackId":MISSING}),
        ),
    ];
    let initial_edits = edits.borrow().len();
    for (i, (route, params)) in invalid.into_iter().enumerate() {
        fail(
            &mut session,
            &format!("invalid-{i}"),
            route,
            params,
            ErrorCode::InvalidArgument,
        );
    }
    for (route, params) in [
        ("clip.move", json!({"clipId":fixture_id(99),"startTick":0})),
        (
            "clip.resize",
            json!({"clipId":fixture_id(99),"lengthTicks":null}),
        ),
        ("clip.remove", json!({"clipId":fixture_id(99)})),
        (
            "audioClip.move",
            json!({"clipId":fixture_id(99),"startSample":0}),
        ),
    ] {
        fail(&mut session, route, route, params, ErrorCode::NotFound);
    }
    assert_eq!(edits.borrow().len(), initial_edits);

    let snapshot = |session: &mut Session<Engine>| {
        let model = apply(session, "get", "project.get", json!({}));
        (model["clips"].clone(), model["audioClips"].clone())
    };
    let steps = [
        (
            "clip.move",
            json!({"clipId":clip,"startTick":1200,"trackId":MISSING}),
        ),
        ("clip.resize", json!({"clipId":clip,"offsetTicks":100})),
        ("clip.resize", json!({"clipId":clip,"lengthTicks":null})),
        ("clip.remove", json!({"clipId":clip})),
        (
            "audioClip.move",
            json!({"clipId":audio,"startSample":30,"trackId":other_audio}),
        ),
    ];
    for (i, (route, args)) in steps.into_iter().enumerate() {
        let before = snapshot(&mut session);
        apply(&mut session, &format!("change-{i}"), route, args);
        assert_eq!(
            edits.borrow().last().unwrap().to_route().unwrap().command,
            route
        );
        let after = snapshot(&mut session);
        match i {
            0 => {
                assert_eq!(after.0[&clip]["startTick"], 1200);
                assert_eq!(after.0[&clip]["trackId"], MISSING);
            }
            1 => {
                assert_eq!(after.0[&clip]["startTick"], 1240);
                assert_eq!(after.0[&clip]["offsetTicks"], 100);
                assert_eq!(after.0[&clip]["lengthTicks"], 260);
            }
            2 => {
                assert_eq!(after.0[&clip]["startTick"], 1240);
                assert!(after.0[&clip].get("lengthTicks").is_none());
            }
            3 => assert!(after.0.get(&clip).is_none()),
            4 => {
                let mut expected = before.1[&audio].clone();
                expected["startSample"] = 30.into();
                expected["trackId"] = other_audio.clone().into();
                assert_eq!(after.1[&audio], expected);
            }
            _ => unreachable!(),
        }
        apply(
            &mut session,
            &format!("undo-{i}"),
            "project.undo",
            json!({}),
        );
        assert_eq!(snapshot(&mut session), before);
        apply(
            &mut session,
            &format!("redo-{i}"),
            "project.redo",
            json!({}),
        );
        assert_eq!(snapshot(&mut session), after);
    }
    let expected = snapshot(&mut session);
    drop(session);
    let mut session = folder.session(Engine::default());
    apply(
        &mut session,
        "replay",
        "project.open",
        json!({"path":"Song.json"}),
    );
    assert_eq!(snapshot(&mut session), expected);
}

#[test]
fn three_clip_moves_commit_and_undo_as_one_transaction() {
    let folder = Folder::new();
    let engine = Engine::default();
    let edits = engine.edits.clone();
    let mut session = folder.session(engine);
    let pattern = fixture_id(70);
    apply(
        &mut session,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Keys","kind":"instrument"}),
    );
    apply(
        &mut session,
        "pattern",
        "pattern.create",
        json!({"patternId":pattern,"name":"Notes","lengthSteps":4}),
    );
    let clips = [fixture_id(71), fixture_id(72), fixture_id(73)];
    for (i, clip) in clips.iter().enumerate() {
        apply(
            &mut session,
            clip,
            "clip.place",
            json!({"clipId":clip,"trackId":TRACK,"patternId":pattern,"startTick":i*960}),
        );
    }
    let before = apply(&mut session, "before", "project.get", json!({}));
    let commands = clips.iter().enumerate().map(|(i, clip)| {
        json!({"command":"clip.move","args":{"clipId":clip,"startTick":5000+i*960}})
    }).collect::<Vec<_>>();
    let mut request = tool_request(
        "bulk".into(),
        "project.transaction".into(),
        json!({"commands":commands}),
        None,
    );
    request.transaction_id = Some("three-clips".into());
    let response = session.dispatch(request);
    assert_eq!(response.status, Status::Applied, "{response:?}");
    assert_eq!(
        edits
            .borrow()
            .iter()
            .filter(|command| matches!(command, Command::ClipMove(_)))
            .count(),
        3
    );
    let moved = apply(&mut session, "moved", "project.get", json!({}));
    assert_eq!(
        moved["undoDepth"].as_u64().unwrap(),
        before["undoDepth"].as_u64().unwrap() + 1
    );
    for (i, clip) in clips.iter().enumerate() {
        assert_eq!(moved["clips"][clip]["startTick"], 5000 + i * 960);
    }
    apply(&mut session, "undo", "project.undo", json!({}));
    assert_eq!(
        apply(&mut session, "undone", "project.get", json!({}))["clips"],
        before["clips"]
    );
    apply(&mut session, "redo", "project.redo", json!({}));
    assert_eq!(
        apply(&mut session, "redone", "project.get", json!({}))["clips"],
        moved["clips"]
    );
}

#[test]
fn audit_reports_an_unavailable_instrument_without_an_effect_instance() {
    let folder = Folder::new();
    let mut session = folder.session(Engine::default());
    apply(
        &mut session,
        "instrument",
        "track.create",
        json!({"trackId":TRACK,"kind":"instrument","name":"Keys","pluginId":"fixture:absent"}),
    );
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"Song.json"}),
    );
    apply(
        &mut session,
        "open",
        "project.open",
        json!({"path":"Song.json"}),
    );
    let audit = apply(&mut session, "audit", "project.audit", json!({}));
    assert_eq!(
        audit["missingPlugins"],
        json!([{"trackId":TRACK,"pluginId":"fixture:absent"}])
    );
}

fn assert_strip_defaults(track: &Value) {
    for (field, value) in [
        ("pan", json!(0.0)),
        ("stereoSeparation", json!(0.0)),
        ("phaseInvert", json!(false)),
        ("swapLR", json!(false)),
        ("fxOff", json!(false)),
        ("solo", json!(false)),
        ("soloSafe", json!(false)),
        ("colour", Value::Null),
        ("displayOrder", json!(0)),
        ("meterTap", json!("postFader")),
        ("input", Value::Null),
    ] {
        assert_eq!(track.get(field), Some(&value), "{field}");
    }
}

#[test]
fn client_reads_neutral_strip_values_for_fresh_and_migrated_projects() {
    let folder = Folder::new();
    let mut session = folder.session(Engine::default());
    let initial = apply(&mut session, "initial", "project.get", json!({}));
    let master = initial["masterTrackId"].as_str().unwrap();
    assert_strip_defaults(&initial["tracks"][master]);
    apply(
        &mut session,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Drums"}),
    );
    let fresh = apply(&mut session, "fresh", "project.get", json!({}));
    assert_strip_defaults(&fresh["tracks"][TRACK]);
    apply(
        &mut session,
        "save-current",
        "project.save",
        json!({"path":"Current.json"}),
    );
    let current = folder.json("Current.json");
    for version in [13, 15] {
        let path = format!("Legacy-{version}.json");
        let mut legacy = current.clone();
        legacy["schemaVersion"] = json!(version);
        fs::write(folder.0.join(&path), serde_json::to_vec(&legacy).unwrap()).unwrap();
        apply(
            &mut session,
            &format!("open-{version}"),
            "project.open",
            json!({"path":path}),
        );
        let view = apply(
            &mut session,
            &format!("view-{version}"),
            "project.get",
            json!({}),
        );
        assert_strip_defaults(&view["tracks"][master]);
        assert_strip_defaults(&view["tracks"][TRACK]);
        apply(
            &mut session,
            &format!("save-{version}"),
            "project.save",
            json!({"path":path}),
        );
        assert_eq!(folder.json(&path)["schemaVersion"], 16);
        assert_eq!(folder.json(&path)["project"], legacy["project"]);
    }
}

#[test]
fn track_creation_reorder_and_input_share_undo_and_journal_rules() {
    let folder = Folder::new();
    let engine = Engine::default();
    let edits = engine.edits.clone();
    let restores = engine.restores.clone();
    let mut session = folder.session(engine);
    fail(
        &mut session,
        "invalid-color",
        "track.create",
        json!({"trackId":TRACK,"name":"Invalid","colour":"blue"}),
        ErrorCode::InvalidArgument,
    );
    apply(
        &mut session,
        "audio",
        "track.create",
        json!({"trackId":TRACK,"name":"Audio","colour":"#A1b2C3","displayOrder":-3}),
    );
    let created = apply(&mut session, "created", "project.get", json!({}));
    assert_eq!(created["undoDepth"], 1);
    assert_eq!(created["tracks"][TRACK]["colour"], "#A1b2C3");
    assert_eq!(created["tracks"][TRACK]["displayOrder"], -3);
    apply(&mut session, "undo-create", "project.undo", json!({}));
    assert!(
        apply(&mut session, "gone", "project.get", json!({}))["tracks"]
            .get(TRACK)
            .is_none()
    );
    apply(&mut session, "redo-create", "project.redo", json!({}));
    apply(
        &mut session,
        "instrument",
        "track.create",
        json!({"trackId":AVAILABLE,"name":"Keys","kind":"instrument"}),
    );
    apply(
        &mut session,
        "bus",
        "bus.create",
        json!({"trackId":MISSING,"name":"Audition"}),
    );
    let master = created["masterTrackId"].as_str().unwrap();
    for (index, order) in [
        json!([MISSING, TRACK]),
        json!([MISSING, TRACK, TRACK]),
        json!([MISSING, TRACK, master]),
    ]
    .into_iter()
    .enumerate()
    {
        fail(
            &mut session,
            &format!("bad-order-{index}"),
            "track.reorder",
            json!({"trackIds":order}),
            ErrorCode::InvalidArgument,
        );
    }
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"Song.json"}),
    );
    edits.borrow_mut().clear();
    apply(
        &mut session,
        "reorder",
        "track.reorder",
        json!({"trackIds":[MISSING, AVAILABLE, TRACK]}),
    );
    let reordered = apply(&mut session, "reordered", "project.get", json!({}));
    for (position, id) in [MISSING, AVAILABLE, TRACK].into_iter().enumerate() {
        assert_eq!(reordered["tracks"][id]["displayOrder"], position);
    }
    assert_eq!(reordered["tracks"][master]["displayOrder"], 0);
    apply(&mut session, "undo-order", "project.undo", json!({}));
    assert_eq!(
        apply(&mut session, "previous", "project.get", json!({}))["tracks"][TRACK]["displayOrder"],
        -3
    );
    apply(&mut session, "redo-order", "project.redo", json!({}));

    let input = json!({"kind":"hardware","channels":[2,3]});
    for (id, track) in [("instrument-input", AVAILABLE), ("bus-input", MISSING)] {
        fail(
            &mut session,
            id,
            "track.setInput",
            json!({"trackId":track,"input":input}),
            ErrorCode::InvalidArgument,
        );
    }
    fail(
        &mut session,
        "missing-input",
        "track.setInput",
        json!({"trackId":TRACK}),
        ErrorCode::InvalidArgument,
    );
    apply(
        &mut session,
        "set-input",
        "track.setInput",
        json!({"trackId":TRACK,"input":input}),
    );
    let before = apply(&mut session, "assigned", "project.get", json!({}));
    assert_eq!(before["tracks"][TRACK]["input"], input);
    assert_eq!(before["tracks"][AVAILABLE]["input"], Value::Null);
    assert!(edits.borrow().is_empty());
    apply(
        &mut session,
        "clear-input",
        "track.setInput",
        json!({"trackId":TRACK,"input":null}),
    );
    assert_eq!(
        apply(&mut session, "cleared", "project.get", json!({}))["tracks"][TRACK]["input"],
        Value::Null
    );
    apply(&mut session, "undo-clear", "project.undo", json!({}));
    assert!(
        restores.borrow().last().unwrap()["tracks"][TRACK]
            .get("input")
            .is_none()
    );
    drop(session);

    let mut recovered = folder.session(Engine::default());
    apply(
        &mut recovered,
        "reopen",
        "project.open",
        json!({"path":"Song.json"}),
    );
    let view = apply(&mut recovered, "recovered", "project.get", json!({}));
    assert_eq!(view["tracks"][TRACK]["input"], input);
    assert_eq!(view["tracks"][TRACK]["displayOrder"], 2);
    apply(
        &mut recovered,
        "checkpoint",
        "project.save",
        json!({"path":"Song.json"}),
    );
    assert_eq!(
        folder.json("Song.json")["project"]["tracks"][TRACK]["input"],
        input
    );
}

#[test]
fn effect_display_names_use_the_manifest_then_the_registry_then_the_descriptor() {
    let folder = Folder::new();
    let mut session = folder.session(Engine::default());
    let registry = folder.0.join("registry.json");
    fs::write(
        &registry,
        json!({"schemaVersion":1,"plugins":[
            {"pluginId":"fixture:manifest","name":"Registry name for the same descriptor"},
            {"pluginId":"fixture:registry","name":"Registry name"}
        ]})
        .to_string(),
    )
    .unwrap();
    session.libraries_mut().load_registry(&registry).unwrap();
    let manifest = serde_json::from_value(json!({
        "schemaVersion":1,"pluginId":"fixture:manifest","displayName":"Manifest name",
        "compatiblePluginVersions":["1"],"parameters":{},"inputs":[],
        "role":"other","instanceScope":"track","mcpParameterControl":false
    }))
    .unwrap();
    session.register_plugin_manifest(manifest, "1").unwrap();
    apply(
        &mut session,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Audio"}),
    );
    for (id, descriptor, name) in [
        (AVAILABLE, "fixture:manifest", "Manifest name"),
        (MISSING, "fixture:registry", "Registry name"),
        (
            "00000000-0000-4000-8000-000000000010",
            "fixture:literal",
            "fixture:literal",
        ),
    ] {
        apply(
            &mut session,
            id,
            "fx.add",
            json!({"trackId":TRACK,"instanceId":id,"pluginId":descriptor}),
        );
        let view = apply(&mut session, name, "project.get", json!({}));
        assert_eq!(view["tracks"][TRACK]["effects"][id]["displayName"], name);
    }
    apply(
        &mut session,
        "save",
        "project.save",
        json!({"path":"Song.json"}),
    );
    assert!(
        folder.json("Song.json")["project"]["tracks"][TRACK]["effects"][AVAILABLE]
            .get("displayName")
            .is_none()
    );
}
