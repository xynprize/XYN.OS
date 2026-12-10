use std::collections::HashSet;
use std::io::{BufReader, Cursor, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;

use proptest::prelude::*;
use serde_json::{Value, json};
use xyn_control::{EngineControl, Session, mcp, unix};
use xyn_protocol::{
    Command, Error, ErrorCode, MAX_MESSAGE_BYTES, Request, Response, Status, tool_request,
};

fn id(value: usize) -> String {
    format!("00000000-0000-4000-8000-{value:012}")
}

#[derive(Default)]
struct MockEngine {
    edits: std::rc::Rc<std::cell::Cell<usize>>,
}

impl EngineControl for MockEngine {
    fn has_plugin_descriptor(&self, _: &str) -> bool {
        true
    }

    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        self.edits.set(self.edits.get() + 1);
        Ok(())
    }

    fn apply_transaction(&mut self, commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        if let Some(index) = commands.iter().position(
            |command| matches!(command, Command::TrackSet(args) if args.gain_db == Some(-42.0)),
        ) {
            return Err((
                Some(index),
                Error {
                    code: ErrorCode::RtBusy,
                    message: "mock refused edit".into(),
                    cycle_path: Vec::new(),
                },
            ));
        }
        self.edits.set(self.edits.get() + commands.len());
        Ok(())
    }

    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }
}

fn request(id: impl Into<String>, command: &str, args: Value) -> Request {
    tool_request(id.into(), command.into(), args, None)
}

fn snapshot(session: &mut Session<MockEngine>) -> (u64, Value) {
    let response = session.dispatch(request("snapshot", "project.get", json!({})));
    (response.revision, response.result.unwrap())
}

fn reaches(routes: &Value, from: &str, target: &str) -> bool {
    let mut seen = HashSet::new();
    let mut pending = vec![from];
    while let Some(track) = pending.pop() {
        if track == target {
            return true;
        }
        if seen.insert(track) {
            for route in routes.as_object().unwrap().values() {
                if route["source"]["trackId"] == track {
                    pending.push(route["destination"]["trackId"].as_str().unwrap());
                }
            }
        }
    }
    false
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn edits_are_atomic_acyclic_monotonic_and_reversible(
        operations in prop::collection::vec((0u8..5, 1usize..4, 1usize..4), 0..=13),
    ) {
        let engine = MockEngine::default();
        let edits = engine.edits.clone();
        let mut session = Session::new(engine);
        let (_, initial) = snapshot(&mut session);
        for track in 1..=3 {
            let response = session.dispatch(request(format!("seed-{track}"), "track.create",
                json!({"trackId":id(track),"name":format!("Track {track}")})));
            prop_assert_eq!(response.status, Status::Applied);
        }
        for (index, (kind, from, to)) in operations.into_iter().enumerate() {
            let (revision, before) = snapshot(&mut session);
            let engine_edits = edits.get();
            let request_id = format!("edit-{index}");
            let route_id = id(10 + index);
            let from = id(from);
            let to = id(to);
            let connection = json!({
                "routeId":route_id, "source":{"kind":"track","trackId":from,"channel":0},
                "destination":{"kind":"track","trackId":to,"channel":0}
            });
            let cycle = reaches(&before["routes"], &to, &from);
            let mut edit = match kind {
                0 => request(request_id, "track.set", json!({"trackId":from,"gainDb":-6})),
                1 => request(request_id, "route.connect", connection),
                2 => {
                    let existing = before["routes"].as_object().unwrap().keys().next()
                        .map_or(route_id.as_str(), String::as_str);
                    request(request_id, "route.disconnect", json!({"routeId":existing}))
                }
                3 => request(request_id, "project.transaction", json!({"commands":[
                    {"command":"track.set","args":{"trackId":from,"arm":true}},
                    {"command":"route.connect","args":connection}
                ]})),
                _ => request(request_id, "project.transaction", json!({"commands":[
                    {"command":"track.set","args":{"trackId":from,"arm":true}},
                    {"command":"track.set","args":{"trackId":to,"gainDb":-42}}
                ]})),
            };
            if edit.command == "project.transaction" {
                edit.transaction_id = Some(format!("tx-{index}"));
            }
            let reply = session.dispatch(edit);
            let (next_revision, after) = snapshot(&mut session);
            if matches!(kind, 1 | 3) && cycle || kind == 4 {
                prop_assert_eq!(reply.status, Status::Failed);
            }
            if reply.status == Status::Applied {
                prop_assert_eq!(next_revision, revision + 1);
                prop_assert_eq!(edits.get(), engine_edits + if kind == 3 { 2 } else { 1 });
                for route in after["routes"].as_object().unwrap().values() {
                    let output = route["source"]["trackId"].as_str().unwrap();
                    let input = route["destination"]["trackId"].as_str().unwrap();
                    prop_assert!(!reaches(&after["routes"], input, output));
                }
            } else {
                prop_assert_eq!(next_revision, revision);
                prop_assert_eq!(after, before);
                prop_assert_eq!(edits.get(), engine_edits);
            }
            prop_assert_eq!(reply.revision, next_revision);
        }
        let (revision, latest) = snapshot(&mut session);
        let depth = latest["undoDepth"].as_u64().unwrap();
        prop_assert_eq!(depth, revision);
        for offset in 0..depth {
            let reply = session.dispatch(request(format!("undo-{offset}"), "project.undo", json!({})));
            prop_assert_eq!(reply.status, Status::Applied);
            prop_assert_eq!(reply.revision, revision + offset + 1);
        }
        let (_, undone) = snapshot(&mut session);
        prop_assert_eq!(undone["undoDepth"].as_u64(), Some(0));
        for key in ["tracks", "routes", "patterns", "clips", "transport"] {
            prop_assert_eq!(&undone[key], &initial[key]);
        }
    }
}

fn native(session: &mut Session<MockEngine>, frame: &[u8]) -> (Response, usize) {
    let (mut client, server) = UnixStream::pair().unwrap();
    // Test clients send oversized headers without buffering oversized bodies.
    client.write_all(frame).unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    unix::serve_client(server, session).unwrap();
    let mut header = [0u8; 4];
    client.read_exact(&mut header).unwrap();
    let size = u32::from_be_bytes(header) as usize;
    assert!(size <= MAX_MESSAGE_BYTES);
    let mut body = vec![0; size];
    client.read_exact(&mut body).unwrap();
    (serde_json::from_slice(&body).unwrap(), size)
}

fn frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = (payload.len() as u32).to_be_bytes().to_vec();
    frame.extend_from_slice(payload);
    frame
}

#[test]
fn native_rejects_malformed_frames_with_bounded_errors_and_recovers() {
    let mut session = Session::new(MockEngine::default());
    let deep = format!(
        r#"{{"apiVersion":1,"requestId":"deep","command":"project.get","args":{}0{}}}"#,
        "[".repeat(160),
        "]".repeat(160)
    );
    let wrong_type = request(
        "wrong-type",
        "transport.seek",
        json!({"tick":"音".repeat(2048)}),
    );
    let unknown = request("unknown", "project.missing", json!({}));
    let valid = frame(&serde_json::to_vec(&request("ok", "project.get", json!({}))).unwrap());
    let cases = [
        (
            ((MAX_MESSAGE_BYTES as u32) + 1).to_be_bytes().to_vec(),
            ErrorCode::ResourceLimit,
        ),
        (vec![0, 0], ErrorCode::InvalidArgument),
        (vec![0, 0, 0, 9, b'{'], ErrorCode::InvalidArgument),
        (frame(b"{"), ErrorCode::InvalidArgument),
        (
            frame(&serde_json::to_vec(&wrong_type).unwrap()),
            ErrorCode::InvalidArgument,
        ),
        (
            frame(&serde_json::to_vec(&unknown).unwrap()),
            ErrorCode::Unsupported,
        ),
        (frame(deep.as_bytes()), ErrorCode::ResourceLimit),
    ];
    for (malformed, code) in cases {
        let (reply, size) = native(&mut session, &malformed);
        assert!(size < 1024, "error size: {size}");
        assert_eq!(reply.status, Status::Failed);
        let error = reply.error.unwrap();
        assert_eq!(error.code, code);
        if malformed == frame(deep.as_bytes()) {
            assert!(error.message.contains("JSON nesting"), "{error:?}");
        }
        assert_eq!(reply.revision, 0);
        let (reply, _) = native(&mut session, &valid);
        assert_eq!(reply.status, Status::Applied);
        assert_eq!(reply.revision, 0);
    }
}

#[test]
fn mcp_rejects_malformed_lines_with_bounded_errors_and_recovers() {
    let mut input = String::from(concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":",
        "{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{}}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
    ));
    let deep = format!("{}0{}", "[".repeat(160), "]".repeat(160));
    let long_id = json!({"jsonrpc":"2.0","id":"a".repeat(129),"method":"ping"});
    let malformed = [
        ("a".repeat(MAX_MESSAGE_BYTES + 1), -32001),
        ("a".repeat(MAX_MESSAGE_BYTES + 4000), -32001),
        (r#"{"jsonrpc":"2.0","id":2"#.into(), -32700),
        ("@".into(), -32700),
        (json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"xyn_project_get","arguments":7}}).to_string(), -32602),
        (json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"unknown"}}).to_string(), -32602),
        (deep, -32001),
        (long_id.to_string(), -32600),
    ];
    for (line, _) in &malformed {
        input.push_str(line);
        input.push_str("\n{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/list\"}\n");
    }
    // An incomplete last line at EOF must produce a parse error too.
    input.push('{');
    let mut output = Vec::new();
    mcp::serve(
        Path::new("unused.sock"),
        BufReader::new(Cursor::new(input)),
        &mut output,
    )
    .unwrap();
    let output = std::str::from_utf8(&output).unwrap();
    let mut lines = output.lines();
    assert!(lines.next().unwrap().contains("protocolVersion"));
    for (_, code) in malformed {
        let error = lines.next().unwrap();
        assert!(error.len() < 1024, "error size: {}", error.len());
        assert_eq!(
            serde_json::from_str::<Value>(error).unwrap()["error"]["code"],
            code
        );
        let ok: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
        assert_eq!(ok["id"], 7);
        assert!(
            ok["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == "xyn_project_get")
        );
    }
    assert_eq!(
        serde_json::from_str::<Value>(lines.next().unwrap()).unwrap()["error"]["code"],
        -32700
    );
    assert!(lines.next().is_none());
}

const HARDENING_ROUTES: &[&str] = &[
    "bus.create",
    "send.add",
    "send.set",
    "send.remove",
    "project.open",
    "asset.register",
    "audioClip.place",
    "audioClip.trim",
    "audioClip.split",
    "audioClip.fade",
    "tempoMap.set",
    "automation.setPoints",
    "automation.clear",
];

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 96,
        failure_persistence: None,
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x5859_4e19),
        ..ProptestConfig::default()
    })]

    #[test]
    fn random_native_frames_get_structured_replies_and_leave_state_readable(
        bytes in prop::collection::vec(any::<u8>(), 0..=1024),
        declared in 0_u32..2048,
    ) {
        let mut session = Session::new(MockEngine::default());
        let (reply, size) = native(&mut session, &frame(&bytes));
        prop_assert_eq!(reply.status, Status::Failed);
        prop_assert!(reply.error.is_some() && size < 1024);
        let mut incomplete = declared.to_be_bytes().to_vec();
        incomplete.extend_from_slice(&bytes);
        let (reply, _) = native(&mut session, &incomplete);
        prop_assert_eq!(reply.status, Status::Failed);
        prop_assert!(reply.error.is_some());
        prop_assert_eq!(snapshot(&mut session).0, 0);
    }

    #[test]
    fn new_routes_reject_malformed_shapes_over_the_socket(
        payload in prop_oneof![Just(Value::Null), any::<i64>().prop_map(Value::from),
            any::<String>().prop_map(Value::from), any::<bool>().prop_map(Value::from)],
    ) {
        let mut session = Session::new(MockEngine::default());
        for route in HARDENING_ROUTES {
            let edit = request("shape", route, json!({"unexpectedField":payload}));
            let (reply, _) = native(&mut session, &frame(&serde_json::to_vec(&edit).unwrap()));
            prop_assert_eq!(reply.status, Status::Failed, "{}", route);
            prop_assert_eq!(reply.error.unwrap().code, ErrorCode::InvalidArgument);
            prop_assert_eq!(reply.revision, 0);
        }
    }

    #[test]
    fn random_checkpoint_and_journal_bytes_fail_or_report_recovery(
        bytes in prop::collection::vec(any::<u8>(), 0..=1024),
    ) {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let files = InputFiles::new();
        let path = files.0.join("project.json");
        let mut session = files.session();
        std::fs::write(&path, &bytes).unwrap();
        let (reply, _) = open_input(&mut session, "random-checkpoint");
        prop_assert_eq!(reply.status, Status::Failed);
        prop_assert!(reply.error.is_some());
        prop_assert_eq!(reply.revision, 0);

        std::fs::write(path, VALID_LEGACY_PROJECT).unwrap();
        let sidecars = files.0.join(".xyn-journals");
        std::fs::DirBuilder::new().mode(0o700).create(&sidecars).unwrap();
        let mut journal = std::fs::OpenOptions::new().create_new(true)
            .write(true).mode(0o600).open(sidecars.join("project.json")).unwrap();
        journal.write_all(&bytes).unwrap();
        journal.write_all(TORN_TAIL).unwrap();
        let (reply, _) = open_input(&mut session, "random-journal");
        prop_assert_eq!(reply.status, Status::Applied);
        let details = reply.result.unwrap();
        prop_assert_eq!(&details["recoveredEdits"], &json!(0));
        prop_assert!(details["journalWarning"].is_string());
    }
}

const VALID_LEGACY_PROJECT: &[u8] = br#"{"schemaVersion":1,"project":{"tracks":{},"routes":{}}}"#;
const TORN_TAIL: &[u8] = include_bytes!("hardening/journal-torn-tail.txt");
const OVER_DEPTH_REQUEST: &[u8] = include_bytes!("hardening/request-over-depth.json");

struct InputFiles(std::path::PathBuf);

impl InputFiles {
    fn new() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "xyn-hardening-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn session(&self) -> Session<MockEngine> {
        Session::new(MockEngine::default())
            .with_project_store(xyn_control::storage::RootedProjectStore::new(&self.0).unwrap())
    }
}

impl Drop for InputFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open_input(session: &mut Session<MockEngine>, id: &str) -> (Response, usize) {
    let req = request(
        id,
        "project.open",
        json!({"path":"project.json","readOnly":true}),
    );
    native(session, &frame(&serde_json::to_vec(&req).unwrap()))
}

#[test]
fn native_and_checkpoint_limits_are_enforced_before_model_deserialization() {
    use xyn_protocol::{MAX_JSON_DEPTH, MAX_JSON_ITEMS, MAX_JSON_STRING_BYTES, decode_request};
    // The generic serde parser accepted this structure before the preflight was added.
    assert!(serde_json::from_slice::<Request>(OVER_DEPTH_REQUEST).is_ok());
    let (response, _) = native(
        &mut Session::new(MockEngine::default()),
        &frame(OVER_DEPTH_REQUEST),
    );
    assert_eq!(response.error.unwrap().code, ErrorCode::ResourceLimit);

    let mut frame_at_limit =
        serde_json::to_vec(&request("exact", "project.get", json!({}))).unwrap();
    frame_at_limit.resize(MAX_MESSAGE_BYTES, b' ');
    assert!(decode_request(&frame_at_limit).is_ok());
    frame_at_limit.push(b' ');
    assert!(matches!(
        decode_request(&frame_at_limit),
        Err(xyn_protocol::DecodeError::TooLarge(_))
    ));

    let files = InputFiles::new();
    let path = files.0.join("project.json");
    let mut session = files.session();
    let mut at_limit = VALID_LEGACY_PROJECT.to_vec();
    at_limit.resize(xyn_control::storage::MAX_CHECKPOINT_FILE_BYTES, b' ');
    for (id, bytes, code) in [
        (
            "truncated",
            VALID_LEGACY_PROJECT[..VALID_LEGACY_PROJECT.len() - 1].to_vec(),
            Some(ErrorCode::LoadFailed),
        ),
        (
            "unknown",
            br#"{"schemaVersion":1,"project":{"tracks":{},"routes":{},"executable":"no"}}"#
                .to_vec(),
            Some(ErrorCode::LoadFailed),
        ),
        (
            "deep",
            format!(
                "{}0{}",
                "[".repeat(MAX_JSON_DEPTH + 1),
                "]".repeat(MAX_JSON_DEPTH + 1)
            )
            .into_bytes(),
            Some(ErrorCode::ResourceLimit),
        ),
        (
            "array",
            format!("[{}0]", "0,".repeat(MAX_JSON_ITEMS)).into_bytes(),
            Some(ErrorCode::ResourceLimit),
        ),
        (
            "string",
            format!("\"{}\"", "a".repeat(MAX_JSON_STRING_BYTES + 1)).into_bytes(),
            Some(ErrorCode::ResourceLimit),
        ),
        ("file-at-bound", at_limit.clone(), None),
        (
            "file-over-bound",
            [at_limit, vec![b' ']].concat(),
            Some(ErrorCode::LoadFailed),
        ),
    ] {
        std::fs::write(&path, bytes).unwrap();
        let (reply, size) = open_input(&mut session, id);
        assert!(size < 1024);
        assert_eq!(reply.error.map(|error| error.code), code, "{id}");
    }
}

#[test]
fn new_route_array_limits_have_live_at_limit_and_over_limit_coverage() {
    use xyn_protocol::{MAX_AUTOMATION_POINTS, MAX_TEMPO_POINTS};
    let mut session = Session::new(MockEngine::default());
    let make =
        |serial, route, args| frame(&serde_json::to_vec(&request(serial, route, args)).unwrap());
    assert_eq!(
        native(
            &mut session,
            &make(
                "track".into(),
                "track.create",
                json!({"trackId":id(1),"name":"Automation"})
            )
        )
        .0
        .status,
        Status::Applied
    );
    let point =
        |tick| json!({"tick":tick,"microsPerQuarter":500_000,"numerator":4,"denominator":4});
    let lane = |count| {
        json!({
            "target":{"kind":"trackGain","trackId":id(1)},"curve":"linear",
            "points":(0..count).map(|tick| json!({"tick":tick,"value":1})).collect::<Vec<_>>()
        })
    };
    for (route, at, over) in [
        (
            "tempoMap.set",
            json!({"points":(0..MAX_TEMPO_POINTS).map(point).collect::<Vec<_>>()}),
            json!({"points":(0..=MAX_TEMPO_POINTS).map(point).collect::<Vec<_>>()}),
        ),
        (
            "automation.setPoints",
            lane(MAX_AUTOMATION_POINTS),
            lane(MAX_AUTOMATION_POINTS + 1),
        ),
    ] {
        assert_eq!(
            native(&mut session, &make(format!("{route}-at"), route, at))
                .0
                .status,
            Status::Applied
        );
        let previous = snapshot(&mut session);
        let (failure, _) = native(&mut session, &make(format!("{route}-over"), route, over));
        assert_eq!(failure.status, Status::Failed);
        assert_eq!(failure.error.unwrap().code, ErrorCode::InvalidArgument);
        assert_eq!(snapshot(&mut session), previous);
    }
}

#[test]
fn mcp_latency_round_trip_accepts_a_full_mixer() {
    let files = InputFiles::new();
    let mut tracks = serde_json::Map::new();
    for track in 0..129 {
        let chain: Vec<_> = (0..32).map(|slot| id(1000 + 32 * track + slot)).collect();
        let effects: serde_json::Map<_, _> = chain
            .iter()
            .map(|instance| {
                (
                    instance.clone(),
                    json!({"pluginId":"fixture","bypass":false,"parameters":{}}),
                )
            })
            .collect();
        tracks.insert(
            id(track),
            json!({
                "name":"Track","kind":if track == 0 {"master"} else {"audio"},
                "armed":false,"gainDb":0,"effects":effects,"effectChain":chain
            }),
        );
    }
    let checkpoint = json!({"schemaVersion":6,"revision":0,"project":{
        "tracks":tracks,"patterns":{},"clips":{},"sends":{},"routes":{},
        "assets":{},"audioClips":{},"tempoMap":xyn_protocol::TempoMap::default(),"automationLanes":{}
    }});
    std::fs::write(
        files.0.join("project.json"),
        serde_json::to_vec(&checkpoint).unwrap(),
    )
    .unwrap();
    let listener = unix::LocalListener::bind(&files.0.join("runtime")).unwrap();
    let socket = listener.path().to_owned();
    let handle = std::thread::spawn(move || {
        let mut session = files.session();
        let reply = session.dispatch(request(
            "open",
            "project.open",
            json!({"path":"project.json"}),
        ));
        assert_eq!(reply.status, Status::Applied, "{reply:?}");
        unix::serve_client(listener.accept().unwrap(), &mut session).unwrap();
    });
    let input = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":",
        "{\"protocolVersion\":\"2025-06-18\",\"capabilities\":{},\"clientInfo\":{}}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"xyn_mixer_latency\"}}\n",
    );
    let mut output = Vec::new();
    mcp::serve(&socket, Cursor::new(input), &mut output).unwrap();
    handle.join().unwrap();
    let text = std::str::from_utf8(&output).unwrap();
    let result: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(
        result["result"]["isError"], false,
        "{}",
        result["result"]["structuredContent"]["error"]
    );
    assert_eq!(
        result["result"]["structuredContent"]["result"]["pluginLatencySamples"]
            .as_object()
            .unwrap()
            .len(),
        4128
    );
}

#[test]
fn native_client_rejects_a_response_one_item_over_its_limit() {
    let files = InputFiles::new();
    let listener = unix::LocalListener::bind(&files.0.join("runtime")).unwrap();
    let socket = listener.path().to_owned();
    let limit = xyn_protocol::MAX_RESPONSE_JSON_ITEMS;
    let handle = std::thread::spawn(move || {
        let mut stream = listener.accept().unwrap();
        let mut header = [0; 4];
        stream.read_exact(&mut header).unwrap();
        let mut payload = vec![0; u32::from_be_bytes(header) as usize];
        stream.read_exact(&mut payload).unwrap();
        let request = xyn_protocol::decode_request(&payload).unwrap();
        let response = json!({"requestId":request.request_id,"revision":0,"status":"applied",
            "result":vec![0; limit + 1]});
        stream
            .write_all(&frame(&serde_json::to_vec(&response).unwrap()))
            .unwrap();
    });
    let error = unix::call(&socket, &request("oversized", "mixer.latency", json!({}))).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("JSON container exceeds {limit} items")
    );
    handle.join().unwrap();
}

fn stall_mcp_stdout(
    path: &Path,
    listener: &std::os::unix::net::UnixListener,
    session: &mut Session<MockEngine>,
) -> (
    std::process::Child,
    std::process::ChildStdin,
    BufReader<UnixStream>,
    UnixStream,
) {
    use std::os::fd::OwnedFd;
    use std::process::{Command as Process, Stdio};
    use std::time::Duration;

    let (output, stdout) = UnixStream::pair().unwrap();
    output
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let probe = stdout.try_clone().unwrap();
    let mut child = Process::new(env!("CARGO_BIN_EXE_xyn-control-mcp"))
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::from(OwnedFd::from(stdout)))
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(output);
    for message in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"xyn_events_subscribe"}}),
    ] {
        writeln!(input, "{message}").unwrap();
    }
    unix::serve_client(listener.accept().unwrap().0, session).unwrap();
    for id in [1, 2] {
        let mut line = String::new();
        std::io::BufRead::read_line(&mut output, &mut line).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["id"], id);
    }
    for index in 1..=16 {
        assert_eq!(
            session
                .dispatch(request(
                    format!("seed-{index}"),
                    "track.create",
                    json!({"trackId":id(index),"name":"Seed"})
                ))
                .status,
            Status::Applied
        );
    }
    for change in 0..256 {
        let commands: Vec<_> = (1..=16).map(|index| json!({
            "command":"track.set","args":{"trackId":id(index),"gainDb":-f64::from(change % 30)}
        })).collect();
        let mut batch = request(
            format!("batch-{change}"),
            "project.transaction",
            json!({"commands":commands}),
        );
        batch.transaction_id = Some(format!("t-{change}"));
        assert_eq!(session.dispatch(batch).status, Status::Applied);
    }
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    assert_eq!(
        poll(
            &mut [PollFd::new(&probe, PollFlags::OUT)],
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 0
            })
        )
        .unwrap(),
        0
    );
    (child, input, output, probe)
}

fn wait_for_mcp_exit(mut child: std::process::Child) -> bool {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if child.try_wait().unwrap().is_some() {
            return true;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn mcp_exits_with_a_stalled_stdout_reader() {
    let dir = InputFiles::new();
    let path = dir.0.join("mcp.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let mut session = Session::new(MockEngine::default());
    let (child, input, _output, _probe) = stall_mcp_stdout(&path, &listener, &mut session);
    drop(input);
    assert!(
        wait_for_mcp_exit(child),
        "bridge hung waiting for the notification writer"
    );
}

#[test]
fn mcp_notification_timeout_stops_dispatch_with_stdin_open() {
    use rustix::fs::{OFlags, fcntl_getfl};
    use std::time::{Duration, Instant};

    let dir = InputFiles::new();
    let path = dir.0.join("mcp.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let mut session = Session::new(MockEngine::default());
    let (mut child, mut input, _output, probe) = stall_mcp_stdout(&path, &listener, &mut session);

    // The notification writer restores the descriptor flags when the write
    // deadline expires. Leave both stdin and the stalled stdout reader open.
    let deadline = Instant::now() + Duration::from_secs(3);
    while fcntl_getfl(&probe).unwrap().contains(OFlags::NONBLOCK) {
        assert!(
            Instant::now() < deadline,
            "notification write did not time out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let idle_deadline = Instant::now() + Duration::from_secs(1);
    let woke_idle_input = loop {
        if child.try_wait().unwrap().is_some() {
            break true;
        }
        if Instant::now() >= idle_deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let late =
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"xyn_project_undo"}});
    if let Err(err) = writeln!(input, "{late}") {
        assert_eq!(err.kind(), std::io::ErrorKind::BrokenPipe);
    }
    let exited = wait_for_mcp_exit(child);
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "a later edit reached the native service after stdout failed"
    );
    assert!(
        woke_idle_input && exited,
        "stdout failure did not wake idle stdin"
    );
}
