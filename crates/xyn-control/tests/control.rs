use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufReader, Cursor, Read, Write};
use std::os::unix::{fs::PermissionsExt, net::UnixStream};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use serde_json::{Value, json};
use xyn_control::{EngineControl, Session, mcp, unix};
use xyn_protocol::{
    Command, Error, ErrorCode, MAX_MESSAGE_BYTES, PluginInstance, PluginParameter, ROUTES,
    Response, Status, TransportCommand, TransportMode, TransportState, tool_request,
};

const DRUMS: &str = "5f845e90-2f87-4832-89ca-373045cfee01";
const BASS: &str = "5f845e90-2f87-4832-89ca-373045cfee02";
const SNARE: &str = "5f845e90-2f87-4832-89ca-373045cfee03";
const BASS_FX: &str = "5f845e90-2f87-4832-89ca-373045cfee04";
const ROUTE_A: &str = "5f845e90-2f87-4832-89ca-373045cfee05";
const ROUTE_B: &str = "5f845e90-2f87-4832-89ca-373045cfee06";
const ROUTE_C: &str = "5f845e90-2f87-4832-89ca-373045cfee07";

fn master_only() -> Value {
    json!({"00000000-0000-0000-0000-000000000000":{
        "kind":"master","name":"Master","armed":false,"gainDb":0.0,"effects":{},"effectChain":[]
    }})
}

/// Expected client view for fixtures without registered effect names.
fn track_readback(mut tracks: Value) -> Value {
    for track in tracks.as_object_mut().unwrap().values_mut() {
        let defaults = json!({
            "pan":0.0,"stereoSeparation":0.0,"phaseInvert":false,"swapLR":false,
            "fxOff":false,"solo":false,"soloSafe":false,"colour":null,"displayOrder":0,
            "meterTap":"postFader","input":null
        });
        let fields = track.as_object_mut().unwrap();
        for (field, value) in defaults.as_object().unwrap() {
            fields.entry(field).or_insert_with(|| value.clone());
        }
        for effect in track["effects"].as_object_mut().unwrap().values_mut() {
            effect["displayName"] = effect["pluginId"].clone();
        }
    }
    tracks
}

#[derive(Debug, Default)]
struct MockEngine {
    applied: Rc<RefCell<Vec<Command>>>,
    refuse_restore: Rc<Cell<bool>>,
    restored: Rc<RefCell<Vec<Value>>>,
    transport: TransportState,
    transport_calls: Rc<RefCell<Vec<TransportCommand>>>,
    refuse_transport: Rc<Cell<bool>>,
    latencies: Rc<RefCell<BTreeMap<String, u32>>>,
}

impl EngineControl for MockEngine {
    fn has_plugin_descriptor(&self, _: &str) -> bool {
        true
    }

    fn apply(&mut self, command: &Command) -> Result<(), Error> {
        if matches!(command, Command::FxSetParam(args) if args.parameter_id == "engine-busy") {
            return Err(Error {
                code: ErrorCode::RtBusy,
                message: "queue full".into(),
                cycle_path: Vec::new(),
            });
        }
        self.applied.borrow_mut().push(command.clone());
        Ok(())
    }

    fn apply_transaction(&mut self, commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        if let Some(index) = commands.iter().position(|command| matches!(command, Command::FxSetParam(args) if args.parameter_id == "engine-busy")) {
            return Err((Some(index), Error { code: ErrorCode::RtBusy, message: "queue full".into(), cycle_path: Vec::new() }));
        }
        self.applied.borrow_mut().extend_from_slice(commands);
        Ok(())
    }

    fn transport(&mut self, action: TransportCommand) -> Result<TransportState, Error> {
        self.transport_calls.borrow_mut().push(action);
        if self.refuse_transport.get() {
            return Err(Error {
                code: ErrorCode::RtBusy,
                message: "transport busy".into(),
                cycle_path: Vec::new(),
            });
        }
        match action {
            TransportCommand::Play => self.transport.mode = TransportMode::Playing,
            TransportCommand::Stop => self.transport.mode = TransportMode::Stopped,
            TransportCommand::Record => self.transport.mode = TransportMode::Recording,
            // The mock acknowledges the actual snapped position, which can differ from the request.
            TransportCommand::Seek(tick) => self.transport.position_ticks = tick - (tick % 240),
            TransportCommand::SetTempo(bpm) => self.transport.bpm = bpm,
        }
        Ok(self.transport)
    }

    fn restore_project(&mut self, snapshot: &Value) -> Result<(), Error> {
        if self.refuse_restore.get() {
            return Err(Error {
                code: ErrorCode::RtBusy,
                message: "graph busy".into(),
                cycle_path: Vec::new(),
            });
        }
        self.restored.borrow_mut().push(snapshot.clone());
        Ok(())
    }

    fn plugin_latency_samples(&mut self, instance: &PluginInstance) -> u32 {
        self.latencies
            .borrow()
            .get(&instance.instance_id)
            .copied()
            .unwrap_or_default()
    }

    fn plugin_parameters(&mut self, _: &PluginInstance) -> Result<Vec<PluginParameter>, Error> {
        Ok(vec![PluginParameter {
            parameter_id: "dust".into(),
            name: "Dust".into(),
        }])
    }
}

fn invoke(session: &mut Session<MockEngine>, id: &str, route: &str, args: Value) -> Response {
    session.dispatch(tool_request(id.into(), route.into(), args, None))
}

fn applied(response: Response, revision: u64) {
    assert_eq!(response.status, Status::Applied, "{response:?}");
    assert_eq!(response.revision, revision);
}

fn failed(response: Response, code: ErrorCode, revision: u64) {
    assert_eq!(response.status, Status::Failed, "{response:?}");
    assert_eq!(response.revision, revision);
    assert_eq!(response.error.unwrap().code, code);
}

#[test]
fn creates_arms_and_routes_independent_plugin_instances() {
    let mock = MockEngine::default();
    let observed = mock.applied.clone();
    let mut session = Session::new(mock);
    applied(
        invoke(
            &mut session,
            "1",
            "track.create",
            json!({"trackId": DRUMS, "name": "Dusty snare"}),
        ),
        1,
    );
    applied(
        invoke(
            &mut session,
            "2",
            "track.create",
            json!({"trackId": BASS, "name": "Bass"}),
        ),
        2,
    );
    applied(
        invoke(
            &mut session,
            "3",
            "track.set",
            json!({"trackId": DRUMS, "arm": true, "gainDb": -6.0}),
        ),
        3,
    );
    applied(
        invoke(
            &mut session,
            "4",
            "fx.add",
            json!({"trackId": DRUMS, "instanceId": SNARE, "pluginId": "rxla:dust"}),
        ),
        4,
    );
    applied(
        invoke(
            &mut session,
            "5",
            "fx.add",
            json!({"trackId": BASS, "instanceId": BASS_FX, "pluginId": "rxla:dust"}),
        ),
        5,
    );
    failed(
        invoke(
            &mut session,
            "6",
            "fx.add",
            json!({"trackId": BASS, "instanceId": SNARE, "pluginId": "rxla:dust"}),
        ),
        ErrorCode::InvalidArgument,
        5,
    );
    applied(
        invoke(
            &mut session,
            "7",
            "fx.setParam",
            json!({"trackId": DRUMS, "instanceId": SNARE, "parameterId": "dust", "value": 0.75}),
        ),
        6,
    );
    failed(
        invoke(
            &mut session,
            "8",
            "fx.setParam",
            json!({"trackId": BASS, "instanceId": SNARE, "parameterId": "dust", "value": 0.5}),
        ),
        ErrorCode::NotFound,
        6,
    );
    failed(
        invoke(
            &mut session,
            "9",
            "fx.setParam",
            json!({"trackId": DRUMS, "instanceId": SNARE, "parameterId": "engine-busy", "value": 0.5}),
        ),
        ErrorCode::RtBusy,
        6,
    );
    applied(
        invoke(
            &mut session,
            "10",
            "route.connect",
            json!({
                "routeId": ROUTE_A,
                "source": {"kind": "device", "deviceId": "usb-interface", "channel": 0},
                "destination": {"kind": "plugin", "trackId": DRUMS, "instanceId": SNARE, "bus": 0, "channel": 0}
            }),
        ),
        7,
    );
    applied(
        invoke(
            &mut session,
            "11",
            "route.connect",
            json!({
                "routeId": ROUTE_B,
                "source": {"kind": "device", "deviceId": "usb-interface", "channel": 1},
                "destination": {"kind": "plugin", "trackId": DRUMS, "instanceId": SNARE, "bus": 1, "channel": 0}
            }),
        ),
        8,
    );
    applied(
        invoke(
            &mut session,
            "12",
            "route.connect",
            json!({
                "routeId": ROUTE_C,
                "source": {"kind": "track", "trackId": DRUMS, "channel": 0},
                "destination": {"kind": "sidechain", "trackId": BASS, "instanceId": BASS_FX, "bus": 0, "channel": 0}
            }),
        ),
        9,
    );
    failed(
        invoke(
            &mut session,
            "13",
            "route.connect",
            json!({
                "routeId": "5f845e90-2f87-4832-89ca-373045cfee08",
                "source": {"kind": "track", "trackId": BASS, "channel": 0},
                "destination": {"kind": "track", "trackId": DRUMS, "channel": 0}
            }),
        ),
        ErrorCode::InvalidArgument,
        9,
    );
    applied(
        invoke(
            &mut session,
            "14",
            "route.disconnect",
            json!({"routeId": ROUTE_A}),
        ),
        10,
    );
    let snapshot = invoke(&mut session, "15", "project.get", json!({}));
    assert_eq!(snapshot.status, Status::Applied);
    assert_eq!(snapshot.revision, 10);
    let snapshot = snapshot.result.unwrap();
    assert_eq!(snapshot["tracks"][DRUMS]["armed"], true);
    assert_eq!(snapshot["tracks"][DRUMS]["gainDb"], -6.0);
    assert_eq!(
        snapshot["tracks"][DRUMS]["effects"][SNARE]["parameters"],
        json!({"dust": 0.75})
    );
    assert_eq!(
        snapshot["tracks"][BASS]["effects"][BASS_FX]["parameters"],
        json!({})
    );
    assert_eq!(snapshot["routes"].as_object().unwrap().len(), 2);
    assert_eq!(
        snapshot["routes"][ROUTE_C]["destination"]["kind"],
        "sidechain"
    );
    let parameters = invoke(
        &mut session,
        "16",
        "fx.parameters",
        json!({"trackId": DRUMS, "instanceId": SNARE}),
    );
    assert_eq!(parameters.status, Status::Applied);
    assert_eq!(parameters.revision, 10);
    assert_eq!(
        parameters.result.unwrap(),
        json!([{"parameterId": "dust", "name": "Dust"}])
    );
    failed(
        invoke(
            &mut session,
            "17",
            "fx.parameters",
            json!({"trackId": BASS, "instanceId": SNARE}),
        ),
        ErrorCode::NotFound,
        10,
    );
    assert_eq!(observed.borrow().len(), 10);
}

#[test]
fn rejects_stale_revisions_and_replays_a_mutation_only_once() {
    let mut session = Session::new(MockEngine::default());
    let request = tool_request(
        "stable".into(),
        "track.create".into(),
        json!({"trackId": DRUMS, "name": "Drums"}),
        Some(0),
    );
    let first = session.dispatch(request.clone());
    assert_eq!(first.status, Status::Applied);
    assert_eq!(session.dispatch(request.clone()), first);
    let changed = xyn_protocol::Request {
        args: json!({"trackId": BASS, "name": "Bass"}),
        ..request
    };
    failed(
        session.dispatch(changed.clone()),
        ErrorCode::InvalidArgument,
        1,
    );
    failed(
        session.dispatch(xyn_protocol::Request {
            request_id: "different".into(),
            ..changed
        }),
        ErrorCode::RevisionConflict,
        1,
    );
    failed(
        invoke(
            &mut session,
            "bad",
            "track.set",
            json!({"trackId": DRUMS, "extra": true}),
        ),
        ErrorCode::InvalidArgument,
        1,
    );
    failed(
        invoke(&mut session, "unsupported", "track.unknown", json!({})),
        ErrorCode::Unsupported,
        1,
    );
}

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        Self(std::env::temp_dir().join(format!(
            "xyn-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn unix_socket_is_private_and_rejects_oversized_header() {
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    fs::set_permissions(&directory.0, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        unix::LocalListener::bind(&directory.0).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    fs::set_permissions(&directory.0, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = unix::LocalListener::bind(&directory.0).unwrap();
    let path = listener.path().to_owned();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(unix::LocalListener::bind(&directory.0).is_err());
    let mut client = UnixStream::connect(&path).unwrap();
    client
        .write_all(&(MAX_MESSAGE_BYTES as u32 + 1).to_be_bytes())
        .unwrap();
    unix::serve_client(
        listener.accept().unwrap(),
        &mut Session::new(MockEngine::default()),
    )
    .unwrap();
    let mut header = [0; 4];
    client.read_exact(&mut header).unwrap();
    let mut payload = vec![0; u32::from_be_bytes(header) as usize];
    client.read_exact(&mut payload).unwrap();
    failed(
        serde_json::from_slice(&payload).unwrap(),
        ErrorCode::ResourceLimit,
        0,
    );
    drop(listener);
    assert!(!path.exists());
}

#[test]
fn mcp_initializes_lists_and_calls_the_live_unix_service() {
    let directory = TestDirectory::new();
    let listener = unix::LocalListener::bind(&directory.0).unwrap();
    let socket = listener.path().to_owned();
    let server = thread::spawn(move || {
        let mut session = Session::new(MockEngine::default());
        session
            .register_plugin_manifest(plugin_manifest(COMPRESSOR_MANIFEST), "1.0.0")
            .unwrap();
        for _ in 0..9 {
            unix::serve_client(listener.accept().unwrap(), &mut session).unwrap();
        }
    });
    let track_name = "音".repeat(128);
    let too_long = format!("{track_name}音");
    let messages = [
        json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"xyn_track_create","arguments":{"trackId":DRUMS,"name":track_name,"expectedRevision":0}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"xyn_project_get"}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"xyn_track_create","arguments":{"trackId":BASS,"name":too_long,"expectedRevision":1}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"xyn_track_set","arguments":{
            "trackId":DRUMS,"arm":true,"gainDb":-6,"gestureId":"drag","expectedRevision":1
        }}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"xyn_track_set","arguments":{
            "trackId":DRUMS,"arm":true,"gainDb":-6,"expectedRevision":1
        }}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"xyn_fx_add","arguments":{
            "trackId":DRUMS,"instanceId":SNARE,"pluginId":"fixture:orbit-compressor","expectedRevision":2
        }}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"xyn_fx_setParamValue","arguments":{
            "trackId":DRUMS,"instanceId":SNARE,"parameterId":"ratio","value":"5:1","expectedRevision":3
        }}}),
        json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"xyn_project_get"}}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"xyn_transport_seek","arguments":{"tick":240.0}}}),
    ];
    let data = messages
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let mut output = Vec::new();
    mcp::serve_scoped(
        &socket,
        &xyn_protocol::Capabilities::full(),
        BufReader::new(Cursor::new(data)),
        &mut output,
    )
    .unwrap();
    server.join().unwrap();
    let output = String::from_utf8(output).unwrap();
    let replies = output
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 11);
    assert_eq!(
        replies[10]["result"]["structuredContent"]["result"]["positionTicks"], 240,
        "{:?}",
        replies[10]
    );
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        replies[1]["result"]["tools"].as_array().unwrap().len(),
        ROUTES.len() - 1
    );
    let tools = replies[1]["result"]["tools"].as_array().unwrap();
    let track_create = tools
        .iter()
        .find(|tool| tool["name"] == "xyn_track_create")
        .unwrap();
    assert_eq!(
        track_create["inputSchema"]["properties"]["name"]["maxLength"],
        128
    );
    assert_eq!(replies[2]["result"]["isError"], false);
    assert_eq!(replies[2]["result"]["structuredContent"]["revision"], 1);
    assert_eq!(
        replies[3]["result"]["structuredContent"]["result"]["tracks"][DRUMS]["name"],
        track_name
    );
    assert_eq!(replies[4]["result"]["isError"], true);
    assert_eq!(
        replies[4]["result"]["structuredContent"]["error"]["code"],
        "INVALID_ARGUMENT"
    );
    assert_eq!(replies[4]["result"]["structuredContent"]["revision"], 1);
    assert_eq!(replies[5]["result"]["isError"], true);
    assert_eq!(
        replies[5]["result"]["structuredContent"]["error"]["code"],
        "INVALID_ARGUMENT"
    );
    assert_eq!(replies[5]["result"]["structuredContent"]["revision"], 1);
    assert_eq!(replies[6]["result"]["isError"], false);
    assert_eq!(replies[6]["result"]["structuredContent"]["revision"], 2);
    assert_eq!(replies[7]["result"]["isError"], false);
    assert_eq!(replies[8]["result"]["isError"], false);
    assert_eq!(replies[8]["result"]["structuredContent"]["revision"], 4);
    assert_eq!(
        replies[9]["result"]["structuredContent"]["result"]["tracks"][DRUMS]["effects"][SNARE]["parameters"]
            ["ratio"],
        0.5
    );

    let track_set = tools
        .iter()
        .find(|tool| tool["name"] == "xyn_track_set")
        .unwrap();
    let schema = &track_set["inputSchema"];
    assert_eq!(schema["if"], json!({"required": ["gestureId"]}));
    assert_eq!(schema["then"]["required"], json!(["gainDb"]));
    let alternatives = schema["anyOf"].as_array().unwrap();
    let forbidden = schema["then"]["not"]["anyOf"].as_array().unwrap();
    for field in ["arm", "muted", "pan", "meterTap"] {
        let rule = json!({"required":[field]});
        assert!(alternatives.contains(&rule));
        assert!(forbidden.contains(&rule));
    }
    assert!(!forbidden.contains(&json!({"required":["gainDb"]})));
}

#[test]
fn edits_effect_chain_order_and_preserves_connected_instances() {
    let mock = MockEngine::default();
    let observed = mock.applied.clone();
    let mut session = Session::new(mock);
    let mut request = 0;
    let mut call = |route, args| {
        request += 1;
        invoke(&mut session, &request.to_string(), route, args)
    };
    applied(
        call("track.create", json!({"trackId": DRUMS, "name": "Drums"})),
        1,
    );
    applied(
        call(
            "fx.add",
            json!({"trackId": DRUMS, "instanceId": SNARE, "pluginId": "rxla:dust"}),
        ),
        2,
    );
    failed(
        call(
            "fx.add",
            json!({"trackId": DRUMS, "instanceId": BASS_FX, "pluginId": "rxla:eq", "slot": 2}),
        ),
        ErrorCode::InvalidArgument,
        2,
    );
    applied(
        call(
            "fx.add",
            json!({"trackId": DRUMS, "instanceId": BASS_FX, "pluginId": "rxla:eq", "slot": 0}),
        ),
        3,
    );
    let snapshot = call("project.get", json!({})).result.unwrap();
    assert_eq!(
        snapshot["tracks"][DRUMS]["effectChain"],
        json!([BASS_FX, SNARE])
    );

    failed(
        call(
            "fx.move",
            json!({"trackId": DRUMS, "instanceId": SNARE, "slot": 2}),
        ),
        ErrorCode::InvalidArgument,
        3,
    );
    applied(
        call(
            "fx.move",
            json!({"trackId": DRUMS, "instanceId": BASS_FX, "slot": 1}),
        ),
        4,
    );
    applied(
        call(
            "fx.bypass",
            json!({"trackId": DRUMS, "instanceId": SNARE, "bypass": true}),
        ),
        5,
    );
    let snapshot = call("project.get", json!({})).result.unwrap();
    assert_eq!(
        snapshot["tracks"][DRUMS]["effectChain"],
        json!([SNARE, BASS_FX])
    );
    assert_eq!(snapshot["tracks"][DRUMS]["effects"][SNARE]["bypass"], true);

    applied(
        call(
            "route.connect",
            json!({
                "routeId": ROUTE_A,
                "source": {"kind": "device", "deviceId": "usb-interface", "channel": 0},
                "destination": {"kind": "sidechain", "trackId": DRUMS, "instanceId": SNARE, "bus": 0, "channel": 0}
            }),
        ),
        6,
    );
    failed(
        call("fx.remove", json!({"trackId": DRUMS, "instanceId": SNARE})),
        ErrorCode::InvalidArgument,
        6,
    );
    applied(call("route.disconnect", json!({"routeId": ROUTE_A})), 7);
    applied(
        call("fx.remove", json!({"trackId": DRUMS, "instanceId": SNARE})),
        8,
    );
    let snapshot = call("project.get", json!({})).result.unwrap();
    assert_eq!(snapshot["tracks"][DRUMS]["effectChain"], json!([BASS_FX]));
    assert!(snapshot["tracks"][DRUMS]["effects"].get(SNARE).is_none());
    assert_eq!(observed.borrow().len(), 8);
}

#[test]
fn transactions_apply_once_or_fail_with_the_command_index() {
    let mock = MockEngine::default();
    let observed = mock.applied.clone();
    let mut session = Session::new(mock);
    let transaction = |id: &str, commands| {
        let mut request = tool_request(
            id.into(),
            "project.transaction".into(),
            json!({"commands": commands}),
            Some(0),
        );
        request.transaction_id = Some(id.into());
        request
    };
    let create = json!({"command":"track.create","args":{"trackId":DRUMS,"name":"Drums"}});
    let effect =
        json!({"command":"fx.add","args":{"trackId":DRUMS,"instanceId":SNARE,"pluginId":"mock"}});
    let param = |parameter_id, value| json!({"command":"fx.setParam","args":{"trackId":DRUMS,"instanceId":SNARE,"parameterId":parameter_id,"value":value}});
    for (id, command, code) in [
        ("invalid", param("dust", 1.5), ErrorCode::InvalidArgument),
        (
            "query",
            json!({"command":"project.get"}),
            ErrorCode::InvalidArgument,
        ),
        ("engine", param("engine-busy", 0.5), ErrorCode::RtBusy),
    ] {
        let response = session.dispatch(transaction(
            id,
            vec![create.clone(), effect.clone(), command],
        ));
        assert!(
            response
                .error
                .as_ref()
                .unwrap()
                .message
                .starts_with("command[2]")
        );
        failed(response, code, 0);
        assert!(observed.borrow().is_empty());
        assert_eq!(
            invoke(&mut session, "get", "project.get", json!({}))
                .result
                .unwrap()["tracks"],
            track_readback(master_only())
        );
    }
    failed(
        session.dispatch(transaction(
            "limit",
            vec![json!({"command":"project.get"}); xyn_protocol::MAX_TRANSACTION_COMMANDS + 1],
        )),
        ErrorCode::ResourceLimit,
        0,
    );
    let input = json!({"command":"track.setInput","args":{"trackId":DRUMS,"input":{"kind":"hardware","channels":[0,1]}}});
    let refused = session.dispatch(transaction(
        "engine-with-input",
        vec![
            create.clone(),
            input,
            effect.clone(),
            param("engine-busy", 0.5),
        ],
    ));
    assert!(
        refused
            .error
            .as_ref()
            .unwrap()
            .message
            .starts_with("command[3]")
    );
    failed(refused, ErrorCode::RtBusy, 0);
    assert!(observed.borrow().is_empty());

    let request = transaction("valid", vec![create, effect, param("dust", 0.5)]);
    applied(session.dispatch(request.clone()), 1);
    applied(session.dispatch(request), 1);
    assert_eq!(observed.borrow().len(), 3);
    assert_eq!(
        invoke(&mut session, "get", "project.get", json!({}))
            .result
            .unwrap()["tracks"][DRUMS]["effects"][SNARE]["parameters"]["dust"],
        0.5
    );
}

#[test]
fn history_roundtrips_each_edit_and_clears_redo_on_new_work() {
    let mut session = Session::new(MockEngine::default());
    let mut serial = 0;
    let mut call = |route, args| {
        serial += 1;
        invoke(&mut session, &format!("history-{serial}"), route, args)
    };
    let model = |response: Response| {
        let result = response.result.unwrap();
        json!({"tracks": result["tracks"], "routes": result["routes"]})
    };
    for (route, args) in [
        ("track.create", json!({"trackId":DRUMS,"name":"Drums"})),
        ("track.set", json!({"trackId":DRUMS,"gainDb":-6})),
        (
            "fx.add",
            json!({"trackId":DRUMS,"instanceId":SNARE,"pluginId":"mock"}),
        ),
        (
            "fx.add",
            json!({"trackId":DRUMS,"instanceId":BASS_FX,"pluginId":"mock"}),
        ),
        (
            "fx.move",
            json!({"trackId":DRUMS,"instanceId":SNARE,"slot":1}),
        ),
        (
            "fx.setParam",
            json!({"trackId":DRUMS,"instanceId":SNARE,"parameterId":"dust","value":0.5}),
        ),
        (
            "fx.bypass",
            json!({"trackId":DRUMS,"instanceId":SNARE,"bypass":true}),
        ),
        (
            "route.connect",
            json!({"routeId":ROUTE_A,"source":{"kind":"device","deviceId":"mock","channel":0},"destination":{"kind":"track","trackId":DRUMS,"channel":0}}),
        ),
        ("route.disconnect", json!({"routeId":ROUTE_A})),
        ("fx.remove", json!({"trackId":DRUMS,"instanceId":SNARE})),
        ("track.remove", json!({"trackId":DRUMS})),
    ] {
        let before = model(call("project.get", json!({})));
        let edit = call(route, args);
        assert_eq!(edit.status, Status::Applied, "{edit:?}");
        let after = model(call("project.get", json!({})));
        applied(call("project.undo", json!({})), edit.revision + 1);
        assert_eq!(model(call("project.get", json!({}))), before);
        applied(call("project.redo", json!({})), edit.revision + 2);
        assert_eq!(model(call("project.get", json!({}))), after);
    }
    assert_eq!(call("project.undo", json!({})).status, Status::Applied);
    assert_eq!(
        call("track.set", json!({"trackId":DRUMS,"arm":true})).status,
        Status::Applied
    );
    assert_eq!(
        call("project.get", json!({})).result.unwrap()["redoDepth"],
        0
    );
}

#[test]
fn history_coalesces_explicit_gestures_and_bounds_depth() {
    let mut session = Session::new(MockEngine::default());
    applied(
        invoke(
            &mut session,
            "create",
            "track.create",
            json!({"trackId":DRUMS,"name":"Drums"}),
        ),
        1,
    );
    applied(
        invoke(
            &mut session,
            "add",
            "fx.add",
            json!({"trackId":DRUMS,"instanceId":SNARE,"pluginId":"mock"}),
        ),
        2,
    );
    for (index, gain) in [-3, -6].into_iter().enumerate() {
        applied(
            invoke(
                &mut session,
                &format!("gain-{index}"),
                "track.set",
                json!({"trackId":DRUMS,"gainDb":gain,"gestureId":"drag"}),
            ),
            index as u64 + 3,
        );
    }
    for (index, value) in [0.25, 0.5].into_iter().enumerate() {
        applied(
            invoke(
                &mut session,
                &format!("fx-{index}"),
                "fx.setParam",
                json!({"trackId":DRUMS,"instanceId":SNARE,"parameterId":"dust","value":value,"gestureId":"drag"}),
            ),
            index as u64 + 5,
        );
    }
    assert_eq!(
        invoke(&mut session, "snapshot", "project.get", json!({}))
            .result
            .unwrap()["undoDepth"],
        4
    );
    applied(
        invoke(&mut session, "undo-fx", "project.undo", json!({})),
        7,
    );
    let snapshot = invoke(&mut session, "snapshot", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(
        snapshot["tracks"][DRUMS]["effects"][SNARE]["parameters"],
        json!({})
    );
    assert_eq!(snapshot["tracks"][DRUMS]["gainDb"], -6.0);
    for index in 0..20 {
        applied(
            invoke(
                &mut session,
                &format!("arm-{index}"),
                "track.set",
                json!({"trackId":DRUMS,"arm":index % 2 == 0}),
            ),
            index + 8,
        );
    }
    let snapshot = invoke(&mut session, "snapshot", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(snapshot["undoDepth"], 16);
    assert_eq!(snapshot["redoDepth"], 0);
}

#[test]
fn clone_except_preserves_original_and_outgoing_bus_across_undo_redo() {
    const NEW_EQ: &str = "5f845e90-2f87-4832-89ca-373045cfee08";
    const COPY: &str = "5f845e90-2f87-4832-89ca-373045cfee09";
    let mut session = Session::new(MockEngine::default());
    let mut serial = 0;
    let mut call = |route, args| {
        serial += 1;
        invoke(&mut session, &format!("clone-{serial}"), route, args)
    };
    let graph = |response: Response| {
        let result = response.result.unwrap();
        json!({"tracks": result["tracks"], "routes": result["routes"]})
    };
    for (route, args) in [
        ("track.create", json!({"trackId":DRUMS,"name":"Kick"})),
        ("track.create", json!({"trackId":BASS,"name":"Bus"})),
        ("track.set", json!({"trackId":DRUMS,"gainDb":-9,"arm":true})),
        (
            "fx.add",
            json!({"trackId":DRUMS,"instanceId":SNARE,"pluginId":"mock-compressor"}),
        ),
        (
            "fx.add",
            json!({"trackId":DRUMS,"instanceId":BASS_FX,"pluginId":"mock-eq"}),
        ),
        (
            "fx.setParam",
            json!({"trackId":DRUMS,"instanceId":BASS_FX,"parameterId":"band1","value":0.75}),
        ),
        (
            "route.connect",
            json!({"routeId":ROUTE_A,"source":{"kind":"track","trackId":DRUMS,"channel":0},"destination":{"kind":"track","trackId":BASS,"channel":0}}),
        ),
        (
            "route.connect",
            json!({"routeId":ROUTE_B,"source":{"kind":"device","deviceId":"mock","channel":0},"destination":{"kind":"track","trackId":DRUMS,"channel":0}}),
        ),
    ] {
        let response = call(route, args);
        assert_eq!(response.status, Status::Applied, "{response:?}");
    }
    let before = graph(call("project.get", json!({})));
    applied(
        call(
            "track.clone",
            json!({
                "sourceTrackId":DRUMS,"newTrackId":COPY,"name":"Kick copy",
                "instanceIds":{BASS_FX:NEW_EQ},"exceptInstanceIds":[SNARE],"routeIds":{ROUTE_A:ROUTE_C}
            }),
        ),
        9,
    );
    let after = graph(call("project.get", json!({})));
    assert_eq!(after["tracks"][DRUMS], before["tracks"][DRUMS]);
    assert_eq!(after["tracks"][COPY]["effectChain"], json!([NEW_EQ]));
    assert_eq!(
        after["tracks"][COPY]["effects"][NEW_EQ],
        before["tracks"][DRUMS]["effects"][BASS_FX]
    );
    assert_eq!(after["tracks"][COPY]["gainDb"], -9.0);
    assert_eq!(after["tracks"][COPY]["armed"], false);
    assert_eq!(after["routes"].as_object().unwrap().len(), 3);
    assert_eq!(after["routes"][ROUTE_C]["source"]["trackId"], COPY);
    assert_eq!(
        after["routes"][ROUTE_C]["destination"],
        before["routes"][ROUTE_A]["destination"]
    );
    applied(call("project.undo", json!({})), 10);
    assert_eq!(graph(call("project.get", json!({}))), before);
    applied(call("project.redo", json!({})), 11);
    assert_eq!(graph(call("project.get", json!({}))), after);
}

#[test]
fn malformed_transaction_entries_report_their_index_without_applying() {
    let mock = MockEngine::default();
    let observed = mock.applied.clone();
    let mut session = Session::new(mock);
    for (id, invalid) in [
        ("missing", json!({"args": {}})),
        ("type", json!({"command": 7})),
    ] {
        let mut request = tool_request(
            id.into(),
            "project.transaction".into(),
            json!({"commands": [
                {"command":"track.create","args":{"trackId":DRUMS,"name":"Drums"}},
                {"command":"track.set","args":{"trackId":DRUMS,"gainDb":-6}},
                invalid
            ]}),
            Some(0),
        );
        request.transaction_id = Some(id.into());
        let response = session.dispatch(request);
        assert_eq!(
            response.error.as_ref().unwrap().code,
            ErrorCode::InvalidArgument
        );
        assert!(
            response
                .error
                .as_ref()
                .unwrap()
                .message
                .starts_with("command[2]: "),
            "{response:?}"
        );
        failed(response, ErrorCode::InvalidArgument, 0);
        assert!(observed.borrow().is_empty());
        assert_eq!(
            invoke(&mut session, "snapshot", "project.get", json!({}))
                .result
                .unwrap()["tracks"],
            track_readback(master_only())
        );
    }
}

#[test]
fn transaction_ids_are_bounded_by_characters() {
    let mut session = Session::new(MockEngine::default());
    let mut request = tool_request(
        "unicode-id".into(),
        "project.transaction".into(),
        json!({"commands": [
            {"command":"track.create","args":{"trackId":DRUMS,"name":"Drums"}}
        ]}),
        Some(0),
    );
    let accepted_id = "音".repeat(128);
    request.transaction_id = Some(format!("{accepted_id}音"));
    failed(
        session.dispatch(request.clone()),
        ErrorCode::InvalidArgument,
        0,
    );

    request.request_id = "within-limit".into();
    request.transaction_id = Some(accepted_id);
    applied(session.dispatch(request), 1);
}

#[test]
fn transaction_undo_and_redo_wait_for_engine_restore() {
    let mock = MockEngine::default();
    let refuse = mock.refuse_restore.clone();
    let restored = mock.restored.clone();
    let mut session = Session::new(mock);
    let mut transaction = tool_request(
        "transaction".into(),
        "project.transaction".into(),
        json!({"commands": [
            {"command":"track.create","args":{"trackId":DRUMS,"name":"Drums"}},
            {"command":"track.set","args":{"trackId":DRUMS,"gainDb":-6}},
        ]}),
        Some(0),
    );
    transaction.transaction_id = Some("transaction".into());
    applied(session.dispatch(transaction), 1);

    let mut snapshot = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(snapshot["undoDepth"], 1);
    assert_eq!(snapshot["redoDepth"], 0);
    for (route, revision, undo_depth, redo_depth) in
        [("project.undo", 1, 0, 1), ("project.redo", 2, 1, 0)]
    {
        let restore_count = restored.borrow().len();
        refuse.set(true);
        failed(
            invoke(&mut session, &format!("{route}-refused"), route, json!({})),
            ErrorCode::RtBusy,
            revision,
        );
        assert_eq!(restored.borrow().len(), restore_count);
        let unchanged = invoke(&mut session, "get", "project.get", json!({}));
        assert_eq!(unchanged.revision, revision);
        assert_eq!(unchanged.result.unwrap(), snapshot);

        refuse.set(false);
        applied(invoke(&mut session, route, route, json!({})), revision + 1);
        assert_eq!(restored.borrow().len(), restore_count + 1);
        snapshot = invoke(&mut session, "get", "project.get", json!({}))
            .result
            .unwrap();
        assert_eq!(snapshot["undoDepth"], undo_depth);
        assert_eq!(snapshot["redoDepth"], redo_depth);
        assert_eq!(
            track_readback(restored.borrow()[restore_count]["tracks"].clone()),
            snapshot["tracks"]
        );
    }
    assert_eq!(restored.borrow()[0]["tracks"], master_only());
    assert_eq!(restored.borrow()[1]["tracks"][DRUMS]["gainDb"], -6.0);
}

#[test]
fn project_checkpoint_roundtrips_model_and_clears_history_after_restore() {
    use xyn_control::storage::RootedProjectStore;

    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    let projects = directory.0.join("sets");
    fs::create_dir(&projects).unwrap();
    let checkpoint = json!({"path": "sets/session.json"});
    let mock = MockEngine::default();
    let refused = mock.refuse_restore.clone();
    let restores = mock.restored.clone();
    let mut session =
        Session::new(mock).with_project_store(RootedProjectStore::new(&directory.0).unwrap());

    for (index, (command, args)) in [
        ("track.create", json!({"trackId":DRUMS,"name":"Drums"})),
        ("track.set", json!({"trackId":DRUMS,"gainDb":-12.1,"arm":true})),
        ("fx.add", json!({"trackId":DRUMS,"instanceId":SNARE,"pluginId":"fixture:one"})),
        ("fx.add", json!({"trackId":DRUMS,"instanceId":BASS_FX,"pluginId":"fixture:two","slot":0})),
        ("fx.setParam", json!({"trackId":DRUMS,"instanceId":SNARE,"parameterId":"mix","value":0.1})),
        ("fx.bypass", json!({"trackId":DRUMS,"instanceId":BASS_FX,"bypass":true})),
        ("route.connect", json!({"routeId":ROUTE_A,
            "source":{"kind":"device","deviceId":"interface","channel":1},
            "destination":{"kind":"sidechain","trackId":DRUMS,"instanceId":SNARE,"bus":0,"channel":0}})),
    ].into_iter().enumerate() {
        applied(invoke(&mut session, &format!("setup-{index}"), command, args), index as u64 + 1);
    }
    let saved = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    applied(
        invoke(&mut session, "save", "project.save", checkpoint.clone()),
        7,
    );
    let file = projects.join("session.json");
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let document: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(document["schemaVersion"], 16);
    assert!(document["project"].get("undoDepth").is_none());

    applied(invoke(&mut session, "undo", "project.undo", json!({})), 8);
    let edited = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_ne!(edited["routes"], saved["routes"]);
    assert_eq!(edited["redoDepth"], 1);
    refused.set(true);
    failed(
        invoke(
            &mut session,
            "refused-open",
            "project.open",
            checkpoint.clone(),
        ),
        ErrorCode::RtBusy,
        8,
    );
    assert_eq!(
        invoke(&mut session, "get", "project.get", json!({}))
            .result
            .unwrap(),
        edited
    );

    refused.set(false);
    applied(invoke(&mut session, "open", "project.open", checkpoint), 9);
    let reopened = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(reopened["tracks"], saved["tracks"]);
    assert_eq!(reopened["routes"], edited["routes"]);
    assert_eq!(reopened["undoDepth"], 0);
    assert_eq!(reopened["redoDepth"], 0);
    assert_eq!(
        track_readback(restores.borrow().last().unwrap()["tracks"].clone()),
        reopened["tracks"]
    );
    fs::remove_file(file).unwrap();
}

#[test]
fn invalid_project_files_and_path_escapes_leave_the_session_untouched() {
    use std::os::unix::fs::symlink;
    use xyn_control::storage::RootedProjectStore;

    let directory = TestDirectory::new();
    let outside = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    fs::create_dir(&outside.0).unwrap();
    let outside_file = outside.0.join("session.json");
    let outside_bytes = br#"{"schemaVersion":1,"project":{"tracks":{},"routes":{}}}"#;
    fs::write(&outside_file, outside_bytes).unwrap();
    symlink(&outside.0, directory.0.join("linked-dir")).unwrap();
    symlink(&outside_file, directory.0.join("linked-file.json")).unwrap();

    let mock = MockEngine::default();
    let restores = mock.restored.clone();
    let mut session =
        Session::new(mock).with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    applied(
        invoke(
            &mut session,
            "create",
            "track.create",
            json!({"trackId":DRUMS,"name":"Drums"}),
        ),
        1,
    );
    let original = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    let bad_file = directory.0.join("invalid.json");
    for (case, bytes, code) in [
        ("malformed", b"{".as_slice(), ErrorCode::LoadFailed),
        ("future", br#"{"schemaVersion":4294967295,"project":{}}"#.as_slice(), ErrorCode::Unsupported),
        ("invalid-id", br#"{"schemaVersion":2,"project":{"tracks":{"invalid":{"name":"Track","gainDb":0,"armed":false,"effects":{},"effectChain":[]}},"routes":{},"patterns":{},"clips":{}}}"#.as_slice(), ErrorCode::LoadFailed),
    ] {
        fs::write(&bad_file, bytes).unwrap();
        failed(invoke(&mut session, case, "project.open", json!({"path":"invalid.json"})), code, 1);
    }

    for (index, path) in [
        "../session.json",
        "inside/../session.json",
        "linked-dir/session.json",
        "linked-file.json",
        outside_file.to_str().unwrap(),
    ]
    .into_iter()
    .enumerate()
    {
        for route in ["project.open", "project.save"] {
            failed(
                invoke(
                    &mut session,
                    &format!("{route}-{index}"),
                    route,
                    json!({"path":path}),
                ),
                ErrorCode::PermissionDenied,
                1,
            );
        }
    }
    assert_eq!(fs::read(&outside_file).unwrap(), outside_bytes);
    assert!(restores.borrow().is_empty());
    assert_eq!(
        invoke(&mut session, "get", "project.get", json!({}))
            .result
            .unwrap(),
        original
    );
    for file in [
        bad_file,
        outside_file,
        directory.0.join("linked-dir"),
        directory.0.join("linked-file.json"),
    ] {
        fs::remove_file(file).unwrap();
    }
}

#[test]
fn kick_pattern_and_clips_survive_undo_and_project_roundtrip() {
    use xyn_control::storage::RootedProjectStore;

    let root = TestDirectory::new();
    fs::create_dir(&root.0).unwrap();
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&root.0).unwrap());
    let mut serial = 0;
    let mut call = |route, args| {
        serial += 1;
        invoke(&mut session, &serial.to_string(), route, args)
    };
    applied(
        call("track.create", json!({"trackId":DRUMS,"name":"Kick"})),
        1,
    );
    let steps = [110, 0, 0, 0, 100, 0, 0, 0, 110, 0, 0, 0, 100, 0, 0, 0];
    let kick_note = json!({"startTick":0,"lengthTicks":240,"pitch":36,"velocity":100});
    let edits = [
        ("pattern.create", json!({"patternId":SNARE,"name":"Kick"})),
        ("pattern.setSteps", json!({"patternId":SNARE,"steps":steps})),
        (
            "pattern.setNotes",
            json!({"patternId":SNARE,"notes":[kick_note]}),
        ),
        (
            "clip.place",
            json!({"clipId":ROUTE_A,"patternId":SNARE,"trackId":DRUMS,"bar":0}),
        ),
        (
            "clip.place",
            json!({"clipId":ROUTE_B,"patternId":SNARE,"trackId":DRUMS,"startTick":3840}),
        ),
    ];
    let timeline = |response: Response| {
        let snapshot = response.result.unwrap();
        json!({"tracks": snapshot["tracks"], "routes": snapshot["routes"], "patterns": snapshot["patterns"], "clips": snapshot["clips"]})
    };
    let mut revision = 1;
    for (route, args) in edits {
        let before = timeline(call("project.get", json!({})));
        applied(call(route, args), revision + 1);
        let after = timeline(call("project.get", json!({})));
        applied(call("project.undo", json!({})), revision + 2);
        assert_eq!(timeline(call("project.get", json!({}))), before);
        applied(call("project.redo", json!({})), revision + 3);
        assert_eq!(timeline(call("project.get", json!({}))), after);
        revision += 3;
    }

    let expected = timeline(call("project.get", json!({})));
    assert_eq!(expected["patterns"][SNARE]["steps"], json!(steps));
    assert_eq!(expected["clips"][ROUTE_B]["startTick"], 3840);
    for (route, args) in [
        (
            "clip.place",
            json!({"clipId":ROUTE_C,"patternId":SNARE,"trackId":DRUMS,"startTick":3839}),
        ),
        (
            "clip.place",
            json!({"clipId":ROUTE_C,"patternId":SNARE,"trackId":DRUMS,"bar":u32::MAX}),
        ),
        (
            "pattern.setSteps",
            json!({"patternId":SNARE,"steps":vec![0; 17]}),
        ),
        ("pattern.setSteps", json!({"patternId":SNARE,"steps":[128]})),
        (
            "pattern.setNotes",
            json!({"patternId":SNARE,"notes":[kick_note, kick_note]}),
        ),
        (
            "pattern.setNotes",
            json!({"patternId":SNARE,"notes":[{"startTick":3839,"lengthTicks":2,"pitch":36,"velocity":127}]}),
        ),
    ] {
        failed(call(route, args), ErrorCode::InvalidArgument, revision);
    }
    assert_eq!(timeline(call("project.get", json!({}))), expected);

    applied(call("project.save", json!({"path":"kick.json"})), revision);
    applied(call("track.remove", json!({"trackId":DRUMS})), revision + 1);
    assert_eq!(timeline(call("project.get", json!({})))["clips"], json!({}));
    applied(
        call("project.open", json!({"path":"kick.json"})),
        revision + 2,
    );
    let reopened = timeline(call("project.get", json!({})));
    assert_eq!(reopened["patterns"], expected["patterns"]);
    assert_eq!(reopened["clips"], json!({}));
    let saved: Value =
        serde_json::from_slice(&fs::read(root.0.join("kick.json")).unwrap()).unwrap();
    assert_eq!(saved["project"]["clips"], expected["clips"]);
}

#[test]
fn schema_v1_project_migrates_to_empty_timeline_and_saves_in_current_schema() {
    use xyn_control::storage::RootedProjectStore;

    let root = TestDirectory::new();
    fs::create_dir(&root.0).unwrap();
    let file = root.0.join("legacy.json");
    fs::write(
        &file,
        json!({"schemaVersion":1,"project":{"tracks":{(DRUMS):{
        "name":"Legacy Kick","armed":false,"gainDb":-6,"effects":{},"effectChain":[]
    }},"routes":{}}})
        .to_string(),
    )
    .unwrap();
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&root.0).unwrap());
    applied(
        invoke(
            &mut session,
            "load",
            "project.open",
            json!({"path":"legacy.json"}),
        ),
        1,
    );
    let snapshot = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(snapshot["tracks"][DRUMS]["name"], "Legacy Kick");
    assert_eq!(snapshot["patterns"], json!({}));
    assert_eq!(snapshot["clips"], json!({}));
    applied(
        invoke(
            &mut session,
            "save",
            "project.save",
            json!({"path":"legacy.json"}),
        ),
        1,
    );
    let migrated: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(migrated["schemaVersion"], 16);
    assert_eq!(migrated["project"]["clips"], json!({}));
    fs::remove_file(file).unwrap();
}

#[test]
fn transport_reports_engine_acknowledgments_and_is_skipped_by_undo() {
    let mock = MockEngine::default();
    let refuse = mock.refuse_transport.clone();
    let calls = mock.transport_calls.clone();
    let mut session = Session::new(mock);
    let empty = json!({});
    failed(
        invoke(&mut session, "unarmed", "transport.record", empty.clone()),
        ErrorCode::InvalidArgument,
        0,
    );
    for (id, command, args) in [
        ("negative-tick", "transport.seek", json!({"tick":-1})),
        (
            "huge-tick",
            "transport.seek",
            json!({"tick":u64::from(u32::MAX)+1}),
        ),
        ("fractional-tick", "transport.seek", json!({"tick":240.5})),
        ("slow", "transport.setTempo", json!({"bpm":19.99})),
        ("fast", "transport.setTempo", json!({"bpm":400.01})),
        ("nan", "transport.setTempo", json!({"bpm":"NaN"})),
    ] {
        failed(
            invoke(&mut session, id, command, args),
            ErrorCode::InvalidArgument,
            0,
        );
    }
    assert!(calls.borrow().is_empty());
    let mut batch = tool_request(
        "batch".into(),
        "project.transaction".into(),
        json!({"commands":[
            {"command":"track.create","args":{"trackId":DRUMS,"name":"Drums"}},
            {"command":"transport.play"}
        ]}),
        Some(0),
    );
    batch.transaction_id = Some("batch".into());
    failed(session.dispatch(batch), ErrorCode::InvalidArgument, 0);
    assert!(calls.borrow().is_empty());
    applied(
        invoke(
            &mut session,
            "create",
            "track.create",
            json!({"trackId":DRUMS,"name":"Drums"}),
        ),
        1,
    );
    applied(
        invoke(
            &mut session,
            "arm",
            "track.set",
            json!({"trackId":DRUMS,"arm":true}),
        ),
        2,
    );

    refuse.set(true);
    failed(
        invoke(&mut session, "refused", "transport.play", empty.clone()),
        ErrorCode::RtBusy,
        2,
    );
    let snapshot = invoke(&mut session, "get", "project.get", empty.clone())
        .result
        .unwrap();
    assert_eq!(snapshot["transport"], Value::Null);

    refuse.set(false);
    for (id, route, args, revision, mode, tick, bpm) in [
        (
            "play",
            "transport.play",
            empty.clone(),
            3,
            "playing",
            0,
            120.0,
        ),
        (
            "seek",
            "transport.seek",
            json!({"tick":479}),
            4,
            "playing",
            240,
            120.0,
        ),
        (
            "tempo",
            "transport.setTempo",
            json!({"bpm":132.5}),
            5,
            "playing",
            240,
            132.5,
        ),
        (
            "record",
            "transport.record",
            empty.clone(),
            6,
            "recording",
            240,
            132.5,
        ),
        (
            "stop",
            "transport.stop",
            empty.clone(),
            7,
            "stopped",
            240,
            132.5,
        ),
    ] {
        let request = tool_request(id.into(), route.into(), args, Some(revision - 1));
        let response = session.dispatch(request.clone());
        let expected = json!({"mode":mode,"positionTicks":tick,"bpm":bpm});
        assert_eq!(response.result.as_ref(), Some(&expected));
        applied(response.clone(), revision);
        let count = calls.borrow().len();
        assert_eq!(session.dispatch(request), response);
        assert_eq!(calls.borrow().len(), count);
        let snapshot = invoke(&mut session, "get", "project.get", empty.clone())
            .result
            .unwrap();
        assert_eq!(snapshot["transport"], expected);
        assert_eq!(snapshot["undoDepth"], 2);
    }

    applied(
        invoke(&mut session, "undo", "project.undo", empty.clone()),
        8,
    );
    let snapshot = invoke(&mut session, "get", "project.get", empty)
        .result
        .unwrap();
    assert_eq!(snapshot["tracks"][DRUMS]["armed"], false);
    assert_eq!(snapshot["undoDepth"], 1);
    assert_eq!(
        snapshot["transport"],
        json!({"mode":"stopped","positionTicks":240,"bpm":132.5})
    );
}

fn plugin_manifest(source: &str) -> xyn_protocol::PluginManifest {
    serde_json::from_str(source).expect("valid fixture manifest JSON")
}

const COMPRESSOR_MANIFEST: &str = include_str!("manifests/orbit-compressor.json");
const EQ_MANIFEST: &str = include_str!("manifests/prism-eq.json");

#[test]
fn manifested_units_normalize_before_engine_apply_and_preserve_instance_isolation() {
    let mock = MockEngine::default();
    let observed = mock.applied.clone();
    let mut session = Session::new(mock);
    session
        .register_plugin_manifest(plugin_manifest(COMPRESSOR_MANIFEST), "1.1.0")
        .unwrap();
    session
        .register_plugin_manifest(plugin_manifest(EQ_MANIFEST), "1.0.0")
        .unwrap();
    let mut revision = 0;
    for (route, args) in [
        ("track.create", json!({"trackId":DRUMS,"name":"Drums"})),
        ("track.create", json!({"trackId":BASS,"name":"Bass"})),
        (
            "fx.add",
            json!({"trackId":DRUMS,"instanceId":SNARE,"pluginId":"fixture:orbit-compressor"}),
        ),
        (
            "fx.add",
            json!({"trackId":BASS,"instanceId":BASS_FX,"pluginId":"fixture:prism-eq"}),
        ),
        (
            "fx.add",
            json!({"trackId":BASS,"instanceId":ROUTE_A,"pluginId":"fixture:orbit-compressor"}),
        ),
    ] {
        revision += 1;
        applied(
            invoke(&mut session, &format!("setup-{revision}"), route, args),
            revision,
        );
    }
    for (track, instance, id, display, normalized) in [
        (DRUMS, SNARE, "threshold", "-24 dB", 0.5),
        (DRUMS, SNARE, "ratio", "5:1", 0.5),
        (DRUMS, SNARE, "ratio", "2.7:0.3", 1.0),
        (DRUMS, SNARE, "ratio", "9:1", 1.0),
        (DRUMS, SNARE, "attack", "10ms", 0.5),
        (DRUMS, SNARE, "attack", "0.01 s", 0.5),
        (DRUMS, SNARE, "mix", "100 %", 1.0),
        (BASS, BASS_FX, "frequency", "20 Hz", 0.0),
        (BASS, BASS_FX, "frequency", "20kHz", 1.0),
        (BASS, BASS_FX, "q", "1.5", 0.5),
        (BASS, BASS_FX, "transpose", "6 st", 0.75),
        (BASS, ROUTE_A, "threshold", "-48db", 0.0),
    ] {
        revision += 1;
        applied(
            invoke(
                &mut session,
                &format!("display-{revision}"),
                "fx.setParamValue",
                json!({"trackId":track,"instanceId":instance,"parameterId":id,"value":display}),
            ),
            revision,
        );
        let actual = observed.borrow();
        let Command::FxSetParam(command) = actual.last().unwrap() else {
            panic!("engine should receive a normalized edit");
        };
        assert_eq!(
            (
                &*command.track_id,
                &*command.instance_id,
                &*command.parameter_id
            ),
            (track, instance, id)
        );
        assert!((command.value - normalized).abs() < 1e-6);
    }
    let snapshot = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(
        snapshot["tracks"][DRUMS]["effects"][SNARE]["parameters"]["threshold"],
        0.5
    );
    assert_eq!(
        snapshot["tracks"][BASS]["effects"][ROUTE_A]["parameters"]["threshold"],
        0.0
    );
    applied(
        invoke(&mut session, "undo", "project.undo", json!({})),
        revision + 1,
    );
    let undone = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(
        undone["tracks"][BASS]["effects"][ROUTE_A]["parameters"],
        json!({})
    );
    assert_eq!(
        undone["tracks"][DRUMS]["effects"][SNARE]["parameters"]["threshold"],
        0.5
    );
}

#[test]
fn manifest_registration_and_display_value_errors_preserve_state() {
    let mock = MockEngine::default();
    let observed = mock.applied.clone();
    let mut session = Session::new(mock);
    let compressor = plugin_manifest(COMPRESSOR_MANIFEST);
    let eq = plugin_manifest(EQ_MANIFEST);
    let mut future = compressor.clone();
    future.schema_version = xyn_protocol::PLUGIN_MANIFEST_SCHEMA_VERSION + 1;
    assert_eq!(
        session
            .register_plugin_manifest(future, "1.0.0")
            .unwrap_err()
            .code,
        ErrorCode::Unsupported
    );
    assert_eq!(
        session
            .register_plugin_manifest(compressor.clone(), "2.0.0")
            .unwrap_err()
            .code,
        ErrorCode::Unsupported
    );
    let mut invalid = eq.clone();
    invalid.parameters.get_mut("frequency").unwrap().min = 0.0;
    assert_eq!(
        session
            .register_plugin_manifest(invalid, "1.0.0")
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    session
        .register_plugin_manifest(compressor.clone(), "1.0.0")
        .unwrap();
    assert_eq!(
        session
            .register_plugin_manifest(compressor, "1.0.0")
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    session.register_plugin_manifest(eq, "1.0.0").unwrap();

    applied(
        invoke(
            &mut session,
            "track",
            "track.create",
            json!({"trackId":DRUMS,"name":"Drums"}),
        ),
        1,
    );
    for (index, (instance, plugin)) in [
        (SNARE, "fixture:orbit-compressor"),
        (BASS_FX, "fixture:prism-eq"),
        (ROUTE_A, "fixture:unmanifested"),
    ]
    .into_iter()
    .enumerate()
    {
        applied(
            invoke(
                &mut session,
                &format!("plugin-{index}"),
                "fx.add",
                json!({"trackId":DRUMS,"instanceId":instance,"pluginId":plugin}),
            ),
            index as u64 + 2,
        );
    }
    let before = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    for (index, (instance, parameter, display, code)) in [
        (SNARE, "threshold", "-24", ErrorCode::InvalidArgument),
        (SNARE, "threshold", "24 ms", ErrorCode::InvalidArgument),
        (SNARE, "threshold", "-48.01 dB", ErrorCode::InvalidArgument),
        (SNARE, "threshold", "NaN dB", ErrorCode::InvalidArgument),
        (SNARE, "threshold", "inf dB", ErrorCode::InvalidArgument),
        (SNARE, "ratio", "5:0", ErrorCode::InvalidArgument),
        (SNARE, "ratio", "9.1:1", ErrorCode::InvalidArgument),
        (SNARE, "mix", "100.01 %", ErrorCode::InvalidArgument),
        (SNARE, "unknown", "5 dB", ErrorCode::NotFound),
        (BASS_FX, "transpose", "0.5 st", ErrorCode::InvalidArgument),
        (
            BASS_FX,
            "frequency",
            "1e308 kHz",
            ErrorCode::InvalidArgument,
        ),
        (ROUTE_A, "mix", "40 %", ErrorCode::Unsupported),
        (ROUTE_B, "mix", "40 %", ErrorCode::NotFound),
    ]
    .into_iter()
    .enumerate()
    {
        failed(
            invoke(
                &mut session,
                &format!("bad-{index}"),
                "fx.setParamValue",
                json!({"trackId":DRUMS,"instanceId":instance,"parameterId":parameter,"value":display}),
            ),
            code,
            4,
        );
    }
    assert_eq!(observed.borrow().len(), 4);
    assert_eq!(
        invoke(&mut session, "get", "project.get", json!({}))
            .result
            .unwrap(),
        before
    );
    applied(
        invoke(
            &mut session,
            "normalized",
            "fx.setParam",
            json!({"trackId":DRUMS,"instanceId":ROUTE_A,"parameterId":"mix","value":0.4}),
        ),
        5,
    );
}

#[test]
fn transaction_resolves_display_values_against_new_instances_in_the_staged_project() {
    let mock = MockEngine::default();
    let observed = mock.applied.clone();
    let mut session = Session::new(mock);
    session
        .register_plugin_manifest(plugin_manifest(COMPRESSOR_MANIFEST), "1.0.0")
        .unwrap();
    for (id, value) in [("bad", "5 dB"), ("good", "5:1")] {
        let mut batch = tool_request(
            id.into(),
            "project.transaction".into(),
            json!({"commands":[
                {"command":"track.create","args":{"trackId":DRUMS,"name":"Drums"}},
                {"command":"fx.add","args":{"trackId":DRUMS,"instanceId":SNARE,"pluginId":"fixture:orbit-compressor"}},
                {"command":"fx.setParamValue","args":{"trackId":DRUMS,"instanceId":SNARE,"parameterId":"ratio","value":value}}
            ]}),
            Some(0),
        );
        batch.transaction_id = Some(id.into());
        let response = session.dispatch(batch);
        if id == "bad" {
            assert!(
                response
                    .error
                    .as_ref()
                    .unwrap()
                    .message
                    .starts_with("command[2]:")
            );
            failed(response, ErrorCode::InvalidArgument, 0);
            assert!(observed.borrow().is_empty());
            assert_eq!(
                invoke(&mut session, "get", "project.get", json!({}))
                    .result
                    .unwrap()["tracks"],
                track_readback(master_only())
            );
        } else {
            applied(response, 1);
            assert!(
                matches!(observed.borrow().last(), Some(Command::FxSetParam(args)) if args.value == 0.5)
            );
        }
    }
}

fn transaction(id: &str, commands: Vec<Value>) -> xyn_protocol::Request {
    let mut request = tool_request(
        id.into(),
        "project.transaction".into(),
        json!({"commands": commands}),
        None,
    );
    request.transaction_id = Some(id.into());
    request
}

#[test]
fn mixer_sends_are_reversible_and_cycles_report_the_combined_path() {
    let mock = MockEngine::default();
    let observed = mock.applied.clone();
    let mut session = Session::new(mock);
    let mut setup = transaction(
        "mixer-setup",
        vec![
            json!({"command":"track.create","args":{"trackId":DRUMS,"name":"Drums","kind":"instrument"}}),
            json!({"command":"bus.create","args":{"trackId":BASS,"name":"Bus A"}}),
            json!({"command":"bus.create","args":{"trackId":ROUTE_C,"name":"Bus B"}}),
            json!({"command":"fx.add","args":{"trackId":DRUMS,"instanceId":SNARE,"pluginId":"fixture"}}),
            json!({"command":"send.add","args":{"sendId":ROUTE_A,"sourceTrackId":DRUMS,"targetBusId":BASS,"tap":"preFader","gainDb":-6}}),
            json!({"command":"send.add","args":{"sendId":ROUTE_B,"sourceTrackId":ROUTE_C,"targetBusId":BASS,"tap":"postFader","gainDb":-3}}),
        ],
    );
    setup.expected_revision = Some(0);
    applied(session.dispatch(setup), 1);
    let snapshot = invoke(&mut session, "mixer-snapshot", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(snapshot["tracks"][DRUMS]["kind"], "instrument");
    assert_eq!(snapshot["tracks"][BASS]["kind"], "bus");
    assert_eq!(snapshot["sends"][ROUTE_A]["tap"], "preFader");
    assert_eq!(snapshot["sends"][ROUTE_B]["tap"], "postFader");
    let master = snapshot["masterTrackId"].as_str().unwrap();
    failed(
        invoke(
            &mut session,
            "remove-master",
            "track.remove",
            json!({"trackId": master}),
        ),
        ErrorCode::InvalidArgument,
        1,
    );
    failed(
        invoke(
            &mut session,
            "remove-bus",
            "track.remove",
            json!({"trackId": BASS}),
        ),
        ErrorCode::InvalidArgument,
        1,
    );

    let connect = |from, to, sidechain| {
        json!({
            "routeId":BASS_FX,"source":{"kind":"track","trackId":from,"channel":0},
            "destination": if sidechain {
                json!({"kind":"sidechain","trackId":to,"instanceId":SNARE,"bus":0,"channel":0})
            } else { json!({"kind":"track","trackId":to,"channel":0}) }
        })
    };
    for (id, args, path) in [
        ("direct-cycle", connect(BASS, BASS, false), vec![BASS, BASS]),
        (
            "send-cycle",
            connect(BASS, ROUTE_C, false),
            vec![BASS, ROUTE_C, BASS],
        ),
        (
            "sidechain-cycle",
            connect(BASS, DRUMS, true),
            vec![BASS, DRUMS, BASS],
        ),
    ] {
        let response = invoke(&mut session, id, "route.connect", args);
        assert_eq!(response.status, Status::Failed, "{response:?}");
        assert_eq!(response.revision, 1);
        assert_eq!(response.error.unwrap().cycle_path, path);
    }
    let response = session.dispatch(transaction(
        "failed-cycle",
        vec![
            json!({"command":"send.set","args":{"sendId":ROUTE_A,"gainDb":-9}}),
            json!({"command":"route.connect","args":connect(BASS, DRUMS, true)}),
        ],
    ));
    assert_eq!(response.status, Status::Failed);
    let error = response.error.unwrap();
    assert!(error.message.starts_with("command[1]"));
    assert_eq!(error.cycle_path, [BASS, DRUMS, BASS]);
    assert_eq!(observed.borrow().len(), 6);
    assert_eq!(
        invoke(&mut session, "unchanged-mixer", "project.get", json!({}))
            .result
            .unwrap(),
        snapshot
    );

    applied(
        invoke(
            &mut session,
            "retarget",
            "send.set",
            json!({"sendId":ROUTE_A,"targetBusId":ROUTE_C,"gainDb":-9,"tap":"postFader"}),
        ),
        2,
    );
    applied(
        invoke(
            &mut session,
            "remove",
            "send.remove",
            json!({"sendId":ROUTE_B}),
        ),
        3,
    );
    let edited = invoke(&mut session, "edited-mixer", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(edited["sends"][ROUTE_A]["targetBusId"], ROUTE_C);
    assert_eq!(edited["sends"][ROUTE_A]["gainDb"], -9.0);
    assert_eq!(edited["sends"][ROUTE_A]["tap"], "postFader");
    assert!(edited["sends"].get(ROUTE_B).is_none());
    applied(
        invoke(&mut session, "undo-remove", "project.undo", json!({})),
        4,
    );
    applied(
        invoke(&mut session, "undo-set", "project.undo", json!({})),
        5,
    );
    assert_eq!(
        invoke(&mut session, "undone-mixer", "project.get", json!({}))
            .result
            .unwrap()["sends"],
        snapshot["sends"]
    );
}

#[test]
fn mixer_latency_aligns_three_branches_and_recomputes_after_plugin_changes() {
    let mock = MockEngine::default();
    let latencies = mock.latencies.clone();
    let mut session = Session::new(mock);
    let bus = ROUTE_C;
    let third = "00000000-0000-4000-8000-000000000020";
    let third_fx = "00000000-0000-4000-8000-000000000021";
    let third_route = "00000000-0000-4000-8000-000000000022";
    let bus_fx = "00000000-0000-4000-8000-000000000023";
    let mut commands = vec![
        json!({"command":"bus.create","args":{"trackId":bus,"name":"Sum"}}),
        json!({"command":"fx.add","args":{"trackId":bus,"instanceId":bus_fx,"pluginId":"fixture"}}),
    ];
    latencies.borrow_mut().insert(bus_fx.into(), 12);
    for (track, effect, route, samples) in [
        (DRUMS, SNARE, ROUTE_A, 10),
        (BASS, BASS_FX, ROUTE_B, 70),
        (third, third_fx, third_route, 30),
    ] {
        commands.extend([
            json!({"command":"track.create","args":{"trackId":track,"name":"Branch"}}),
            json!({"command":"fx.add","args":{"trackId":track,"instanceId":effect,"pluginId":"fixture"}}),
            json!({"command":"route.connect","args":{"routeId":route,
                "source":{"kind":"track","trackId":track,"channel":0},
                "destination":{"kind":"track","trackId":bus,"channel":0}}}),
        ]);
        latencies.borrow_mut().insert(effect.into(), samples);
    }
    applied(session.dispatch(transaction("latency-graph", commands)), 1);
    let latency = |session: &mut Session<MockEngine>| {
        invoke(session, "get-latency", "mixer.latency", json!({}))
            .result
            .unwrap()
    };
    let initial = latency(&mut session);
    assert_eq!(
        initial["routeDelaySamples"],
        json!({(ROUTE_A):60,(ROUTE_B):0,(third_route):40})
    );
    assert_eq!(initial["tracks"][DRUMS]["pathLatencySamples"], 22);
    assert_eq!(initial["tracks"][third]["pathLatencySamples"], 42);
    assert_eq!(initial["tracks"][BASS]["pathLatencySamples"], 82);
    assert_eq!(initial["tracks"][bus]["outputLatencySamples"], 82);

    latencies.borrow_mut().insert(third_fx.into(), 100);
    let updated = latency(&mut session);
    assert_eq!(updated["pluginLatencySamples"][third_fx], 100);
    assert_eq!(
        updated["routeDelaySamples"],
        json!({(ROUTE_A):90,(ROUTE_B):30,(third_route):0})
    );
    applied(
        invoke(
            &mut session,
            "bypass",
            "fx.bypass",
            json!({"trackId":third,"instanceId":third_fx,"bypass":true}),
        ),
        2,
    );
    assert_eq!(latency(&mut session)["routeDelaySamples"][third_route], 70);
    applied(
        invoke(&mut session, "undo-bypass", "project.undo", json!({})),
        3,
    );
    assert_eq!(latency(&mut session), updated);
}

#[test]
fn mixer_schema_two_migration_preserves_ids_and_roundtrips_sends() {
    use xyn_control::storage::RootedProjectStore;
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    let existing = "00000000-0000-0000-0000-000000000000";
    fs::write(directory.0.join("v2.json"), serde_json::to_vec(&json!({
        "schemaVersion":2,"project":{
            "tracks":{(existing):{"name":"Legacy","armed":false,"gainDb":0,"effects":{},"effectChain":[]}},
            "routes":{},"patterns":{},"clips":{}
        }
    })).unwrap()).unwrap();
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    applied(
        invoke(
            &mut session,
            "migrate",
            "project.open",
            json!({"path":"v2.json"}),
        ),
        1,
    );
    let snapshot = invoke(&mut session, "legacy", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(snapshot["tracks"][existing]["kind"], "audio");
    assert_ne!(snapshot["masterTrackId"], existing);
    applied(
        invoke(
            &mut session,
            "bus",
            "bus.create",
            json!({"trackId":BASS,"name":"Bus"}),
        ),
        2,
    );
    applied(
        invoke(
            &mut session,
            "send",
            "send.add",
            json!({"sendId":ROUTE_A,"sourceTrackId":existing,"targetBusId":BASS,"tap":"postFader","gainDb":-4}),
        ),
        3,
    );
    let file = json!({"path":"v3.json"});
    applied(
        invoke(&mut session, "save-mixer", "project.save", file.clone()),
        3,
    );
    let document: Value =
        serde_json::from_slice(&fs::read(directory.0.join("v3.json")).unwrap()).unwrap();
    assert_eq!(document["schemaVersion"], 16);
    applied(
        invoke(
            &mut session,
            "drop-send",
            "send.remove",
            json!({"sendId":ROUTE_A}),
        ),
        4,
    );
    applied(
        invoke(&mut session, "restore-mixer", "project.open", file),
        5,
    );
    let reopened = invoke(&mut session, "opened-mixer", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(document["project"]["sends"][ROUTE_A]["targetBusId"], BASS);
    assert_eq!(reopened["sends"], json!({}));
    assert_eq!(
        reopened["tracks"],
        track_readback(document["project"]["tracks"].clone())
    );
}

#[test]
fn audio_assets_trim_split_fade_and_keep_the_source_untouched() {
    use sha2::{Digest, Sha256};
    use xyn_control::storage::RootedProjectStore;
    let dir = TestDirectory::new();
    fs::create_dir(&dir.0).unwrap();
    let source: Vec<_> = (0..1000_u16).flat_map(u16::to_le_bytes).collect();
    let hash = format!("{:x}", Sha256::digest(&source));
    fs::write(dir.0.join("drums.raw"), &source).unwrap();
    std::os::unix::fs::symlink("drums.raw", dir.0.join("link.raw")).unwrap();
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&dir.0).unwrap());
    for (id, path, code) in [
        ("escape", "../drums.raw", ErrorCode::PermissionDenied),
        ("link", "link.raw", ErrorCode::PermissionDenied),
    ] {
        failed(
            invoke(
                &mut session,
                id,
                "asset.register",
                json!({"sha256":hash,"path":path,"sampleRate":48000,"frames":1000}),
            ),
            code,
            0,
        );
    }
    failed(
        invoke(
            &mut session,
            "bad-hash",
            "asset.register",
            json!({
                "sha256":"0".repeat(64),"path":"drums.raw","sampleRate":48000,"frames":1000
            }),
        ),
        ErrorCode::InvalidArgument,
        0,
    );
    let placement = json!({"clipId":SNARE,"trackId":DRUMS,"assetSha256":hash,"startSample":100,
        "offsetSamples":20,"lengthSamples":400});
    applied(session.dispatch(transaction("audio-batch", vec![
        json!({"command":"track.create","args":{"trackId":DRUMS,"name":"Drums"}}),
        json!({"command":"asset.register","args":{"sha256":hash,"path":"drums.raw","sampleRate":48000,"frames":1000}}),
        json!({"command":"audioClip.place","args":placement}),
    ])), 1);
    let mut overlap = placement.clone();
    overlap["clipId"] = ROUTE_C.into();
    failed(
        invoke(&mut session, "overlap", "audioClip.place", overlap),
        ErrorCode::InvalidArgument,
        1,
    );
    for (serial, (route, args)) in [
        (
            "audioClip.trim",
            json!({"clipId":SNARE,"startSample":120,"offsetSamples":40,"lengthSamples":380}),
        ),
        (
            "audioClip.fade",
            json!({"clipId":SNARE,"fadeIn":{"lengthSamples":170,"curve":"linear"},
            "fadeOut":{"lengthSamples":50,"curve":"equalPower"}}),
        ),
        (
            "audioClip.split",
            json!({"clipId":SNARE,"atSample":150,"leftClipId":ROUTE_A,"rightClipId":ROUTE_B}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        applied(
            invoke(&mut session, &format!("audio-{serial}"), route, args),
            serial as u64 + 2,
        );
    }
    let snapshot = |s: &mut Session<MockEngine>| {
        invoke(s, "read-audio", "project.get", json!({}))
            .result
            .unwrap()
    };
    let split = snapshot(&mut session);
    let left = &split["audioClips"][ROUTE_A];
    let right = &split["audioClips"][ROUTE_B];
    assert!(split["audioClips"].get(SNARE).is_none());
    assert_eq!(left["offsetSamples"], 40);
    assert_eq!(left["lengthSamples"], 150);
    assert_eq!(right["startSample"], 270);
    assert_eq!(right["offsetSamples"], 190);
    assert_eq!(right["lengthSamples"], 230);
    assert_eq!(right["fades"], left["fades"]);
    assert_eq!(left["fades"]["fadeIn"]["curve"], "linear");
    assert_eq!(left["fades"]["fadeOut"]["curve"], "equalPower");
    applied(
        invoke(&mut session, "undo-split", "project.undo", json!({})),
        5,
    );
    assert_eq!(
        snapshot(&mut session)["audioClips"][SNARE]["lengthSamples"],
        380
    );
    applied(
        invoke(&mut session, "redo-split", "project.redo", json!({})),
        6,
    );
    applied(
        invoke(
            &mut session,
            "save-audio",
            "project.save",
            json!({"path":"audio.json"}),
        ),
        6,
    );
    drop(session);
    let mut reopened = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&dir.0).unwrap());
    applied(
        invoke(
            &mut reopened,
            "open-audio",
            "project.open",
            json!({"path":"audio.json"}),
        ),
        6,
    );
    assert_eq!(snapshot(&mut reopened)["audioClips"], split["audioClips"]);
    assert_eq!(
        snapshot(&mut reopened)["assets"][&hash]["sampleRate"],
        48000
    );
    assert_eq!(fs::read(dir.0.join("drums.raw")).unwrap(), source);
}

#[test]
fn schema_four_migrates_to_an_empty_audio_arrangement_and_default_tempo() {
    use xyn_control::storage::RootedProjectStore;
    let dir = TestDirectory::new();
    fs::create_dir(&dir.0).unwrap();
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&dir.0).unwrap());
    let file = dir.0.join("arrangement.json");
    let path = json!({"path":"arrangement.json"});
    applied(
        invoke(&mut session, "save", "project.save", path.clone()),
        0,
    );
    let mut document: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    document["schemaVersion"] = 4.into();
    for field in [
        "tempoMap",
        "assets",
        "audioClips",
        "automationLanes",
        "scenes",
        "sceneOrder",
    ] {
        document["project"].as_object_mut().unwrap().remove(field);
    }
    fs::write(&file, serde_json::to_vec(&document).unwrap()).unwrap();
    applied(invoke(&mut session, "open", "project.open", path), 1);
    let migrated = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(migrated["assets"], json!({}));
    assert_eq!(migrated["audioClips"], json!({}));
    assert_eq!(
        migrated["tempoMap"],
        json!(xyn_protocol::TempoMap::default())
    );
    let points = json!({"points":[
        {"tick":0,"microsPerQuarter":500000,"numerator":4,"denominator":4},
        {"tick":960,"microsPerQuarter":400000,"numerator":7,"denominator":8}
    ]});
    applied(
        invoke(&mut session, "new-tempo", "tempoMap.set", points.clone()),
        2,
    );
    let edited = invoke(&mut session, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(edited["tempoMap"], points["points"]);
    assert_eq!(edited["transport"], migrated["transport"]);
    applied(
        invoke(&mut session, "undo-map", "project.undo", json!({})),
        3,
    );
    assert_eq!(
        invoke(&mut session, "get", "project.get", json!({}))
            .result
            .unwrap()["tempoMap"],
        migrated["tempoMap"]
    );
}

#[test]
fn automation_normalizes_manifest_values_and_tracks_removal_through_undo_and_reopen() {
    use xyn_control::storage::RootedProjectStore;
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    session
        .register_plugin_manifest(plugin_manifest(COMPRESSOR_MANIFEST), "1.0.0")
        .unwrap();
    let plugin = json!({"kind":"pluginParameter","trackId":DRUMS,"instanceId":SNARE,"parameterId":"threshold"});
    let gain = json!({"kind":"trackGain","trackId":DRUMS});
    let changes = vec![
        json!({"command":"track.create","args":{"trackId":DRUMS,"name":"Drums"}}),
        json!({"command":"fx.add","args":{"trackId":DRUMS,"instanceId":SNARE,"pluginId":"fixture:orbit-compressor"}}),
        json!({"command":"automation.setPoints","args":{"target":plugin,"curve":"linear",
            "points":[{"tick":0,"value":"-24dB"},{"tick":960,"value":1}]}}),
        json!({"command":"automation.setPoints","args":{"target":gain,"curve":"step",
            "points":[{"tick":10,"value":"-144dB"},{"tick":100,"value":"24dB"}]}}),
    ];
    applied(session.dispatch(transaction("add-lanes", changes)), 1);
    let lanes = |session: &mut Session<MockEngine>| {
        invoke(session, "get", "project.get", json!({}))
            .result
            .unwrap()["automationLanes"]
            .clone()
    };
    let before = lanes(&mut session);
    let key = format!("fx:{SNARE}:threshold");
    assert_eq!(before[&key]["points"][0]["value"], 0.5);
    assert_eq!(before[format!("gain:{DRUMS}")]["points"][1]["value"], 1.0);
    failed(
        invoke(
            &mut session,
            "bad-unit",
            "automation.setPoints",
            json!({
                "target":plugin,"curve":"linear","points":[{"tick":0,"value":"1kHz"}]
            }),
        ),
        ErrorCode::InvalidArgument,
        1,
    );
    applied(
        invoke(
            &mut session,
            "remove-effect",
            "fx.remove",
            json!({"trackId":DRUMS,"instanceId":SNARE}),
        ),
        2,
    );
    assert!(lanes(&mut session).get(&key).is_none());
    applied(
        invoke(&mut session, "restore-effect", "project.undo", json!({})),
        3,
    );
    assert_eq!(lanes(&mut session), before);
    applied(
        invoke(
            &mut session,
            "clear",
            "automation.clear",
            json!({"target":gain}),
        ),
        4,
    );
    assert_eq!(lanes(&mut session).as_object().unwrap().len(), 1);
    applied(
        invoke(&mut session, "restore-gain", "project.undo", json!({})),
        5,
    );
    let file = json!({"path":"automation.json"});
    applied(
        invoke(&mut session, "save", "project.save", file.clone()),
        5,
    );
    drop(session);
    let mut reopened = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    applied(invoke(&mut reopened, "reopen", "project.open", file), 5);
    assert_eq!(lanes(&mut reopened), before);
}

#[test]
fn schema_five_checkpoint_migrates_with_no_automation_lanes() {
    use xyn_control::storage::RootedProjectStore;
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    let file = json!({"path":"legacy.json"});
    applied(
        invoke(&mut session, "save", "project.save", file.clone()),
        0,
    );
    let on_disk = directory.0.join("legacy.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&on_disk).unwrap()).unwrap();
    doc["schemaVersion"] = 5.into();
    for field in ["automationLanes", "scenes", "sceneOrder"] {
        doc["project"].as_object_mut().unwrap().remove(field);
    }
    fs::write(&on_disk, serde_json::to_vec(&doc).unwrap()).unwrap();
    applied(invoke(&mut session, "open", "project.open", file), 1);
    assert_eq!(
        invoke(&mut session, "get", "project.get", json!({}))
            .result
            .unwrap()["automationLanes"],
        json!({})
    );
}

#[test]
fn near_limit_legacy_checkpoint_opens_and_model_and_latency_can_be_read() {
    use xyn_control::storage::RootedProjectStore;
    let folder = TestDirectory::new();
    fs::create_dir(&folder.0).unwrap();
    let uuid = |n: usize| format!("00000000-0000-4000-8000-{n:012}");
    let mut tracks = serde_json::Map::new();
    for i in 0..64 {
        let chain: Vec<_> = (0..16).map(|index| uuid(1000 + i * 16 + index)).collect();
        let effects: serde_json::Map<_, _> = chain
            .iter()
            .map(|id| {
                (
                    id.clone(),
                    json!({"pluginId":"fixture","bypass":false,"parameters":{}}),
                )
            })
            .collect();
        tracks.insert(uuid(i + 1), json!({"name":"Legacy","armed":false,"gainDb":0.0,"effects":effects,"effectChain":chain}));
    }
    let mut legacy =
        json!({"schemaVersion":2,"project":{"tracks":tracks,"routes":{},"patterns":{},"clips":{}}});
    let target = MAX_MESSAGE_BYTES - 4096 - 128;
    let mut bytes = serde_json::to_vec(&legacy).unwrap().len();
    let tracks = legacy["project"]["tracks"].as_object_mut().unwrap();
    'filling: for track in tracks.values_mut() {
        for effect in track["effects"].as_object_mut().unwrap().values_mut() {
            let params = effect["parameters"].as_object_mut().unwrap();
            for i in 0..3 {
                let key = format!("{i}{}", "🎛".repeat(124));
                let growth = serde_json::to_vec(&json!({(&key):0.5})).unwrap().len() - 2
                    + usize::from(!params.is_empty());
                if bytes + growth > target {
                    break 'filling;
                }
                params.insert(key, 0.5.into());
                bytes += growth;
            }
        }
    }
    let bytes = serde_json::to_vec(&legacy).unwrap();
    assert!(bytes.len() <= target && bytes.len() > target - 600);
    fs::write(folder.0.join("legacy.json"), bytes).unwrap();
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&folder.0).unwrap());
    applied(
        invoke(
            &mut session,
            "large-open",
            "project.open",
            json!({"path":"legacy.json"}),
        ),
        1,
    );
    let snapshot = paged_model(&mut session);
    assert_eq!(snapshot["tracks"].as_object().unwrap().len(), 65);
    assert!(snapshot.get("mixerLatency").is_none());
    let latency = invoke(&mut session, "latency", "mixer.latency", json!({}));
    assert!(serde_json::to_vec(&latency).unwrap().len() < MAX_MESSAGE_BYTES);
    let latency = latency.result.unwrap();
    assert_eq!(
        latency["pluginLatencySamples"].as_object().unwrap().len(),
        1024
    );
    assert_eq!(latency["masterTrackId"], snapshot["masterTrackId"]);

    let mut cursor = Some(0);
    let mut encoded = String::new();
    while let Some(offset) = cursor {
        let page = session.dispatch(tool_request(
            "page".into(),
            "project.get".into(),
            json!({"cursor":offset}),
            Some(1),
        ));
        assert!(serde_json::to_vec(&page).unwrap().len() <= MAX_MESSAGE_BYTES);
        let page = page.result.unwrap();
        for chunk in page["projectChunks"].as_array().unwrap() {
            encoded.push_str(chunk.as_str().unwrap());
        }
        cursor = page["nextCursor"].as_u64();
    }
    assert_eq!(serde_json::from_str::<Value>(&encoded).unwrap(), snapshot);
}

fn large_legacy_file(folder: &std::path::Path) -> Vec<u8> {
    let mut tracks = serde_json::Map::new();
    for track in 0..64 {
        let id = format!("00000000-0000-4000-8000-{:012}", track + 1);
        let chain: Vec<_> = (0..16)
            .map(|slot| format!("00000000-0000-4000-8000-{:012}", 1000 + 16 * track + slot))
            .collect();
        let effects: serde_json::Map<_, _> = chain
            .iter()
            .map(|id| {
                (
                    id.clone(),
                    json!({"pluginId":"fixture","bypass":false,"parameters":{}}),
                )
            })
            .collect();
        tracks.insert(id, json!({"name":"Legacy","armed":false,"gainDb":0.0,"effects":effects,"effectChain":chain}));
    }
    let mut document =
        json!({"schemaVersion":2,"project":{"tracks":tracks,"routes":{},"patterns":{},"clips":{}}});
    let mut remaining = MAX_MESSAGE_BYTES - 80 - serde_json::to_vec(&document).unwrap().len();
    'tracks: for track in document["project"]["tracks"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        for effect in track["effects"].as_object_mut().unwrap().values_mut() {
            let params = effect["parameters"].as_object_mut().unwrap();
            for i in 0..4 {
                let overhead = 8 + usize::from(!params.is_empty());
                if remaining < overhead {
                    break 'tracks;
                }
                let extra = (remaining - overhead).min(496);
                let name = format!("{i}{}{}", "🎛".repeat(extra / 4), "a".repeat(extra % 4));
                let growth = serde_json::to_vec(&json!({(&name):0.5})).unwrap().len() - 2
                    + usize::from(!params.is_empty());
                if growth > remaining {
                    break 'tracks;
                }
                params.insert(name, 0.5.into());
                remaining -= growth;
            }
        }
    }
    let bytes = serde_json::to_vec(&document).unwrap();
    assert!(bytes.len() <= MAX_MESSAGE_BYTES && bytes.len() > MAX_MESSAGE_BYTES - 120);
    fs::write(folder.join("big.json"), &bytes).unwrap();
    bytes
}

fn paged_model(session: &mut Session<MockEngine>) -> Value {
    let first = invoke(session, "model", "project.get", json!({}));
    let mut page = first.result.unwrap();
    if page.get("projectChunks").is_none() {
        return page;
    }
    let mut document = String::new();
    loop {
        for chunk in page["projectChunks"].as_array().unwrap() {
            document.push_str(chunk.as_str().unwrap());
        }
        let Some(cursor) = page["nextCursor"].as_u64() else {
            return serde_json::from_str(&document).unwrap();
        };
        page = session
            .dispatch(tool_request(
                "continuation".into(),
                "project.get".into(),
                json!({"cursor":cursor}),
                Some(first.revision),
            ))
            .result
            .unwrap();
    }
}

#[test]
fn paged_legacy_project_supports_edits_transactions_and_history() {
    use xyn_control::storage::RootedProjectStore;
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    large_legacy_file(&directory.0);
    let track = "00000000-0000-4000-8000-000000000001";
    let mock = MockEngine::default();
    let restored = mock.restored.clone();
    let mut session =
        Session::new(mock).with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    applied(
        invoke(
            &mut session,
            "open",
            "project.open",
            json!({"path":"big.json"}),
        ),
        1,
    );
    assert!(serde_json::to_vec(&restored.borrow()[0]).unwrap().len() > MAX_MESSAGE_BYTES);
    applied(
        invoke(
            &mut session,
            "arm",
            "track.set",
            json!({"trackId":track,"arm":true}),
        ),
        2,
    );
    applied(
        invoke(
            &mut session,
            "gain",
            "track.set",
            json!({"trackId":track,"gainDb":-6}),
        ),
        3,
    );
    let mut transaction = tool_request(
        "mix".into(),
        "project.transaction".into(),
        json!({"commands":[
            {"command":"track.create","args":{"trackId":DRUMS,"name":"Drums"}},
            {"command":"track.set","args":{"trackId":DRUMS,"gainDb":-3}}
        ]}),
        Some(3),
    );
    transaction.transaction_id = Some("mix".into());
    applied(session.dispatch(transaction), 4);
    applied(invoke(&mut session, "undo", "project.undo", json!({})), 5);
    let undo = paged_model(&mut session);
    assert_eq!(undo["tracks"][track]["armed"], true);
    assert_eq!(undo["tracks"][track]["gainDb"], -6.0);
    assert!(undo["tracks"].get(DRUMS).is_none());
    applied(invoke(&mut session, "redo", "project.redo", json!({})), 6);
    let page = invoke(&mut session, "first-page", "project.get", json!({}));
    assert_eq!(page.revision, 6);
    assert!(page.result.unwrap()["projectChunks"].is_array());
    assert_eq!(paged_model(&mut session)["tracks"][DRUMS]["gainDb"], -3.0);

    let latency = invoke(&mut session, "latency", "mixer.latency", json!({}));
    assert!(serde_json::to_vec(&latency).unwrap().len() <= MAX_MESSAGE_BYTES);
    assert_eq!(
        latency.result.unwrap()["pluginLatencySamples"]
            .as_object()
            .unwrap()
            .len(),
        1024
    );
}

#[test]
fn large_legacy_checkpoint_saves_and_reopens_without_losing_model_data() {
    use xyn_control::storage::RootedProjectStore;
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    large_legacy_file(&directory.0);
    let new_session = || {
        Session::new(MockEngine::default())
            .with_project_store(RootedProjectStore::new(&directory.0).unwrap())
    };
    let mut session = new_session();
    applied(
        invoke(
            &mut session,
            "legacy",
            "project.open",
            json!({"path":"big.json"}),
        ),
        1,
    );
    let expected = paged_model(&mut session);
    assert_eq!(expected["tracks"].as_object().unwrap().len(), 65);
    applied(
        invoke(
            &mut session,
            "save",
            "project.save",
            json!({"path":"copy.json"}),
        ),
        1,
    );
    assert!(fs::metadata(directory.0.join("copy.json")).unwrap().len() > MAX_MESSAGE_BYTES as u64);
    drop(session);
    let mut session = new_session();
    applied(
        invoke(
            &mut session,
            "copy",
            "project.open",
            json!({"path":"copy.json"}),
        ),
        1,
    );
    let actual = paged_model(&mut session);
    for key in ["tracks", "routes", "sends"] {
        assert_eq!(actual[key], expected[key]);
    }
    fs::write(
        directory.0.join("over.json"),
        vec![b' '; xyn_control::storage::MAX_CHECKPOINT_FILE_BYTES + 1],
    )
    .unwrap();
    failed(
        invoke(
            &mut session,
            "over",
            "project.open",
            json!({"path":"over.json"}),
        ),
        ErrorCode::LoadFailed,
        1,
    );
}

#[test]
fn acknowledged_paged_undo_and_redo_survive_writable_recovery() {
    use xyn_control::storage::RootedProjectStore;
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    large_legacy_file(&directory.0);
    let track = "00000000-0000-4000-8000-000000000001";
    let journal = directory.0.join(".xyn-journals/big.json");
    let open = |session: &mut Session<MockEngine>| {
        invoke(session, "open", "project.open", json!({"path":"big.json"}))
    };
    let new_session = || {
        Session::new(MockEngine::default())
            .with_project_store(RootedProjectStore::new(&directory.0).unwrap())
    };
    let mut session = new_session();
    applied(open(&mut session), 1);
    assert!(
        invoke(&mut session, "page", "project.get", json!({}))
            .result
            .unwrap()["projectChunks"]
            .is_array()
    );
    applied(
        invoke(
            &mut session,
            "drop",
            "track.remove",
            json!({"trackId":track}),
        ),
        2,
    );
    applied(invoke(&mut session, "undo", "project.undo", json!({})), 3);
    let prefix = fs::read(&journal).unwrap();
    drop(session);
    let mut session = new_session();
    applied(open(&mut session), 3);
    assert!(paged_model(&mut session)["tracks"].get(track).is_some());
    assert_eq!(fs::read(&journal).unwrap(), prefix);
    applied(
        invoke(
            &mut session,
            "drop-2",
            "track.remove",
            json!({"trackId":track}),
        ),
        4,
    );
    applied(invoke(&mut session, "undo-2", "project.undo", json!({})), 5);
    applied(invoke(&mut session, "redo-2", "project.redo", json!({})), 6);
    applied(
        invoke(
            &mut session,
            "edit",
            "track.set",
            json!({"trackId":"00000000-0000-4000-8000-000000000002","gainDb":-10}),
        ),
        7,
    );
    let full = fs::read(&journal).unwrap();
    drop(session);
    let mut session = new_session();
    applied(open(&mut session), 7);
    let model = paged_model(&mut session);
    assert!(model["tracks"].get(track).is_none());
    assert_eq!(
        model["tracks"]["00000000-0000-4000-8000-000000000002"]["gainDb"],
        -10.0
    );
    assert_eq!(fs::read(&journal).unwrap(), full);
}

#[test]
fn malformed_checkpoint_shapes_preserve_active_history_and_engine() {
    use xyn_control::storage::RootedProjectStore;
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    let mock = MockEngine::default();
    let restores = mock.restored.clone();
    let mut session =
        Session::new(mock).with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    applied(
        invoke(
            &mut session,
            "seed",
            "track.create",
            json!({"trackId":DRUMS,"name":"Drums"}),
        ),
        1,
    );
    applied(
        invoke(
            &mut session,
            "save",
            "project.save",
            json!({"path":"good.json"}),
        ),
        1,
    );
    let before = paged_model(&mut session);
    let current: Value =
        serde_json::from_slice(&fs::read(directory.0.join("good.json")).unwrap()).unwrap();
    let array: Vec<_> = [
        "tracks",
        "patterns",
        "clips",
        "routes",
        "sends",
        "assets",
        "audioClips",
        "tempoMap",
        "automationLanes",
    ]
    .into_iter()
    .filter_map(|key| current["project"].get(key).cloned())
    .collect();
    let version = &current["schemaVersion"];
    let original = serde_json::to_string(&current).unwrap();
    let duplicate = original.replacen(
        "\"tracks\":{",
        &format!(
            "\"tracks\":{{\"{DRUMS}\":{},",
            current["project"]["tracks"][DRUMS]
        ),
        1,
    );
    for (case, content) in [
        (
            "old-array",
            r#"{"schemaVersion":1,"project":[{},{}]}"#.into(),
        ),
        (
            "new-array",
            json!({"schemaVersion":version,"revision":1,"project":array}).to_string(),
        ),
        ("duplicate", duplicate),
    ] {
        fs::write(directory.0.join("bad.json"), content).unwrap();
        failed(
            invoke(
                &mut session,
                case,
                "project.open",
                json!({"path":"bad.json"}),
            ),
            ErrorCode::LoadFailed,
            1,
        );
        assert_eq!(paged_model(&mut session), before);
        assert!(restores.borrow().is_empty());
    }
}

#[test]
fn save_refuses_audio_and_unrelated_files_but_replaces_checkpoints() {
    use xyn_control::storage::RootedProjectStore;
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    fs::write(directory.0.join("asset.raw"), b"abc").unwrap();
    fs::write(directory.0.join("notes.txt"), b"keep these notes").unwrap();
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    applied(
        invoke(
            &mut session,
            "register",
            "asset.register",
            json!({
                "sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
                "path":"asset.raw","sampleRate":48000,"frames":1
            }),
        ),
        1,
    );
    for (path, original) in [
        ("asset.raw", b"abc".as_slice()),
        ("notes.txt", b"keep these notes".as_slice()),
    ] {
        let reply = invoke(&mut session, path, "project.save", json!({"path":path}));
        assert_eq!(reply.status, Status::Failed, "{reply:?}");
        assert_eq!(reply.error.unwrap().code, ErrorCode::PermissionDenied);
        assert_eq!(fs::read(directory.0.join(path)).unwrap(), original);
    }
    applied(
        invoke(
            &mut session,
            "first",
            "project.save",
            json!({"path":"mix.json"}),
        ),
        1,
    );
    applied(
        invoke(
            &mut session,
            "track",
            "track.create",
            json!({"trackId":DRUMS,"name":"Drums"}),
        ),
        2,
    );
    applied(
        invoke(
            &mut session,
            "second",
            "project.save",
            json!({"path":"mix.json"}),
        ),
        2,
    );
    let saved: Value =
        serde_json::from_slice(&fs::read(directory.0.join("mix.json")).unwrap()).unwrap();
    assert_eq!(saved["revision"], 2);
    assert_eq!(saved["project"]["tracks"][DRUMS]["name"], "Drums");
}

#[test]
fn save_replaces_schema_four_checkpoint_that_outgrows_the_model_limit() {
    use xyn_control::storage::{MAX_CHECKPOINT_BYTES, RootedProjectStore};
    let folder = TestDirectory::new();
    fs::create_dir(&folder.0).unwrap();
    let file = folder.0.join("old.json");
    let mut old: Value =
        serde_json::from_slice(&heavy_schema_two_checkpoint(MAX_CHECKPOINT_BYTES - 2048)).unwrap();
    let master = master_only();
    let tracks = old["project"]["tracks"].as_object_mut().unwrap();
    for track in tracks.values_mut() {
        track["kind"] = "audio".into();
    }
    tracks.extend(master.as_object().unwrap().clone());
    old["project"]["sends"] = json!({});
    old["schemaVersion"] = 4.into();
    old["revision"] = 0.into();
    let mut padding = MAX_CHECKPOINT_BYTES - serde_json::to_vec(&old).unwrap().len();
    for track in old["project"]["tracks"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .filter(|track| track["kind"] == "audio")
    {
        let name = track["name"].as_str().unwrap();
        let amount = (128 - name.len()).min(padding);
        track["name"] = format!("{name}{}", "x".repeat(amount)).into();
        padding -= amount;
        if padding == 0 {
            break;
        }
    }
    let data = serde_json::to_vec(&old).unwrap();
    assert_eq!(data.len(), MAX_CHECKPOINT_BYTES);
    fs::write(&file, &data).unwrap();

    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&folder.0).unwrap());
    let open = invoke(
        &mut session,
        "open",
        "project.open",
        json!({"path":"old.json","readOnly":true}),
    );
    assert!(
        open.error
            .as_ref()
            .is_some_and(|err| err.message.contains("migrated project")),
        "{open:?}"
    );
    failed(open, ErrorCode::ResourceLimit, 0);
    assert_eq!(fs::read(&file).unwrap(), data);
    applied(
        invoke(
            &mut session,
            "save",
            "project.save",
            json!({"path":"old.json"}),
        ),
        0,
    );
    assert!(fs::metadata(&file).unwrap().len() < 1024);
    applied(
        invoke(
            &mut session,
            "reopen",
            "project.open",
            json!({"path":"old.json"}),
        ),
        1,
    );
    assert_eq!(paged_model(&mut session)["tracks"], track_readback(master));
}

fn replay_near_old_snapshot_limit(schema: u64, gains: &[i32]) {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    use xyn_control::storage::RootedProjectStore;
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = u32::MAX;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
            }
        }
        !crc
    }

    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    let mut doc: Value = serde_json::from_slice(&large_legacy_file(&directory.0)).unwrap();
    doc["schemaVersion"] = schema.into();
    doc["revision"] = 10.into();
    doc["project"]["sends"] = json!({});
    let master = "00000000-0000-0000-0000-000000000000";
    let track = "00000000-0000-4000-8000-000000000001";
    for value in doc["project"]["tracks"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        value["kind"] = "audio".into();
    }
    doc["project"]["tracks"][master] = master_only()[master].clone();
    if schema == 5 {
        doc["project"]["assets"] = json!({});
        doc["project"]["audioClips"] = json!({});
        doc["project"]["tempoMap"] = json!(xyn_protocol::TempoMap::default());
    }
    let target = MAX_MESSAGE_BYTES - 1536 - 6;
    loop {
        let size = serde_json::to_vec(&doc["project"]).unwrap().len();
        if size <= target {
            let gap = target - size;
            let alternate = "00000000-0000-4000-8000-000000000002";
            let pad = |bytes| format!("Legacy{}{}", "🎛".repeat(bytes / 4), "a".repeat(bytes % 4));
            doc["project"]["tracks"][track]["name"] = pad(gap.min(400)).into();
            doc["project"]["tracks"][alternate]["name"] = pad(gap.saturating_sub(400)).into();
            break;
        }
        let effects = doc["project"]["tracks"][track]["effects"]
            .as_object_mut()
            .unwrap();
        let params = effects
            .values_mut()
            .find_map(|effect| {
                effect["parameters"]
                    .as_object_mut()
                    .filter(|params| !params.is_empty())
            })
            .unwrap();
        let key = params.keys().next().unwrap().clone();
        params.remove(&key).unwrap();
    }
    assert_eq!(serde_json::to_vec(&doc["project"]).unwrap().len(), target);
    let file = serde_json::to_vec(&doc).unwrap();
    fs::write(directory.0.join("big.json"), &file).unwrap();
    let sidecars = directory.0.join(".xyn-journals");
    fs::DirBuilder::new().mode(0o700).create(&sidecars).unwrap();
    let journal = sidecars.join("big.json");
    let mut data = Vec::new();
    // These durable records fit the snapshot budget before the next schema added fields.
    for (index, gain) in gains.iter().enumerate() {
        let record = serde_json::to_string(&json!({
            "checkpoint":{"revision":10,"checksum":crc32(&file)},
            "previousRevision":10+index,"revision":11+index,
            "edit":{"kind":"commands","commands":[{"command":"track.set","args":{"trackId":track,"gainDb":gain}}]}
        })).unwrap();
        writeln!(data, "{:08x} {record}", crc32(record.as_bytes())).unwrap();
    }
    fs::OpenOptions::new()
        .mode(0o600)
        .create_new(true)
        .write(true)
        .open(&journal)
        .unwrap()
        .write_all(&data)
        .unwrap();
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    let result = invoke(
        &mut session,
        "open",
        "project.open",
        json!({"path":"big.json"}),
    );
    assert_eq!(result.revision, 10 + gains.len() as u64, "{result:?}");
    assert_eq!(result.result.unwrap()["recoveredEdits"], gains.len());
    assert_eq!(
        paged_model(&mut session)["tracks"][track]["gainDb"],
        f64::from(*gains.last().unwrap())
    );
    assert_eq!(fs::read(journal).unwrap(), data);
}

#[test]
fn schema_four_gain_edit_survives_schema_five_growth() {
    replay_near_old_snapshot_limit(4, &[-9]);
}

#[test]
fn schema_five_acknowledged_edits_survive_schema_six_growth() {
    replay_near_old_snapshot_limit(5, &[-9, -12]);
}

#[test]
fn cloning_copies_lanes_with_independent_targets_and_skips_exclusions() {
    let mut session = Session::new(MockEngine::default());
    let gain = |track| json!({"kind":"trackGain","trackId":track});
    let param = |track, instance| json!({"kind":"pluginParameter","trackId":track,"instanceId":instance,"parameterId":"threshold"});
    let points = |target, value| json!({"target":target,"curve":"linear","points":[{"tick":0,"value":0.0},{"tick":960,"value":value}]});
    let edits = [
        ("track.create", json!({"trackId":DRUMS,"name":"Drums"})),
        (
            "fx.add",
            json!({"trackId":DRUMS,"instanceId":SNARE,"pluginId":"fixture"}),
        ),
        (
            "fx.add",
            json!({"trackId":DRUMS,"instanceId":ROUTE_C,"pluginId":"excluded"}),
        ),
        ("automation.setPoints", points(gain(DRUMS), 0.75)),
        ("automation.setPoints", points(param(DRUMS, SNARE), 0.5)),
        ("automation.setPoints", points(param(DRUMS, ROUTE_C), 1.0)),
    ];
    for (i, (route, args)) in edits.into_iter().enumerate() {
        applied(
            invoke(&mut session, &format!("setup-{i}"), route, args),
            i as u64 + 1,
        );
    }
    let before = paged_model(&mut session)["automationLanes"].clone();
    applied(
        invoke(
            &mut session,
            "clone",
            "track.clone",
            json!({
                "sourceTrackId":DRUMS,"newTrackId":BASS,"instanceIds":{(SNARE):BASS_FX},"exceptInstanceIds":[ROUTE_C]
            }),
        ),
        7,
    );
    let cloned = paged_model(&mut session)["automationLanes"].clone();
    let clone_gain = format!("gain:{BASS}");
    let clone_param = format!("fx:{BASS_FX}:threshold");
    assert_eq!(cloned.as_object().unwrap().len(), 5);
    assert_eq!(cloned[&clone_gain]["target"], gain(BASS));
    assert_eq!(cloned[&clone_param]["target"], param(BASS, BASS_FX));
    assert_eq!(
        cloned[&clone_param]["points"],
        before[format!("fx:{SNARE}:threshold")]["points"]
    );
    applied(
        invoke(
            &mut session,
            "independent",
            "automation.setPoints",
            points(gain(BASS), 0.2),
        ),
        8,
    );
    assert_eq!(
        paged_model(&mut session)["automationLanes"][format!("gain:{DRUMS}")],
        before[format!("gain:{DRUMS}")]
    );
    applied(
        invoke(&mut session, "undo-edit", "project.undo", json!({})),
        9,
    );
    applied(
        invoke(&mut session, "undo-clone", "project.undo", json!({})),
        10,
    );
    assert_eq!(paged_model(&mut session)["automationLanes"], before);
}

#[test]
fn duplicate_v1_tracks_field_does_not_restore_or_clear_history() {
    use xyn_control::storage::RootedProjectStore;

    let root = TestDirectory::new();
    fs::create_dir(&root.0).unwrap();
    let file = root.0.join("duplicate.json");
    fs::write(
        &file,
        format!(
            r#"{{"schemaVersion":1,"project":{{"tracks":{{"{DRUMS}":{{"name":"Kick","armed":false,"gainDb":0,"effects":{{}},"effectChain":[]}}}},"tracks":{{}},"routes":{{}}}}}}"#
        ),
    )
    .unwrap();
    let mock = MockEngine::default();
    let restored = mock.restored.clone();
    let mut session =
        Session::new(mock).with_project_store(RootedProjectStore::new(&root.0).unwrap());
    for (id, track) in [("drums", DRUMS), ("bass", BASS)] {
        invoke(
            &mut session,
            id,
            "track.create",
            json!({"trackId":track,"name":id}),
        );
    }
    applied(invoke(&mut session, "undo", "project.undo", json!({})), 3);
    let before = invoke(&mut session, "get", "project.get", json!({}));
    assert_eq!(before.result.as_ref().unwrap()["undoDepth"], 1);
    assert_eq!(before.result.as_ref().unwrap()["redoDepth"], 1);
    let restore_count = restored.borrow().len();

    failed(
        invoke(
            &mut session,
            "open",
            "project.open",
            json!({"path":"duplicate.json"}),
        ),
        ErrorCode::LoadFailed,
        before.revision,
    );
    assert_eq!(restored.borrow().len(), restore_count);
    assert_eq!(
        invoke(&mut session, "get", "project.get", json!({})),
        before
    );
}

#[test]
fn positional_checkpoints_cannot_replace_live_projects() {
    use xyn_control::storage::RootedProjectStore;
    let root = TestDirectory::new();
    fs::create_dir(&root.0).unwrap();
    let mock = MockEngine::default();
    let restored = mock.restored.clone();
    let mut session =
        Session::new(mock).with_project_store(RootedProjectStore::new(&root.0).unwrap());
    applied(
        invoke(
            &mut session,
            "track",
            "track.create",
            json!({"trackId":DRUMS,"name":"Kick"}),
        ),
        1,
    );
    let before = invoke(&mut session, "get", "project.get", json!({}));
    for (version, project) in [(1, json!([{}, {}])), (2, json!([{}, {}, {}, {}]))] {
        fs::write(
            root.0.join("array.json"),
            json!({"schemaVersion":version,"project":project}).to_string(),
        )
        .unwrap();
        failed(
            invoke(
                &mut session,
                &format!("open-{version}"),
                "project.open",
                json!({"path":"array.json"}),
            ),
            ErrorCode::LoadFailed,
            1,
        );
        assert_eq!(
            invoke(&mut session, "get", "project.get", json!({})),
            before
        );
        assert!(restored.borrow().is_empty());
    }
}

fn heavy_schema_two_checkpoint(bytes: usize) -> Vec<u8> {
    let id = |n: usize| format!("00000000-0000-4000-8000-{n:012}");
    let heavy = id(1);
    let mut tracks = serde_json::Map::new();
    for n in 1..=64 {
        tracks.insert(
            id(n),
            json!({"name":"Legacy","armed":false,"gainDb":0.0,"effects":{},"effectChain":[]}),
        );
    }
    let chain: Vec<_> = (0..32).map(|slot| id(1000 + slot)).collect();
    let effects: serde_json::Map<_, _> = chain
        .iter()
        .map(|id| {
            (
                id.clone(),
                json!({"pluginId":"fixture","bypass":false,"parameters":{}}),
            )
        })
        .collect();
    tracks.get_mut(&heavy).unwrap()["effects"] = Value::Object(effects);
    tracks.get_mut(&heavy).unwrap()["effectChain"] = json!(chain);
    let mut checkpoint =
        json!({"schemaVersion":2,"project":{"tracks":tracks,"routes":{},"patterns":{},"clips":{}}});
    let mut remaining = bytes - serde_json::to_vec(&checkpoint).unwrap().len();
    'fill: for effect in checkpoint["project"]["tracks"][&heavy]["effects"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        let params = effect["parameters"].as_object_mut().unwrap();
        for n in 0..128 {
            let punctuation = 6 + usize::from(!params.is_empty());
            if remaining < punctuation + 3 {
                break 'fill;
            }
            let width = (remaining - punctuation - 3).min(500);
            let name = format!("{n:03}{}{}", "🎛".repeat(width / 4), "x".repeat(width % 4));
            params.insert(name, 0.5.into());
            remaining -= punctuation + width + 3;
        }
    }
    // A parameter needs at least nine bytes. Put any smaller remainder in a label.
    checkpoint["project"]["tracks"][heavy]["name"] =
        format!("Legacy{}", "x".repeat(remaining)).into();
    let encoded = serde_json::to_vec(&checkpoint).unwrap();
    assert_eq!(encoded.len(), bytes);
    encoded
}

#[test]
fn migrated_model_over_history_budget_is_rejected_without_touching_the_project() {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    use xyn_control::storage::{MAX_CHECKPOINT_BYTES, RootedProjectStore};
    let folder = TestDirectory::new();
    fs::create_dir(&folder.0).unwrap();
    let file = folder.0.join("too-big.json");
    let data = heavy_schema_two_checkpoint(MAX_CHECKPOINT_BYTES - 200);
    fs::write(&file, &data).unwrap();
    let sidecars = folder.0.join(".xyn-journals");
    fs::DirBuilder::new().mode(0o700).create(&sidecars).unwrap();
    let journal = sidecars.join("too-big.json");
    let tail = b"recoverable original bytes";
    fs::OpenOptions::new()
        .mode(0o600)
        .create_new(true)
        .write(true)
        .open(&journal)
        .unwrap()
        .write_all(tail)
        .unwrap();
    let mock = MockEngine::default();
    let restored = mock.restored.clone();
    let mut session =
        Session::new(mock).with_project_store(RootedProjectStore::new(&folder.0).unwrap());
    applied(
        invoke(
            &mut session,
            "active",
            "track.create",
            json!({"trackId":DRUMS,"name":"Current"}),
        ),
        1,
    );
    let before = paged_model(&mut session);
    for read_only in [true, false] {
        let open = invoke(
            &mut session,
            &format!("open-{read_only}"),
            "project.open",
            json!({"path":"too-big.json","readOnly":read_only}),
        );
        assert!(
            open.error
                .as_ref()
                .is_some_and(|e| e.message.contains("migrated project")),
            "{open:?}"
        );
        failed(open, ErrorCode::ResourceLimit, 1);
        assert_eq!(paged_model(&mut session), before);
        assert_eq!(fs::read(&file).unwrap(), data);
        assert_eq!(fs::read(&journal).unwrap(), tail);
        assert!(restored.borrow().is_empty());
    }
}

fn write_checkpoint_at_model_limit(folder: &std::path::Path) {
    use xyn_control::storage::{MAX_CHECKPOINT_BYTES, RootedProjectStore};
    let trial_size = MAX_CHECKPOINT_BYTES - 2048;
    fs::write(
        folder.join("trial.json"),
        heavy_schema_two_checkpoint(trial_size),
    )
    .unwrap();
    let mock = MockEngine::default();
    let restored = mock.restored.clone();
    let mut trial = Session::new(mock).with_project_store(RootedProjectStore::new(folder).unwrap());
    applied(
        invoke(
            &mut trial,
            "trial",
            "project.open",
            json!({"path":"trial.json","readOnly":true}),
        ),
        1,
    );
    let migrated_size = serde_json::to_vec(&restored.borrow()[0]).unwrap().len();
    drop(trial);
    // Measure the real migration overhead so the fixture hits the same bound on
    // branches with extra schema fields.
    fs::write(
        folder.join("fits.json"),
        heavy_schema_two_checkpoint(trial_size + MAX_CHECKPOINT_BYTES - migrated_size),
    )
    .unwrap();
}

#[test]
fn migrated_model_at_the_budget_can_shrink_restore_and_save() {
    use xyn_control::storage::{MAX_CHECKPOINT_BYTES, RootedProjectStore};
    let folder = TestDirectory::new();
    fs::create_dir(&folder.0).unwrap();
    write_checkpoint_at_model_limit(&folder.0);
    let store = || RootedProjectStore::new(&folder.0).unwrap();
    let track = "00000000-0000-4000-8000-000000000001";
    let open = |session: &mut Session<MockEngine>| {
        invoke(session, "open", "project.open", json!({"path":"fits.json"}))
    };
    let mock = MockEngine::default();
    let edits = mock.applied.clone();
    let restores = mock.restored.clone();
    let mut session = Session::new(mock).with_project_store(store());
    applied(open(&mut session), 1);
    assert_eq!(
        serde_json::to_vec(&restores.borrow()[0]).unwrap().len(),
        MAX_CHECKPOINT_BYTES
    );
    for (armed, revision) in [(true, 2), (false, 3)] {
        applied(
            invoke(
                &mut session,
                &format!("arm-{armed}"),
                "track.set",
                json!({"trackId":track,"arm":armed}),
            ),
            revision,
        );
    }
    let journal = folder.0.join(".xyn-journals/fits.json");
    let before = paged_model(&mut session);
    let bytes = fs::read(&journal).unwrap();
    let args = json!({"trackId":DRUMS,"name":"Another track"});
    failed(
        invoke(&mut session, "grow", "track.create", args.clone()),
        ErrorCode::ResourceLimit,
        3,
    );
    let mut transaction = tool_request(
        "grow-batch".into(),
        "project.transaction".into(),
        json!({"commands":[{"command":"track.create","args":args}]}),
        Some(3),
    );
    transaction.transaction_id = Some("grow".into());
    let mut preview = transaction.clone();
    preview.command = "project.preview".into();
    let preview = session.dispatch(preview);
    assert_eq!(preview.revision, 3);
    let forecast = preview.result.unwrap();
    assert_eq!(forecast["wouldApply"], false);
    let refused = session.dispatch(transaction);
    assert_eq!(forecast["error"], json!(refused.error));
    failed(refused, ErrorCode::ResourceLimit, 3);
    assert_eq!(paged_model(&mut session), before);
    assert_eq!(fs::read(&journal).unwrap(), bytes);
    assert_eq!(edits.borrow().len(), 2);
    assert_eq!(restores.borrow().len(), 1);

    applied(
        invoke(
            &mut session,
            "remove",
            "track.remove",
            json!({"trackId":track}),
        ),
        4,
    );
    assert!(paged_model(&mut session)["tracks"].get(track).is_none());
    applied(invoke(&mut session, "undo", "project.undo", json!({})), 5);
    assert_eq!(paged_model(&mut session)["tracks"], before["tracks"]);
    drop(session);
    let mut session = Session::new(MockEngine::default()).with_project_store(store());
    applied(open(&mut session), 5);
    let expected = paged_model(&mut session);
    assert_eq!(expected["tracks"], before["tracks"]);

    let in_place = invoke(
        &mut session,
        "save",
        "project.save",
        json!({"path":"fits.json"}),
    );
    let at_new_path = invoke(
        &mut session,
        "copy",
        "project.save",
        json!({"path":"copy.json"}),
    );
    assert_eq!(
        in_place.status,
        Status::Applied,
        "{in_place:?}; {at_new_path:?}"
    );
    applied(at_new_path, 5);
    assert!(fs::read(&journal).unwrap().is_empty());
    drop(session);
    for path in ["fits.json", "copy.json"] {
        assert!(fs::metadata(folder.0.join(path)).unwrap().len() > MAX_CHECKPOINT_BYTES as u64);
        let mut session = Session::new(MockEngine::default()).with_project_store(store());
        applied(
            invoke(&mut session, "reopen", "project.open", json!({"path":path})),
            5,
        );
        let mut model = paged_model(&mut session);
        assert_eq!(model["projectPath"], path);
        model["projectPath"] = expected["projectPath"].clone();
        assert_eq!(model, expected);
    }
}

#[test]
fn full_journal_can_be_saved_at_the_model_limit() {
    use xyn_control::storage::RootedProjectStore;
    let folder = TestDirectory::new();
    fs::create_dir(&folder.0).unwrap();
    write_checkpoint_at_model_limit(&folder.0);
    let start = || {
        Session::new(MockEngine::default())
            .with_project_store(RootedProjectStore::new(&folder.0).unwrap())
    };
    let path = json!({"path":"fits.json"});
    let heavy = json!({"trackId":"00000000-0000-4000-8000-000000000001"});
    let mut session = start();
    applied(
        invoke(&mut session, "open", "project.open", path.clone()),
        1,
    );
    let original = paged_model(&mut session);
    applied(
        invoke(&mut session, "shrink", "track.remove", heavy.clone()),
        2,
    );
    // The repeated edits are small and share one undo record. Two undos
    // restore the original large model on the final journal slot.
    for revision in 3..=4095 {
        applied(
            invoke(
                &mut session,
                &format!("gain-{revision}"),
                "track.set",
                json!({"trackId":"00000000-0000-4000-8000-000000000002",
                       "gainDb":if revision % 2 == 0 { -6 } else { -3 },"gestureId":"fill"}),
            ),
            revision,
        );
    }
    applied(
        invoke(&mut session, "undo-gains", "project.undo", json!({})),
        4096,
    );
    applied(
        invoke(&mut session, "undo-shrink", "project.undo", json!({})),
        4097,
    );
    let journal = folder.0.join(".xyn-journals/fits.json");
    assert!(!fs::read(&journal).unwrap().is_empty());
    failed(
        invoke(&mut session, "still-full", "track.remove", heavy.clone()),
        ErrorCode::ResourceLimit,
        4097,
    );
    let before = fs::read(&journal).unwrap();
    let mut batch = tool_request(
        "batch-full".into(),
        "project.preview".into(),
        json!({"commands":[{"command":"track.remove","args":heavy}]}),
        Some(4097),
    );
    batch.transaction_id = Some("full".into());
    let forecast = session.dispatch(batch.clone()).result.unwrap();
    assert_eq!(forecast["wouldApply"], false);
    batch.command = "project.transaction".into();
    assert_eq!(forecast["error"], json!(session.dispatch(batch).error));
    assert_eq!(forecast["error"]["code"], "RESOURCE_LIMIT");
    assert_eq!(fs::read(&journal).unwrap(), before);
    applied(
        invoke(&mut session, "save", "project.save", path.clone()),
        4097,
    );
    assert!(fs::read(&journal).unwrap().is_empty());
    drop(session);

    let mut session = start();
    applied(invoke(&mut session, "reopen", "project.open", path), 4097);
    assert_eq!(paged_model(&mut session), original);
    applied(invoke(&mut session, "resume", "track.remove", heavy), 4098);
}

#[test]
fn preview_matches_generated_transactions_and_leaves_session_untouched() {
    use proptest::{
        collection::vec,
        test_runner::{Config, RngSeed, TestRunner},
    };
    use xyn_control::storage::RootedProjectStore;
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    let engine = MockEngine::default();
    let calls = engine.applied.clone();
    let restores = engine.restored.clone();
    let mut session =
        Session::new(engine).with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    applied(
        invoke(
            &mut session,
            "seed",
            "track.create",
            json!({"trackId":DRUMS,"name":"Kick"}),
        ),
        1,
    );
    applied(
        invoke(
            &mut session,
            "save",
            "project.save",
            json!({"path":"preview.json"}),
        ),
        1,
    );
    let checkpoint = directory.0.join("preview.json");
    let original_checkpoint = fs::read(&checkpoint).unwrap();
    let journal = directory.0.join(".xyn-journals/preview.json");
    applied(
        invoke(
            &mut session,
            "journal-seed",
            "track.set",
            json!({"trackId":DRUMS,"gainDb":-1}),
        ),
        2,
    );
    let mut count = 0;
    let mut runner = TestRunner::new(Config {
        cases: 24,
        rng_seed: RngSeed::Fixed(0x5859_4e23),
        failure_persistence: None,
        ..Config::default()
    });
    let state = RefCell::new((&mut session, &mut count));
    runner
        .run(&vec(-144i16..=24, 1..8), |gains| {
            let mut state = state.borrow_mut();
            let (session, count) = &mut *state;
            let before = invoke(session, "before", "project.get", json!({}));
            let old = before.result.as_ref().unwrap();
            let gain = f64::from(*gains.last().unwrap());
            let mut edit = tool_request(
                format!("generated-{count}"),
                "project.transaction".into(),
                json!({"commands":gains.iter().map(|gain|
                json!({"command":"track.set","args":{"trackId":DRUMS,"gainDb":gain}})
            ).collect::<Vec<_>>()}),
                Some(before.revision),
            );
            edit.transaction_id = Some("generated".into());
            let mut preview = edit.clone();
            preview.command = "project.preview".into();
            let existing = fs::read(&journal).unwrap();
            let call_count = calls.borrow().len();
            let reply = session.dispatch(preview);
            assert_eq!(reply.status, Status::Applied, "{reply:?}");
            assert_eq!(reply.revision, before.revision);
            let forecast = reply.result.unwrap();
            assert_eq!(forecast["wouldApply"], true);
            assert_eq!(forecast["revision"], before.revision + 1);
            let changed = if old["tracks"][DRUMS]["gainDb"] == gain {
                json!([])
            } else {
                json!([{"collection":"tracks","id":DRUMS,"fields":["gainDb"]}])
            };
            assert_eq!(forecast["diff"]["changed"], changed);
            assert_eq!(forecast["diff"]["added"], json!([]));
            assert_eq!(forecast["diff"]["removed"], json!([]));
            assert_eq!(invoke(session, "before", "project.get", json!({})), before);
            assert_eq!(fs::read(&journal).unwrap(), existing);
            assert_eq!(fs::read(&checkpoint).unwrap(), original_checkpoint);
            assert_eq!(calls.borrow().len(), call_count);
            assert!(restores.borrow().is_empty());

            applied(session.dispatch(edit), before.revision + 1);
            let after = paged_model(session);
            assert_eq!(after["tracks"][DRUMS]["gainDb"], gain);
            assert_eq!(calls.borrow().len(), call_count + gains.len());
            **count += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(count, 24);

    let mut stale = tool_request(
        "stale".into(),
        "project.preview".into(),
        json!({"commands":[{"command":"track.set","args":{"trackId":DRUMS,"gainDb":-9}}]}),
        Some(0),
    );
    stale.transaction_id = Some("stale".into());
    let reply = session.dispatch(stale.clone());
    assert_eq!(reply.result.as_ref().unwrap()["wouldApply"], false);
    stale.command = "project.transaction".into();
    let refusal = session.dispatch(stale);
    assert_eq!(reply.result.unwrap()["error"], json!(refusal.error));
}

#[test]
fn preview_without_commands_returns_a_typed_forecast() {
    let mut session = Session::new(MockEngine::default());
    let mut request = tool_request(
        "empty-preview".into(),
        "project.preview".into(),
        json!({}),
        None,
    );
    request.transaction_id = Some("preview".into());
    let reply = session.dispatch(request);
    assert_eq!(reply.status, Status::Applied);
    let forecast = reply.result.unwrap();
    assert_eq!(forecast["wouldApply"], false);
    assert_eq!(forecast["error"]["code"], "INVALID_ARGUMENT");
    assert_eq!(forecast["diff"]["total"], 0);
}

#[test]
fn preview_rejects_asset_verification_beyond_its_request_budget() {
    use sha2::{Digest, Sha256};
    use xyn_control::storage::RootedProjectStore;
    let directory = TestDirectory::new();
    fs::create_dir(&directory.0).unwrap();
    let bytes = vec![0u8; 16 * 1024 * 1024 + 1];
    fs::write(directory.0.join("large.wav"), &bytes).unwrap();
    let sha = format!("{:x}", Sha256::digest(&bytes));
    let mut session = Session::new(MockEngine::default())
        .with_project_store(RootedProjectStore::new(&directory.0).unwrap());
    let mut request = tool_request(
        "asset-preview".into(),
        "project.preview".into(),
        json!({
            "commands":[{"command":"asset.register","args":{"sha256":sha,
                "path":"large.wav","frames":1000,"sampleRate":48000}}]
        }),
        None,
    );
    request.transaction_id = Some("asset".into());
    let reply = session.dispatch(request.clone());
    let forecast = reply.result.unwrap();
    assert_eq!(forecast["wouldApply"], false, "{forecast}");
    assert_eq!(forecast["error"]["code"], "RESOURCE_LIMIT");
    assert_eq!(reply.revision, 0);
    request.command = "project.transaction".into();
    applied(session.dispatch(request), 1);
}
