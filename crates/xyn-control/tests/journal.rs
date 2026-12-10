use std::cell::Cell;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};
use xyn_control::{EngineControl, Session, storage::RootedProjectStore};
use xyn_protocol::{Command, Error, ErrorCode, Response, Status, tool_request};

const FILE: &str = "mix.json";
const TRACK: &str = "00000000-0000-4000-8000-000000000001";
const BUS: &str = "00000000-0000-4000-8000-000000000002";
const SEND: &str = "00000000-0000-4000-8000-000000000003";

#[derive(Debug, Default)]
struct MockEngine {
    applies: usize,
    restores: Rc<Cell<usize>>,
}

impl EngineControl for MockEngine {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        self.applies += 1;
        Ok(())
    }

    fn apply_transaction(&mut self, commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        self.applies += commands.len();
        Ok(())
    }

    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        self.restores.set(self.restores.get() + 1);
        Ok(())
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "xyn-journal-test-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn journal(&self) -> PathBuf {
        self.0.join(".xyn-journals").join(FILE)
    }

    fn lock(&self) -> PathBuf {
        self.0.join(".xyn-locks").join(FILE)
    }

    fn checkpoint(&self) -> PathBuf {
        self.0.join(FILE)
    }

    fn session(&self) -> Session<MockEngine> {
        session(&self.0, MockEngine::default())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn session(path: &Path, engine: MockEngine) -> Session<MockEngine> {
    Session::new(engine).with_project_store(RootedProjectStore::new(path).unwrap())
}

fn call(session: &mut Session<MockEngine>, id: &str, route: &str, args: Value) -> Response {
    session.dispatch(tool_request(id.into(), route.into(), args, None))
}

fn applied(response: Response) -> Response {
    assert_eq!(response.status, Status::Applied, "{response:?}");
    response
}

fn failed(response: Response, code: ErrorCode) {
    assert_eq!(response.status, Status::Failed, "{response:?}");
    assert_eq!(response.error.unwrap().code, code);
}

fn save(session: &mut Session<MockEngine>, id: &str) -> Response {
    applied(call(session, id, "project.save", json!({"path": FILE})))
}

fn open(session: &mut Session<MockEngine>, id: &str) -> Response {
    applied(call(session, id, "project.open", json!({"path": FILE})))
}

fn seed(session: &mut Session<MockEngine>) {
    applied(call(
        session,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Drums"}),
    ));
    save(session, "first-save");
}

fn gain(session: &mut Session<MockEngine>, id: &str, db: i32) -> Response {
    call(
        session,
        id,
        "track.set",
        json!({"trackId":TRACK,"gainDb":db}),
    )
}

fn snapshot(session: &mut Session<MockEngine>) -> Value {
    applied(call(session, "snapshot", "project.get", json!({})))
        .result
        .unwrap()
}

fn crash_child(path: &Path) -> ! {
    let mut session = session(path, MockEngine::default());
    seed(&mut session);
    if std::env::var_os("XYN_TEST_CRASH_AFTER_EDITS").is_some() {
        applied(gain(&mut session, "set-gain", -6));
        let mut request = tool_request(
            "batch".into(),
            "project.transaction".into(),
            json!({"commands":[
                {"command":"bus.create","args":{"trackId":BUS,"name":"Bus"}},
                {"command":"send.add","args":{"sendId":SEND,"sourceTrackId":TRACK,"targetBusId":BUS,"tap":"preFader","gainDb":-4}}
            ]}),
            Some(2),
        );
        request.transaction_id = Some("batch".into());
        applied(session.dispatch(request));
        applied(call(&mut session, "undo", "project.undo", json!({})));
        applied(call(&mut session, "redo", "project.redo", json!({})));
    }
    // Leave the owner marker behind and let the OS release the descriptor lock.
    process::exit(0);
}

#[test]
fn crash_replays_a_validated_prefix_and_requires_explicit_takeover() {
    if let Some(path) = std::env::var_os("XYN_TEST_CRASH_DIRECTORY") {
        crash_child(Path::new(&path));
    }
    for after_edits in [false, true] {
        let folder = Folder::new();
        let mut child = process::Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "crash_replays_a_validated_prefix_and_requires_explicit_takeover",
            ])
            .env("XYN_TEST_CRASH_DIRECTORY", &folder.0)
            .env_remove("XYN_TEST_CRASH_AFTER_EDITS");
        if after_edits {
            child.env("XYN_TEST_CRASH_AFTER_EDITS", "1");
        }
        let output = child.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(!fs::read(folder.lock()).unwrap().is_empty());
        let engine = MockEngine::default();
        let restores = engine.restores.clone();
        let mut session = session(&folder.0, engine);
        failed(
            call(&mut session, "stale", "project.open", json!({"path":FILE})),
            ErrorCode::StaleProjectLock,
        );
        assert_eq!(restores.get(), 0);
        let response = applied(call(
            &mut session,
            "takeover",
            "project.open",
            json!({"path":FILE,"takeOverStaleLock":true}),
        ));
        assert_eq!(restores.get(), 1);
        assert_eq!(response.revision, if after_edits { 5 } else { 1 });
        let state = snapshot(&mut session);
        assert_eq!(state["undoDepth"], 0);
        if after_edits {
            assert_eq!(response.result.unwrap()["recoveredEdits"], 4);
            assert_eq!(state["tracks"][TRACK]["gainDb"], -6.0);
            assert_eq!(state["sends"][SEND]["targetBusId"], BUS);
        } else {
            assert!(response.result.is_none());
            assert_eq!(state["tracks"][TRACK]["gainDb"], 0.0);
        }
        drop(session);
        assert_eq!(fs::metadata(folder.lock()).unwrap().len(), 0);
    }
}

#[test]
fn torn_tail_is_reported_and_cut_without_losing_the_good_prefix() {
    let folder = Folder::new();
    let mut writer = folder.session();
    seed(&mut writer);
    applied(gain(&mut writer, "first-edit", -6));
    drop(writer);
    let prefix = fs::read(folder.journal()).unwrap();
    OpenOptions::new()
        .append(true)
        .open(folder.journal())
        .unwrap()
        .write_all(b"1234")
        .unwrap();

    let mut recovery = folder.session();
    let response = open(&mut recovery, "recover");
    assert_eq!(response.revision, 2);
    let report = response.result.unwrap();
    assert_eq!(report["recoveredEdits"], 1);
    assert!(
        report["journalWarning"]
            .as_str()
            .unwrap()
            .contains("incomplete record")
    );
    assert_eq!(fs::read(folder.journal()).unwrap(), prefix);
    assert_eq!(snapshot(&mut recovery)["tracks"][TRACK]["gainDb"], -6.0);
    applied(gain(&mut recovery, "append-after-cut", -8));
    drop(recovery);

    let mut reopened = folder.session();
    assert_eq!(
        open(&mut reopened, "reopen").result.unwrap()["recoveredEdits"],
        2
    );
    assert_eq!(snapshot(&mut reopened)["tracks"][TRACK]["gainDb"], -8.0);
    save(&mut reopened, "clean");
    assert_eq!(fs::metadata(folder.journal()).unwrap().len(), 0);
}

#[test]
fn corrupt_middle_stops_replay_and_a_reader_does_not_repair_the_tail() {
    let folder = Folder::new();
    let mut writer = folder.session();
    seed(&mut writer);
    for (id, db) in [("valid", -6), ("corrupt", -9), ("past-corruption", -12)] {
        applied(gain(&mut writer, id, db));
    }
    drop(writer);
    let mut journal = fs::read(folder.journal()).unwrap();
    let first = journal.iter().position(|&byte| byte == b'\n').unwrap() + 1;
    journal[first] = if journal[first] == b'0' { b'1' } else { b'0' };
    fs::write(folder.journal(), &journal).unwrap();

    let mut reader = folder.session();
    let report = applied(call(
        &mut reader,
        "read-only",
        "project.open",
        json!({"path":FILE,"readOnly":true}),
    ))
    .result
    .unwrap();
    assert_eq!(report["recoveredEdits"], 1);
    assert!(
        report["journalWarning"]
            .as_str()
            .unwrap()
            .contains("checksum mismatch")
    );
    assert_eq!(fs::read(folder.journal()).unwrap(), journal);
    assert_eq!(snapshot(&mut reader)["tracks"][TRACK]["gainDb"], -6.0);
    failed(
        gain(&mut reader, "blocked-edit", -1),
        ErrorCode::PermissionDenied,
    );
    failed(
        call(
            &mut reader,
            "blocked-save",
            "project.save",
            json!({"path":FILE}),
        ),
        ErrorCode::PermissionDenied,
    );

    let mut recovery = folder.session();
    assert_eq!(
        open(&mut recovery, "recover").result.unwrap()["recoveredEdits"],
        1
    );
    assert_eq!(fs::read(folder.journal()).unwrap(), journal[..first]);
    assert_eq!(snapshot(&mut recovery)["tracks"][TRACK]["gainDb"], -6.0);
}

#[test]
fn writer_is_exclusive_and_read_only_open_can_see_acknowledged_edits() {
    let folder = Folder::new();
    let mut writer = folder.session();
    let mut other = folder.session();
    seed(&mut writer);
    applied(gain(&mut writer, "unsaved", -7));
    failed(
        call(&mut other, "locked", "project.open", json!({"path":FILE})),
        ErrorCode::ProjectLocked,
    );
    failed(
        call(
            &mut other,
            "locked-takeover",
            "project.open",
            json!({"path":FILE,"takeOverStaleLock":true}),
        ),
        ErrorCode::ProjectLocked,
    );
    failed(
        call(
            &mut other,
            "locked-save",
            "project.save",
            json!({"path":FILE}),
        ),
        ErrorCode::ProjectLocked,
    );
    let read = applied(call(
        &mut other,
        "reader",
        "project.open",
        json!({"path":FILE,"readOnly":true}),
    ));
    assert_eq!(read.result.unwrap()["recoveredEdits"], 1);
    assert_eq!(snapshot(&mut other)["tracks"][TRACK]["gainDb"], -7.0);
    drop(writer);
    assert_eq!(
        open(&mut other, "reopen-as-writer").result.unwrap()["recoveredEdits"],
        1
    );
    applied(gain(&mut other, "write-now", -8));
}

#[test]
fn crash_after_checkpoint_rename_cannot_reapply_the_old_journal() {
    let folder = Folder::new();
    let mut writer = folder.session();
    seed(&mut writer);
    applied(gain(&mut writer, "after-save", -12));
    let old = fs::read(folder.journal()).unwrap();
    save(&mut writer, "cover-journal");
    assert_eq!(fs::metadata(folder.journal()).unwrap().len(), 0);
    let saved: Value = serde_json::from_slice(&fs::read(folder.checkpoint()).unwrap()).unwrap();
    assert_eq!(saved["revision"], 2);
    // Equivalent on-disk pair to interruption after checkpoint rename but before truncation.
    fs::write(folder.journal(), &old).unwrap();
    drop(writer);

    let mut recovered = folder.session();
    let report = open(&mut recovered, "open").result.unwrap();
    assert_eq!(report["recoveredEdits"], 0);
    assert!(
        report["journalWarning"]
            .as_str()
            .unwrap()
            .contains("different checkpoint")
    );
    assert_eq!(snapshot(&mut recovered)["tracks"][TRACK]["gainDb"], -12.0);
    assert_eq!(fs::metadata(folder.journal()).unwrap().len(), 0);
}

#[test]
fn journal_io_failure_reports_the_applied_edit_and_requires_a_checkpoint() {
    use std::os::unix::fs::symlink;

    let folder = Folder::new();
    let mut writer = folder.session();
    seed(&mut writer);
    let sidecar_directory = folder.journal().parent().unwrap().to_owned();
    symlink(&folder.0, &sidecar_directory).unwrap();
    let applied_edit = applied(gain(&mut writer, "applied-but-warn", -6));
    assert_eq!(applied_edit.revision, 2);
    assert!(
        applied_edit.result.unwrap()["journalWarning"]
            .as_str()
            .unwrap()
            .contains("journal sync failed")
    );
    failed(gain(&mut writer, "no-more", -9), ErrorCode::IoError);
    assert_eq!(snapshot(&mut writer)["tracks"][TRACK]["gainDb"], -6.0);
    fs::remove_file(sidecar_directory).unwrap();
    save(&mut writer, "repair");
    applied(gain(&mut writer, "durable-again", -8));
    drop(writer);
    let mut reopened = folder.session();
    assert_eq!(
        open(&mut reopened, "reopen").result.unwrap()["recoveredEdits"],
        1
    );
    assert_eq!(snapshot(&mut reopened)["tracks"][TRACK]["gainDb"], -8.0);
}

#[test]
fn schema_three_checkpoint_starts_at_revision_zero_and_saves_in_current_schema() {
    let folder = Folder::new();
    let mut writer = folder.session();
    seed(&mut writer);
    drop(writer);
    let mut doc: Value = serde_json::from_slice(&fs::read(folder.checkpoint()).unwrap()).unwrap();
    doc["schemaVersion"] = 3.into();
    for name in [
        "assets",
        "audioClips",
        "tempoMap",
        "automationLanes",
        "scenes",
        "sceneOrder",
    ] {
        doc["project"].as_object_mut().unwrap().remove(name);
    }
    doc.as_object_mut().unwrap().remove("revision");
    fs::write(folder.checkpoint(), serde_json::to_vec(&doc).unwrap()).unwrap();

    let mut migrated = folder.session();
    assert_eq!(open(&mut migrated, "open").revision, 1);
    applied(gain(&mut migrated, "edit", -9));
    drop(migrated);
    let mut reopened = folder.session();
    assert_eq!(open(&mut reopened, "recover-v3").revision, 2);
    save(&mut reopened, "upgrade");
    let saved: Value = serde_json::from_slice(&fs::read(folder.checkpoint()).unwrap()).unwrap();
    assert_eq!(saved["schemaVersion"], 16);
    assert_eq!(saved["revision"], 2);
    assert_eq!(saved["project"]["tracks"][TRACK]["gainDb"], -9.0);
}

#[test]
fn higher_revision_foreign_checkpoint_preserves_uncovered_edits() {
    let folder = Folder::new();
    let mut writer = folder.session();
    seed(&mut writer);
    applied(gain(&mut writer, "newer-edit", -7));
    drop(writer);
    let journal = fs::read(folder.journal()).unwrap();
    let mut doc: Value = serde_json::from_slice(&fs::read(folder.checkpoint()).unwrap()).unwrap();
    doc["project"]["tracks"][TRACK]["name"] = "Different checkpoint".into();
    doc["revision"] = 9.into();
    fs::write(folder.checkpoint(), serde_json::to_vec(&doc).unwrap()).unwrap();

    let mut recovered = folder.session();
    let report = open(&mut recovered, "open").result.unwrap();
    assert_eq!(report["recoveredEdits"], 0);
    assert!(
        report["journalWarning"]
            .as_str()
            .unwrap()
            .contains("journal preserved")
    );
    assert_eq!(snapshot(&mut recovered)["tracks"][TRACK]["gainDb"], 0.0);
    assert_eq!(fs::read(folder.journal()).unwrap(), journal);
    failed(gain(&mut recovered, "blocked", -8), ErrorCode::IoError);
    let checkpoint = fs::read(folder.checkpoint()).unwrap();
    failed(
        call(
            &mut recovered,
            "unsafe-save",
            "project.save",
            json!({"path":FILE}),
        ),
        ErrorCode::IoError,
    );
    assert_eq!(fs::read(folder.checkpoint()).unwrap(), checkpoint);
    assert_eq!(fs::read(folder.journal()).unwrap(), journal);
    applied(call(
        &mut recovered,
        "save-copy",
        "project.save",
        json!({"path":"copy.json"}),
    ));
    assert_eq!(fs::read(folder.checkpoint()).unwrap(), checkpoint);
    assert_eq!(fs::read(folder.journal()).unwrap(), journal);
}

#[test]
fn saved_coverage_must_match_the_exact_journal() {
    let folder = Folder::new();
    let mut writer = folder.session();
    seed(&mut writer);
    applied(gain(&mut writer, "first", -6));
    let prefix = fs::read(folder.journal()).unwrap();
    applied(gain(&mut writer, "second", -8));
    save(&mut writer, "cover");
    fs::write(folder.journal(), &prefix).unwrap();
    drop(writer);

    let mut reader = folder.session();
    let report = open(&mut reader, "open").result.unwrap();
    assert_eq!(report["recoveredEdits"], 0);
    assert!(
        report["journalWarning"]
            .as_str()
            .unwrap()
            .contains("journal preserved")
    );
    assert_eq!(fs::read(folder.journal()).unwrap(), prefix);
    failed(gain(&mut reader, "blocked", -7), ErrorCode::IoError);
}

#[test]
fn parallel_process_spawns_do_not_delay_an_explicit_writer_close() {
    let folder = Folder::new();
    seed(&mut folder.session());
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..32 {
                assert!(process::Command::new("true").status().unwrap().success());
            }
        });
        for i in 0..32 {
            let mut writer = folder.session();
            open(&mut writer, &format!("open-{i}"));
        }
    });
}

#[test]
fn schema_seven_history_at_the_legacy_limit_replays_and_saves() {
    const LEGACY_LIMIT: usize = 2 * 1024 * 1024;
    const MASTER: &str = "00000000-0000-0000-0000-000000000000";
    let folder = Folder::new();
    let mut model: Value =
        serde_json::from_str(include_str!("fixtures/c2-schema7-budget.json")).unwrap();
    let checkpoint = json!({"schemaVersion":7,"revision":0,"project":model}).to_string();
    fs::write(folder.checkpoint(), &checkpoint).unwrap();

    let mut remaining = LEGACY_LIMIT;
    'patterns: for index in 1..=16 {
        let pattern = format!("00000000-0000-4000-8000-{index:012}");
        model["patterns"][&pattern] = json!({"name":"Legacy","steps":vec![0;18],"notes":[]});
        remaining = LEGACY_LIMIT - serde_json::to_vec(&model).unwrap().len();
        let notes = model["patterns"][&pattern]["notes"].as_array_mut().unwrap();
        for tick in 0..4096 {
            let note = json!({"startTick":tick,"lengthTicks":1,"pitch":60,"velocity":96});
            let width = serde_json::to_vec(&note).unwrap().len() + usize::from(!notes.is_empty());
            if width > remaining {
                break 'patterns;
            }
            notes.push(note);
            remaining -= width;
        }
    }
    model["tracks"][MASTER]["name"] = format!("Master{}", "x".repeat(remaining)).into();
    assert_eq!(serde_json::to_vec(&model).unwrap().len(), LEGACY_LIMIT);
    let crc32 = |bytes: &[u8]| {
        let mut crc = u32::MAX;
        for byte in bytes {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
            }
        }
        !crc
    };
    let record = json!({
        "checkpoint":{"revision":0,"checksum":crc32(checkpoint.as_bytes())},
        "previousRevision":0,"revision":1,
        "edit":{"kind":"undo","schemaVersion":7,"project":model}
    })
    .to_string();
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    fs::DirBuilder::new()
        .mode(0o700)
        .create(folder.journal().parent().unwrap())
        .unwrap();
    writeln!(
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(folder.journal())
            .unwrap(),
        "{:08x} {record}",
        crc32(record.as_bytes())
    )
    .unwrap();
    let mut migrated = folder.session();
    let report = open(&mut migrated, "recover-large-v7").result.unwrap();
    assert_eq!(report["recoveredEdits"], 1, "{report}");
    save(&mut migrated, "save-migrated");
    let saved = fs::read(folder.checkpoint()).unwrap();
    assert!(saved.len() > LEGACY_LIMIT + 256);
    let saved: Value = serde_json::from_slice(&saved).unwrap();
    let ids = &saved["project"]["patterns"][TRACK]["notes"];
    assert_eq!(ids.as_array().unwrap().len(), 4096);
    assert_eq!(ids[0]["noteId"].as_str().unwrap().len(), 36);
    assert_ne!(ids[0]["noteId"], ids[1]["noteId"]);
    drop(migrated);
    let mut reopened = folder.session();
    open(&mut reopened, "reopen-migrated");
}
