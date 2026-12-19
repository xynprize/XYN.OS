use std::{
    env, fs, io,
    os::unix::{
        fs::DirBuilderExt,
        net::{UnixDatagram, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, Command as Process, ExitStatus, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};

use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};
use xyn_control::{
    EngineControl,
    unix::{LocalListener, call, subscribe},
};
use xyn_daemon::{DaemonConfig, run};
use xyn_protocol::{Command, Error, EventKind, Response, Status, tool_request};

const TRACK: &str = "00000000-0000-4000-8000-000000000001";
const EXTRA: &str = "00000000-0000-4000-8000-000000000002";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        // Each edit fsyncs before replying. Keep host disk stalls out of the
        // three-second socket deadline without retrying an ambiguous edit.
        Self::in_roots(Path::new("/dev/shm"), &env::temp_dir())
    }

    fn in_roots(preferred: &Path, fallback: &Path) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "xynd-life-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let create = |base: &Path| -> io::Result<Self> {
            let root = base.join(&name);
            fs::DirBuilder::new().mode(0o700).create(&root)?;
            Ok(Self(root))
        };
        create(preferred).or_else(|_| create(fallback)).unwrap()
    }

    fn socket(&self) -> PathBuf {
        self.0.join("xyn/control.sock")
    }

    fn projects(&self) -> PathBuf {
        self.0.join("projects")
    }

    fn binary(&self) -> Process {
        let mut command = self.default_binary();
        command.arg("--projects").arg(self.projects());
        command
    }

    fn default_binary(&self) -> Process {
        let mut command = Process::new(env!("CARGO_BIN_EXE_xynd"));
        command
            .env("XDG_RUNTIME_DIR", &self.0)
            .env_remove("NOTIFY_SOCKET")
            .env_remove("WATCHDOG_USEC")
            .env_remove("WATCHDOG_PID");
        command
    }

    fn start(&self, mut process: Process) -> DaemonChild {
        let mut service = DaemonChild(process.spawn().unwrap());
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            match UnixStream::connect(self.socket()) {
                Ok(_) => return service,
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) => {}
                Err(err) => panic!("could not connect to daemon: {err}"),
            }
            assert!(
                service.0.try_wait().unwrap().is_none(),
                "daemon stopped before bind"
            );
            assert!(Instant::now() < until, "daemon did not bind");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn start_paused_engine(&self) -> DaemonChild {
        let mut process = Process::new(env::current_exe().unwrap());
        process
            .args(["--ignored", "--exact", "paused_daemon_process"])
            .env("XYND_TEST_ROOT", &self.0)
            .env_remove("NOTIFY_SOCKET")
            .stdout(Stdio::null());
        self.start(process)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn lifecycle_storage_prefers_shared_memory_and_falls_back_when_unavailable() {
    let base = Fixture::new();
    let preferred = base.0.join("shm");
    fs::create_dir(&preferred).unwrap();
    let first = Fixture::in_roots(&preferred, &base.0);
    assert_eq!(first.0.parent(), Some(preferred.as_path()));
    drop(first);
    fs::remove_dir(&preferred).unwrap();
    let second = Fixture::in_roots(&preferred, &base.0);
    assert_eq!(second.0.parent(), Some(base.0.as_path()));
}

struct DaemonChild(Child);

impl DaemonChild {
    fn stop(&mut self, signal: Signal) -> ExitStatus {
        self.signal(signal);
        self.wait_for_exit()
    }

    fn signal(&self, signal: Signal) {
        kill_process(Pid::from_raw(self.0.id() as i32).unwrap(), signal).unwrap();
    }

    fn wait_for_exit(&mut self) -> ExitStatus {
        let until = Instant::now() + Duration::from_secs(6);
        loop {
            if let Some(result) = self.0.try_wait().unwrap() {
                return result;
            }
            assert!(Instant::now() < until, "daemon did not stop");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn wait_until(description: &str, ready: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(2);
    while !ready() {
        assert!(
            Instant::now() < until,
            "timed out waiting for {description}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

impl Drop for DaemonChild {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn request(path: &Path, id: &str, route: &str, args: Value) -> Response {
    let reply = call(path, &tool_request(id.into(), route.into(), args, None)).unwrap();
    assert_eq!(reply.status, Status::Applied, "{reply:?}");
    reply
}

#[test]
fn reports_the_effective_project_and_sample_paths_without_creating_samples() {
    let fixture = Fixture::new();
    let home = fixture.0.join("home");
    let default_root = home.join("XynOS/Projects");
    for (mut command, expected_root) in [
        (fixture.default_binary(), default_root),
        (fixture.binary(), fixture.projects()),
    ] {
        command
            .env("HOME", &home)
            .env("XDG_STATE_HOME", home.join("state"));
        let mut child = fixture.start(command);
        let response = request(&fixture.socket(), "paths", "service.paths", json!({}));
        let root = expected_root.canonicalize().unwrap();
        let samples = root.join("Samples");
        assert_eq!(response.revision, 0);
        assert_eq!(
            response.result,
            Some(json!({"projectsRoot":root,"sampleImportDir":samples}))
        );
        assert!(!samples.exists());
        assert!(child.stop(Signal::TERM).success());
    }
}

#[test]
fn term_saves_at_same_revision_and_notifies_before_closing_streams() {
    let fixture = Fixture::new();
    let notify_path = fixture.0.join("notify");
    let notify = UnixDatagram::bind(&notify_path).unwrap();
    notify
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut command = fixture.binary();
    command
        .env("NOTIFY_SOCKET", notify_path)
        .env("WATCHDOG_USEC", "200000");
    let mut child = fixture.start(command);
    let mut frame = [0; 128];
    let mut notice = || {
        let len = notify.recv(&mut frame).unwrap();
        String::from_utf8(frame[..len].to_owned()).unwrap()
    };
    assert_eq!(notice(), "READY=1");
    assert_eq!(notice(), "WATCHDOG=1");

    let socket = fixture.socket();
    request(&socket, "save", "project.save", json!({"path":"Song.json"}));
    request(
        &socket,
        "create",
        "track.create",
        json!({"trackId":TRACK,"name":"Before stop"}),
    );
    let revision = request(&socket, "play", "transport.play", json!({})).revision;
    let (ack, reader) = subscribe(
        &socket,
        &tool_request(
            "events".into(),
            "events.subscribe".into(),
            json!({"kinds":["model"]}),
            None,
        ),
    )
    .unwrap();
    assert_eq!(ack.revision, revision);
    let mut reader = reader.unwrap();
    assert!(child.stop(Signal::TERM).success());
    let shutdown = reader.read_event().unwrap().unwrap();
    assert_eq!(shutdown.kind, EventKind::Shutdown);
    assert_eq!(shutdown.revision, revision);
    assert!(reader.read_event().unwrap().is_none());
    loop {
        let event = notice();
        if event == "STOPPING=1" {
            break;
        }
        assert_eq!(event, "WATCHDOG=1");
    }
    assert!(!socket.exists());
    let checkpoint: Value =
        serde_json::from_slice(&fs::read(fixture.projects().join("Song.json")).unwrap()).unwrap();
    assert_eq!(checkpoint["revision"], revision);
    assert_eq!(
        checkpoint["project"]["tracks"][TRACK]["name"],
        "Before stop"
    );
    assert_eq!(
        fs::metadata(fixture.projects().join(".xyn-journals/Song.json"))
            .unwrap()
            .len(),
        0
    );
    let mut restarted = fixture.start(fixture.binary());
    let reopened = request(&socket, "get", "project.get", json!({}));
    assert_eq!(reopened.revision, revision);
    assert_eq!(
        reopened.result.unwrap()["tracks"][TRACK]["name"],
        "Before stop"
    );
    assert!(restarted.stop(Signal::INT).success());
}

#[test]
fn second_daemon_cannot_take_the_journal_writer_lock() {
    let fixture = Fixture::new();
    let mut child = fixture.start(fixture.binary());
    let alternate_runtime = fixture.0.join("other-runtime");
    fs::create_dir(&alternate_runtime).unwrap();
    let other = fixture
        .binary()
        .env("XDG_RUNTIME_DIR", &alternate_runtime)
        .output()
        .unwrap();
    assert_eq!(other.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&other.stderr).contains("already running: journal writer lock")
    );
    assert!(!alternate_runtime.join("xyn/control.sock").exists());
    assert_eq!(
        request(&fixture.socket(), "still-running", "project.get", json!({})).revision,
        0
    );
    assert!(child.stop(Signal::TERM).success());
}

#[test]
fn startup_preserves_a_live_listener_and_refuses_to_replace_a_regular_file() {
    let fixture = Fixture::new();
    let endpoint = LocalListener::bind(&fixture.0.join("xyn")).unwrap();
    let output = fixture.binary().output().unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("already running"));
    assert!(fixture.socket().exists());
    // The successful connection remains queued on the existing listener.
    endpoint.set_nonblocking(true).unwrap();
    endpoint.accept().unwrap();
    drop(endpoint);

    fs::write(fixture.socket(), b"keep this file").unwrap();
    let output = fixture.binary().output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("refusing to replace"));
    assert_eq!(fs::read(fixture.socket()).unwrap(), b"keep this file");
}

struct PauseTransaction(PathBuf);

impl EngineControl for PauseTransaction {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }

    fn apply_transaction(&mut self, _: &[Command]) -> Result<(), (Option<usize>, Error)> {
        // Let the parent signal while the request is in flight and decide
        // whether this process ever acknowledges the transaction.
        fs::write(self.0.join("entered"), b"entered").unwrap();
        while !self.0.join("release").exists() {
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

#[test]
#[ignore = "subprocess entry point for lifecycle fixtures"]
fn paused_daemon_process() {
    let Some(root) = env::var_os("XYND_TEST_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    run(
        PauseTransaction(root.clone()),
        DaemonConfig::new(root.join("xyn"), root.join("projects")).unwrap(),
    )
    .unwrap();
}

#[test]
fn sigkill_during_transaction_recovers_previous_ack_and_stale_socket() {
    let fixture = Fixture::new();
    let mut crashed = fixture.start_paused_engine();
    let socket = fixture.socket();
    request(&socket, "save", "project.save", json!({"path":"Song.json"}));
    let last = request(
        &socket,
        "ack",
        "track.create",
        json!({"trackId":TRACK,"name":"Committed"}),
    );
    let crash_socket = socket.clone();
    let caller = thread::spawn(move || {
        let mut edit = tool_request(
            "crash".into(),
            "project.transaction".into(),
            json!({"commands":[
                {"command":"track.set","args":{"trackId":TRACK,"gainDb":-9}},
                {"command":"track.create","args":{"trackId":EXTRA,"name":"Uncommitted"}}
            ]}),
            Some(last.revision),
        );
        edit.transaction_id = Some("crash-tx".into());
        call(&crash_socket, &edit)
    });
    wait_until("engine to enter the transaction", || {
        fixture.0.join("entered").exists()
    });
    crashed.0.kill().unwrap();
    assert!(!crashed.0.wait().unwrap().success());
    assert!(caller.join().unwrap().is_err());
    assert!(socket.exists(), "SIGKILL should leave a socket inode");

    let mut restarted = fixture.start(fixture.binary());
    let recovered = request(&socket, "get", "project.get", json!({}));
    assert_eq!(recovered.revision, last.revision);
    let tracks = &recovered.result.unwrap()["tracks"];
    assert_eq!(tracks[TRACK]["name"], "Committed");
    assert_eq!(tracks[TRACK]["gainDb"], 0.0);
    assert!(tracks.get(EXTRA).is_none());
    assert!(restarted.stop(Signal::TERM).success());
}

#[test]
fn term_stops_accepting_and_finishes_the_edit_in_flight() {
    let fixture = Fixture::new();
    let mut child = fixture.start_paused_engine();
    let socket = fixture.socket();
    request(&socket, "save", "project.save", json!({"path":"Song.json"}));
    let caller = thread::spawn(move || {
        let mut edit = tool_request(
            "editing".into(),
            "project.transaction".into(),
            json!({"commands":[
                {"command":"track.create","args":{"trackId":TRACK,"name":"In flight"}}
            ]}),
            None,
        );
        edit.transaction_id = Some("stop-tx".into());
        let response = call(&socket, &edit).unwrap();
        assert_eq!(response.status, Status::Applied, "{response:?}");
        response
    });
    wait_until("engine to enter the transaction", || {
        fixture.0.join("entered").exists()
    });
    child.signal(Signal::TERM);
    wait_until("listener to close", || !fixture.socket().exists());
    fs::write(fixture.0.join("release"), b"").unwrap();
    let applied = caller.join().unwrap();
    assert!(child.wait_for_exit().success());
    let mut restarted = fixture.start(fixture.binary());
    let reopened = request(&fixture.socket(), "get", "project.get", json!({}));
    assert_eq!(reopened.revision, applied.revision);
    assert_eq!(
        reopened.result.unwrap()["tracks"][TRACK]["name"],
        "In flight"
    );
    assert!(restarted.stop(Signal::TERM).success());
}

#[test]
fn renamed_checkpoint_can_be_opened_after_a_missing_startup_warning() {
    let fixture = Fixture::new();
    let mut first = fixture.start(fixture.binary());
    let socket = fixture.socket();
    request(
        &socket,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Remembered"}),
    );
    request(&socket, "save", "project.save", json!({"path":"Song.json"}));
    assert!(first.stop(Signal::TERM).success());
    fs::rename(
        fixture.projects().join("Song.json"),
        fixture.projects().join("Renamed.json"),
    )
    .unwrap();

    let mut second = fixture.start(fixture.binary());
    let before = request(&socket, "before", "project.get", json!({}))
        .result
        .unwrap();
    assert!(before["journalWarning"].as_str().is_some());
    assert!(before["tracks"].get(TRACK).is_none());
    request(
        &socket,
        "open",
        "project.open",
        json!({"path":"Renamed.json"}),
    );
    let after = request(&socket, "after", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(after["tracks"][TRACK]["name"], "Remembered");
    assert!(after.get("journalWarning").is_none());
    assert!(second.stop(Signal::TERM).success());
}

#[test]
fn periodic_checkpoint_keeps_long_gain_sessions_writable_and_recovers_the_last_edit() {
    let fixture = Fixture::new();
    let mut crashed = fixture.start(fixture.binary());
    let socket = fixture.socket();
    request(
        &socket,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Long session"}),
    );
    request(&socket, "save", "project.save", json!({"path":"Song.json"}));
    let mut last = 0;
    for i in 0..4101 {
        let gain = if i % 2 == 0 { -9 } else { -4 };
        last = request(
            &socket,
            &format!("edit-{i}"),
            "track.set",
            json!({"trackId":TRACK,"gainDb":gain}),
        )
        .revision;
    }
    let before = request(&socket, "before", "project.get", json!({}));
    assert_eq!(before.result.unwrap()["projectPath"], "Song.json");
    assert!(!crashed.stop(Signal::KILL).success());

    let mut restarted = fixture.start(fixture.binary());
    let recovered = request(&socket, "after", "project.get", json!({}));
    assert_eq!(recovered.revision, last);
    let model = recovered.result.unwrap();
    assert_eq!(model["projectPath"], "Song.json");
    assert_eq!(model["tracks"][TRACK]["gainDb"], -9.0);
    assert!(restarted.stop(Signal::TERM).success());
}

#[test]
fn failed_automatic_checkpoint_emits_a_project_warning_and_preserves_edits() {
    let fixture = Fixture::new();
    let mut child = fixture.start(fixture.binary());
    let socket = fixture.socket();
    request(
        &socket,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Long session"}),
    );
    request(&socket, "save", "project.save", json!({"path":"Song.json"}));
    let checkpoint = fixture.projects().join("Song.json");
    let original = fs::read(&checkpoint).unwrap();
    // A destination replaced with invalid data cannot be overwritten by a save.
    fs::write(&checkpoint, b"invalid").unwrap();
    let (ack, events) = subscribe(
        &socket,
        &tool_request(
            "events".into(),
            "events.subscribe".into(),
            json!({"kinds":["project"]}),
            None,
        ),
    )
    .unwrap();
    assert_eq!(ack.status, Status::Applied);
    let mut events = events.unwrap();
    for i in 0..256 {
        let gain = if i % 2 == 0 { -9 } else { -4 };
        request(
            &socket,
            &format!("edit-{i}"),
            "track.set",
            json!({"trackId":TRACK,"gainDb":gain}),
        );
    }
    let warning = events.read_event().unwrap().unwrap();
    assert_eq!(warning.kind, EventKind::Project);
    assert_eq!(warning.payload["command"], "project.checkpoint");
    assert_eq!(warning.payload["status"], "failed");
    assert!(
        warning.payload["journalWarning"]
            .as_str()
            .unwrap()
            .contains("automatic checkpoint failed")
    );
    fs::write(&checkpoint, original).unwrap();
    let last = request(
        &socket,
        "last",
        "track.set",
        json!({"trackId":TRACK,"gainDb":-20}),
    );
    assert!(!child.stop(Signal::KILL).success());

    let mut restarted = fixture.start(fixture.binary());
    let restored = request(&socket, "restored", "project.get", json!({}));
    assert_eq!(restored.revision, last.revision);
    assert_eq!(restored.result.unwrap()["tracks"][TRACK]["gainDb"], -20.0);
    assert!(restarted.stop(Signal::TERM).success());
}

#[test]
fn automatic_retry_clears_the_old_journal_without_republishing_the_checkpoint() {
    use std::os::unix::fs::MetadataExt;

    let fixture = Fixture::new();
    let mut child = fixture.start(fixture.binary());
    let socket = fixture.socket();
    request(&socket, "save", "project.save", json!({"path":"Song.json"}));
    let edit = request(
        &socket,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Before checkpoint"}),
    );

    let projects = fixture.projects();
    let journal = projects.join(".xyn-journals/Song.json");
    let parked = projects.join("saved-journal");
    fs::rename(&journal, &parked).unwrap();
    // A directory at the journal path makes only the truncate step fail.
    fs::create_dir(&journal).unwrap();
    let saved = request(
        &socket,
        "checkpoint",
        "project.save",
        json!({"path":"Song.json"}),
    );
    let warning = saved.result.unwrap()["journalWarning"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(warning.contains("could not clear journal"), "{warning}");
    let checkpoint = projects.join("Song.json");
    let published_inode = fs::metadata(&checkpoint).unwrap().ino();
    let value: Value = serde_json::from_slice(&fs::read(&checkpoint).unwrap()).unwrap();
    assert_eq!(value["revision"], edit.revision);

    let rejected = call(
        &socket,
        &tool_request(
            "blocked".into(),
            "track.set".into(),
            json!({"trackId":TRACK,"gainDb":-20}),
            None,
        ),
    )
    .unwrap();
    assert_eq!(
        rejected.error.unwrap().code,
        xyn_protocol::ErrorCode::IoError
    );
    assert_eq!(rejected.revision, edit.revision);
    fs::remove_dir(&journal).unwrap();
    fs::rename(&parked, &journal).unwrap();

    let until = Instant::now() + Duration::from_secs(8);
    while fs::metadata(&journal).unwrap().len() != 0 {
        assert!(
            Instant::now() < until,
            "automatic journal clear did not retry"
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs::metadata(&checkpoint).unwrap().ino(), published_inode);
    let resumed = request(
        &socket,
        "resumed",
        "track.set",
        json!({"trackId":TRACK,"gainDb":-9}),
    );
    assert_eq!(resumed.revision, edit.revision + 1);
    assert!(fs::metadata(&journal).unwrap().len() > 0);
    assert!(child.stop(Signal::TERM).success());
}
