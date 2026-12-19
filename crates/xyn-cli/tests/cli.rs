use std::{
    fs,
    io::Write,
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use serde_json::{Value, json};
use xyn_control::{
    EngineControl, Session,
    storage::RootedProjectStore,
    unix::{LocalListener, serve_client},
};
use xyn_protocol::{Command as Edit, Error, Response, Status, tool_request};

const TRACK_ID: &str = "00000000-0000-4000-8000-000000000001";

struct MockEngine;

impl EngineControl for MockEngine {
    fn apply(&mut self, _: &Edit) -> Result<(), Error> {
        Ok(())
    }

    fn apply_transaction(&mut self, _: &[Edit]) -> Result<(), (Option<usize>, Error)> {
        Ok(())
    }

    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn success(output: Output) -> Response {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn file_and_inline_scripts_share_live_state_and_repl_history_routes() {
    let dir = Scratch(std::env::temp_dir().join(format!("xyn-cli-{}", std::process::id())));
    let listener = LocalListener::bind(&dir.0).unwrap();
    let socket = listener.path().to_owned();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let project = dir.0.join("legacy.json");
    fs::write(&project, json!({"schemaVersion":1,"project":{
        "tracks":{(TRACK_ID):{"name":"Master","armed":false,"gainDb":0,"effects":{},"effectChain":[]}},
        "routes":{}
    }}).to_string()).unwrap();
    let store = RootedProjectStore::new(&dir.0).unwrap();
    // Finish the lock-file syncs before starting the CLI's socket deadline.
    // Regression probe on the test binary: strace -f -e inject=fsync:delay_enter=3500ms:when=1
    let (ready, started) = std::sync::mpsc::sync_channel(0);
    let server = thread::spawn(move || {
        let mut session = Session::new(MockEngine).with_project_store(store);
        let initial = session.dispatch(tool_request(
            "seed".into(),
            "project.open".into(),
            json!({"path":"legacy.json","readOnly":false}),
            None,
        ));
        assert_eq!(initial.status, Status::Applied);
        ready.send(()).unwrap();
        loop {
            let stream = listener.accept().unwrap();
            if stopped.load(Ordering::Acquire) {
                break;
            }
            serve_client(stream, &mut session).unwrap();
        }
    });

    started.recv().unwrap();
    let bindings = dir.0.join("bindings.json");
    fs::write(
        &bindings,
        json!({
            "channels": {"2": TRACK_ID},
            "plugins": {"egg": {"pluginId": "fixture:prism-eq"}}
        })
        .to_string(),
    )
    .unwrap();
    let file = dir.0.join("edit.xyn");
    fs::write(&file, "ch2 vol -6\nch2 add egg\n").unwrap();
    let xyn = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xyn"));
        command
            .arg("--socket")
            .arg(&socket)
            .arg("--bindings")
            .arg(&bindings);
        command
    };

    let projects = dir.0.canonicalize().unwrap();
    for args in [
        vec!["service.paths"],
        vec!["-c", r#"call("service.paths", "{}")"#],
    ] {
        let response = success(xyn().args(args).output().unwrap());
        assert_eq!(
            response.result,
            Some(json!({
                "projectsRoot":projects,"sampleImportDir":projects.join("Samples"),
            }))
        );
    }

    let applied = success(xyn().arg("run").arg(&file).output().unwrap());
    assert_eq!(applied.revision, 2);
    let snapshot = success(xyn().arg("get").output().unwrap());
    let result = snapshot.result.unwrap();
    assert_eq!(result["tracks"][TRACK_ID]["gainDb"], -6.0);
    let instance = result["tracks"][TRACK_ID]["effectChain"][0]
        .as_str()
        .unwrap();
    assert_eq!(
        result["tracks"][TRACK_ID]["effects"][instance]["pluginId"],
        "fixture:prism-eq"
    );
    assert_eq!(result["undoDepth"], 1);

    let inline = success(
        xyn()
            .args(["-c", r#""Master".insert(egg)"#])
            .output()
            .unwrap(),
    );
    assert_eq!(inline.revision, 3);
    let reserved = xyn()
        .args(["-c", "let master = channel2\nmaster.insert(egg)"])
        .output()
        .unwrap();
    assert!(!reserved.status.success());
    assert!(String::from_utf8_lossy(&reserved.stderr).contains("-c:1:1: alias shadows"));
    let unchanged = success(xyn().arg("get").output().unwrap());
    assert_eq!(unchanged.revision, 3);

    let master = success(xyn().args(["-c", "master.insert(egg)"]).output().unwrap());
    assert_eq!(master.revision, 4);
    let after = success(xyn().arg("get").output().unwrap()).result.unwrap();
    let master_id = after["masterTrackId"].as_str().unwrap();
    assert_ne!(master_id, TRACK_ID);
    assert_eq!(
        after["tracks"][TRACK_ID]["effectChain"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        after["tracks"][master_id]["effectChain"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let invalid = xyn()
        .args(["-c", "# éclair\n  ch7 vol -6"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("-c:2:3:"));

    for arguments in [
        vec!["run", "--dry-run", file.to_str().unwrap()],
        vec!["--dry-run", "-c", "ch2 vol -12"],
    ] {
        let preview = xyn().args(arguments).output().unwrap();
        assert!(preview.status.success(), "{preview:?}");
        assert!(String::from_utf8_lossy(&preview.stdout).contains("Would apply at revision 5"));
    }
    assert_eq!(success(xyn().arg("get").output().unwrap()).revision, 4);

    let mut repl = xyn()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    repl.stdin
        .take()
        .unwrap()
        .write_all(b":preview ch2 vol -12\n:undo\n:redo\n:undo\n:undo\n:latency\n:quit\n")
        .unwrap();
    let output = repl.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Latency and compensation (samples)"));
    assert!(stdout.contains("Would apply at revision 5"));

    let snapshot = success(xyn().arg("get").output().unwrap());
    assert_eq!(snapshot.revision, 8);
    let result = snapshot.result.unwrap();
    assert_eq!(result["tracks"][TRACK_ID]["effectChain"], json!([instance]));
    assert_eq!(result["redoDepth"], 2);
    let client = xyn_cli::SocketClient::new(socket.clone());
    let pattern = "00000000-0000-4000-8000-000000000009";
    let note_id = "00000000-0000-4000-8000-000000000010";
    client
        .command(
            "pattern.create",
            json!({"patternId":pattern,"name":"Verse"}),
            None,
        )
        .unwrap();
    let script = format!("notes Verse add(\"{note_id}\", 0, 120, 60, 96)");
    let reply = success(xyn().args(["-c", &script]).output().unwrap());
    assert_eq!(reply.revision, 10);
    let snapshot = client.query("project.get").unwrap().result.unwrap();
    assert_eq!(snapshot["patterns"][pattern]["notes"][0]["noteId"], note_id);
    stop.store(true, Ordering::Release);
    UnixStream::connect(&socket).unwrap();
    server.join().unwrap();
}

#[test]
fn timeline_forms_work_from_native_cli_and_xynscript() {
    let dir =
        Scratch(std::env::temp_dir().join(format!("xyn-cli-timeline-{}", std::process::id())));
    let listener = LocalListener::bind(&dir.0).unwrap();
    let socket = listener.path().to_owned();
    let server = thread::spawn(move || {
        let mut session = Session::new(MockEngine);
        for _ in 0..4 {
            serve_client(listener.accept().unwrap(), &mut session).unwrap();
        }
    });
    let run = |args: &[&str]| {
        success(
            Command::new(env!("CARGO_BIN_EXE_xyn"))
                .arg("--socket")
                .arg(&socket)
                .args(args)
                .output()
                .unwrap(),
        )
    };
    run(&[
        "call",
        "loop.set",
        r#"{"startTick":0,"endTick":3840,"enabled":true}"#,
    ]);
    run(&[
        "-c",
        &format!(
            r#"marker.add("{TRACK_ID}", 960, "Verse")
tempoMap.setMeter(0, 7, 8)"#
        ),
    ]);
    let model = run(&["get"]).result.unwrap();
    assert_eq!(model["loop"]["endTick"], 3840);
    assert_eq!(model["markers"][0]["name"], "Verse");
    assert_eq!(model["tempoMap"][0]["numerator"], 7);
    server.join().unwrap();
}

#[test]
fn call_events_subscribe_streams_events_and_keeps_caller_request_ids() {
    use std::io::{BufRead, BufReader};
    let dir = Scratch(std::env::temp_dir().join(format!("xyn-cli-events-{}", std::process::id())));
    let listener = LocalListener::bind(&dir.0).unwrap();
    let socket = listener.path().to_owned();
    let (done, finished) = std::sync::mpsc::channel::<()>();
    let server = thread::spawn(move || {
        let mut session = Session::new(MockEngine);
        for _ in 0..2 {
            serve_client(listener.accept().unwrap(), &mut session).unwrap();
        }
        // Closing drops undelivered events, so wait until the test has read
        // the one it needs. Dropping the session then ends the CLI stream.
        finished.recv().unwrap();
    });
    let mut subscriber = Command::new(env!("CARGO_BIN_EXE_xyn"))
        .arg("--socket")
        .arg(&socket)
        .args(["call", "events.subscribe", r#"{"kinds":["model"]}"#])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(subscriber.stdout.take().unwrap()).lines();
    let ack: Response = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(ack.status, Status::Applied);

    let edit = success(
        Command::new(env!("CARGO_BIN_EXE_xyn"))
            .arg("--socket")
            .arg(&socket)
            .args([
                "call",
                "loop.set",
                r#"{"startTick":0,"endTick":960,"enabled":true,"requestId":"loop-42"}"#,
            ])
            .output()
            .unwrap(),
    );
    assert_eq!(edit.request_id, "loop-42");
    let mut events = Vec::new();
    for line in lines.by_ref() {
        let event: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let found = event["type"] == "model" && event["revision"] == edit.revision;
        events.push(event);
        if found {
            break;
        }
    }
    assert!(
        events.last().is_some_and(|event| event["type"] == "model"),
        "{events:?}"
    );
    done.send(()).unwrap();
    server.join().unwrap();
    assert!(lines.next().is_none());
    assert!(subscriber.wait().unwrap().success());
}

#[test]
fn call_events_subscribe_checks_the_expected_revision() {
    use std::io::{BufRead, BufReader};
    let dir = Scratch(
        std::env::temp_dir().join(format!("xyn-cli-events-revision-{}", std::process::id())),
    );
    let listener = LocalListener::bind(&dir.0).unwrap();
    let socket = listener.path().to_owned();
    let server = thread::spawn(move || {
        let mut session = Session::new(MockEngine);
        for _ in 0..2 {
            serve_client(listener.accept().unwrap(), &mut session).unwrap();
        }
    });
    let subscribe = |args: &str| {
        Command::new(env!("CARGO_BIN_EXE_xyn"))
            .arg("--socket")
            .arg(&socket)
            .args(["call", "events.subscribe", args])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let stale = subscribe(r#"{"expectedRevision":5}"#)
        .wait_with_output()
        .unwrap();
    assert!(!stale.status.success());
    assert!(
        String::from_utf8_lossy(&stale.stderr).contains("REVISION_CONFLICT at revision 0"),
        "{}",
        String::from_utf8_lossy(&stale.stderr)
    );
    assert!(stale.stdout.is_empty());

    let mut current = subscribe(r#"{"expectedRevision":0}"#);
    let mut lines = BufReader::new(current.stdout.take().unwrap()).lines();
    let ack: Response = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(ack.status, Status::Applied);
    assert_eq!(ack.revision, 0);
    server.join().unwrap();
    assert!(current.wait().unwrap().success());

    let refused = Command::new(env!("CARGO_BIN_EXE_xyn"))
        .arg("--socket")
        .arg(dir.0.join("unused.sock"))
        .args(["call", "events.subscribe", r#"{"transactionId":"t"}"#])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("takes no transactionId"));
}

#[test]
fn a_background_snapshot_leaves_the_startup_warning_available_to_the_cli() {
    let dir = Scratch(
        std::env::temp_dir().join(format!("xyn-cli-startup-warning-{}", std::process::id())),
    );
    let listener = LocalListener::bind(&dir.0).unwrap();
    let socket = listener.path().to_owned();
    let store = RootedProjectStore::new(&dir.0).unwrap();
    let server = thread::spawn(move || {
        let mut session = Session::new(MockEngine).with_project_store(store);
        session
            .recover_attached_project("Missing.json", false)
            .unwrap();
        for _ in 0..2 {
            serve_client(listener.accept().unwrap(), &mut session).unwrap();
        }
    });

    let background = xyn_cli::SocketClient::new(socket.clone())
        .query("project.get")
        .unwrap()
        .result
        .unwrap();
    let warning = background["journalWarning"].as_str().unwrap();
    assert!(warning.starts_with("project startup recovery:"));

    let output = Command::new(env!("CARGO_BIN_EXE_xyn"))
        .arg("--socket")
        .arg(socket)
        .arg("get")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(output.stderr.clone()).unwrap(),
        format!("xyn: warning: {}\n", warning.escape_debug())
    );
    assert_eq!(success(output).result.unwrap()["journalWarning"], warning);
    server.join().unwrap();
}

#[test]
fn cli_prints_startup_warning_after_reassembling_project_pages() {
    use std::io::Read;
    let dir = Scratch(std::env::temp_dir().join(format!("xyn-cli-warning-{}", std::process::id())));
    let listener = LocalListener::bind(&dir.0).unwrap();
    let socket = listener.path().to_owned();
    let server = thread::spawn(move || {
        let first = r#"{"masterTrackId":"#;
        for (cursor, result) in [
            (
                None,
                json!({"projectChunks":[first],"nextCursor":first.len(),"journalWarning":"checkpoint missing"}),
            ),
            (
                Some(first.len()),
                json!({"projectChunks":[r#""fixture"}"#],"nextCursor":null}),
            ),
        ] {
            let mut stream = listener.accept().unwrap();
            let mut header = [0; 4];
            stream.read_exact(&mut header).unwrap();
            let mut bytes = vec![0; u32::from_be_bytes(header) as usize];
            stream.read_exact(&mut bytes).unwrap();
            let request = xyn_protocol::decode_request(&bytes).unwrap();
            assert_eq!(request.command, "project.get");
            assert_eq!(
                request.args.get("cursor").cloned(),
                cursor.map(|cursor| json!(cursor))
            );
            assert_eq!(request.expected_revision, cursor.map(|_| 7));
            let response = Response {
                request_id: request.request_id,
                status: Status::Applied,
                revision: 7,
                result: Some(result),
                error: None,
            };
            let bytes = serde_json::to_vec(&response).unwrap();
            stream
                .write_all(&(bytes.len() as u32).to_be_bytes())
                .unwrap();
            stream.write_all(&bytes).unwrap();
        }
    });
    let output = Command::new(env!("CARGO_BIN_EXE_xyn"))
        .arg("--socket")
        .arg(socket)
        .arg("get")
        .output()
        .unwrap();
    assert_eq!(output.stderr, b"xyn: warning: checkpoint missing\n");
    let response = success(output);
    assert_eq!(response.revision, 7);
    let result = response.result.unwrap();
    assert_eq!(result["masterTrackId"], "fixture");
    assert_eq!(result["journalWarning"], "checkpoint missing");
    server.join().unwrap();
}
