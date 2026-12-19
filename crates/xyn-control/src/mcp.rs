//! MCP stdio mapping into the same versioned Unix Control API.

mod input;
mod output;

use std::io::{self, BufRead, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, ScopedJoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use xyn_protocol::{
    Capabilities, ErrorCode, MAX_MESSAGE_BYTES, ROUTES, Response, required_capability, tool_request,
};

use crate::{events::SUBSCRIBER_LIMIT_MESSAGE, unix};

const MAX_RPC_ID_BYTES: usize = 128;

const PROTOCOL_VERSION: &str = "2025-06-18";

#[derive(Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    New,
    Initializing,
    Ready,
}

struct NotificationPump<'scope> {
    cancel: UnixStream,
    stopping: Arc<AtomicBool>,
    worker: Option<ScopedJoinHandle<'scope, ()>>,
}

impl Drop for NotificationPump<'_> {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        let _ = self.cancel.shutdown(Shutdown::Both);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Run the stdio bridge with bounded stdout writes and cancellable input.
pub fn serve_stdio(socket: &Path, capabilities: &Capabilities) -> io::Result<()> {
    let (wake_input, output_closed) = UnixStream::pair()?;
    let input = io::BufReader::new(input::StdioInput::new(io::stdin().lock(), output_closed));
    let output = output::TimedOutput::new(io::stdout())?;
    serve_bridge(
        Bridge {
            socket,
            capabilities,
        },
        input,
        output::Responses::new(output, Some(wake_input)),
    )
}

/// Run a local MCP bridge. Each line takes O(bytes) input processing and at
/// most MAX_MESSAGE_BYTES + 1 bytes of framing storage. Oversized lines are
/// discarded through their delimiter to recover for the next message.
/// An in-process output sink must return or fail in bounded time. A caller
/// supplying a blocking input reader controls when its pending read returns.
pub fn serve(socket: &Path, input: impl BufRead, output: impl Write + Send) -> io::Result<()> {
    serve_scoped(socket, &Capabilities::agent(), input, output)
}

struct Bridge<'a> {
    socket: &'a Path,
    capabilities: &'a Capabilities,
}

/// Run a bridge with an explicitly chosen capability set.
pub fn serve_scoped(
    socket: &Path,
    capabilities: &Capabilities,
    input: impl BufRead,
    output: impl Write + Send,
) -> io::Result<()> {
    serve_bridge(
        Bridge {
            socket,
            capabilities,
        },
        input,
        output::Responses::new(output, None),
    )
}

fn serve_bridge(
    bridge: Bridge<'_>,
    mut input: impl BufRead,
    output: output::Responses<impl Write + Send>,
) -> io::Result<()> {
    thread::scope(|scope| {
        let mut pump = None;
        let mut phase = Phase::default();
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let mut sequence = 0u64;
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = (&mut input)
                .take(MAX_MESSAGE_BYTES as u64 + 1)
                .read_until(b'\n', &mut line)?;
            if read == 0 {
                return Ok(());
            }
            let newline = line.last() == Some(&b'\n');
            if newline {
                line.pop();
            }
            if line.len() > MAX_MESSAGE_BYTES {
                output.write(&rpc_error(
                    Value::Null,
                    -32001,
                    "MCP message exceeds size limit",
                ))?;
                if !newline {
                    input.skip_until(b'\n')?;
                }
                continue;
            }

            if let Err(limit) = xyn_protocol::check_json_limits(&line) {
                output.write(&rpc_error(Value::Null, -32001, &limit.to_string()))?;
                continue;
            }
            let mut subscription = None;
            let response = match serde_json::from_slice::<Value>(&line) {
                Ok(request) => {
                    sequence = sequence
                        .checked_add(1)
                        .ok_or_else(|| io::Error::other("MCP request sequence exhausted"))?;
                    let request_id = format!("mcp-{}-{epoch}-{sequence}", std::process::id());
                    output.require_open()?;
                    dispatch(
                        &bridge,
                        &mut phase,
                        &request,
                        request_id,
                        &mut pump,
                        &mut subscription,
                    )
                }
                Err(_) => Some(rpc_error(Value::Null, -32700, "Parse error")),
            };
            if let Some(response) = response {
                output.write(&response)?;
            }
            if let Some(mut stream) = subscription {
                let cancel = stream.cancellation()?;
                let output = &output;
                let stopping = Arc::new(AtomicBool::new(false));
                let cancelled = Arc::clone(&stopping);
                // Transfer one event at a time. Backpressure goes to the native
                // subscriber queue, never to a growing bridge buffer.
                let worker = scope.spawn(move || {
                    while !cancelled.load(Ordering::Acquire) {
                        let params = match stream.read_event() {
                            Ok(Some(event)) => json!({"level":"info", "logger":"xyn.events", "data":event}),
                            Ok(None) => break,
                            Err(err) if !cancelled.load(Ordering::Acquire) => {
                                let _ = output.write(&json!({
                                    "jsonrpc":"2.0", "method":"notifications/message",
                                    "params":{"level":"error","logger":"xyn.events",
                                              "data":{"code":"EVENT_STREAM_ERROR","message":err.to_string()}}
                                }));
                                break;
                            }
                            Err(_) => break,
                        };
                        if output.write(&json!({
                            "jsonrpc":"2.0", "method":"notifications/message", "params":params
                        })).is_err() {
                            break;
                        }
                    }
                });
                pump = Some(NotificationPump {
                    cancel,
                    stopping,
                    worker: Some(worker),
                });
            }
        }
    })
}

fn dispatch(
    bridge: &Bridge<'_>,
    phase: &mut Phase,
    request: &Value,
    request_id: String,
    pump: &mut Option<NotificationPump<'_>>,
    subscription: &mut Option<unix::EventStream>,
) -> Option<Value> {
    let id = request.get("id").cloned();
    let method = request["method"].as_str();
    if request["jsonrpc"] != "2.0"
        || method.is_none()
        || id.as_ref().is_some_and(|value| match value.as_str() {
            Some(id) => id.len() > MAX_RPC_ID_BYTES,
            None => !value.is_i64() && !value.is_u64(),
        })
    {
        return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
    }
    let method = method.expect("validated method");
    let params = &request["params"];
    if method == "notifications/initialized" && id.is_none() && *phase == Phase::Initializing {
        *phase = Phase::Ready;
    }
    let id = id?;
    let result = match method {
        "initialize" if *phase == Phase::New => {
            if params["protocolVersion"].as_str().is_none()
                || !params["clientInfo"].is_object()
                || !params["capabilities"].is_object()
            {
                return Some(rpc_error(id, -32602, "Invalid initialize parameters"));
            }
            *phase = Phase::Initializing;
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}, "logging": {}},
                "serverInfo": {"name": "xyn-control", "version": env!("CARGO_PKG_VERSION")}
            })
        }
        "ping" => json!({}),
        _ if *phase != Phase::Ready => return Some(rpc_error(id, -32002, "Server not ready")),
        "tools/list" => json!({"tools": tools(bridge.capabilities)}),
        "tools/call" => match call_tool(bridge, params, request_id, pump, subscription) {
            Some(result) => result,
            None => return Some(rpc_error(id, -32602, "Invalid tool name or arguments")),
        },
        _ => return Some(rpc_error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn call_tool(
    bridge: &Bridge<'_>,
    params: &Value,
    generated_id: String,
    pump: &mut Option<NotificationPump<'_>>,
    subscription: &mut Option<unix::EventStream>,
) -> Option<Value> {
    let name = params["name"].as_str()?;
    let route = ROUTES
        .iter()
        .find(|route| **route != "session.restrict" && tool_name(route) == name)?;
    let mut args = match params.get("arguments") {
        None => json!({}).as_object()?.clone(),
        Some(value) => value.as_object()?.clone(),
    };
    let request_id = match args.remove("requestId") {
        Some(value) => value.as_str()?.to_owned(),
        None => generated_id,
    };
    let revision = match args.remove("expectedRevision") {
        Some(value) => Some(value.as_u64()?),
        None => None,
    };
    let transaction_id = match args.remove("transactionId") {
        Some(value) => Some(value.as_str()?.to_owned()),
        None => None,
    };
    let mut request = tool_request(
        request_id,
        (*route).to_owned(),
        Value::Object(args),
        revision,
    );
    request.transaction_id = transaction_id;
    let reply = if *route == "events.subscribe" {
        replace_subscription(
            || unix::subscribe_restricted(bridge.socket, bridge.capabilities, &request),
            pump,
        )
        .map(|(response, stream)| {
            *subscription = stream;
            response
        })
    } else {
        unix::call_restricted(bridge.socket, bridge.capabilities, &request)
    };
    let (structured, failed) = match reply {
        Ok(response) => {
            let failed = response.status == xyn_protocol::Status::Failed;
            (serde_json::to_value(response).ok()?, failed)
        }
        Err(err) => (
            json!({"error": {"code": "IO_ERROR", "message": err.to_string()}}),
            true,
        ),
    };
    Some(json!({
        "content": [{"type": "text", "text": structured.to_string()}],
        "structuredContent": structured,
        "isError": failed
    }))
}

fn subscriber_limit(response: &Response) -> bool {
    response.error.as_ref().is_some_and(|err| {
        err.code == ErrorCode::ResourceLimit && err.message == SUBSCRIBER_LIMIT_MESSAGE
    })
}

/// Keep the active feed through validation. Only capacity forces an early close.
fn replace_subscription(
    subscribe: impl Fn() -> io::Result<(Response, Option<unix::EventStream>)>,
    pump: &mut Option<NotificationPump<'_>>,
) -> io::Result<(Response, Option<unix::EventStream>)> {
    let (response, stream) = subscribe()?;
    if stream.is_some() {
        drop(pump.take());
        return Ok((response, stream));
    }
    if pump.is_none() || !subscriber_limit(&response) {
        return Ok((response, stream));
    }

    drop(pump.take());
    // A disconnected native worker checks for shutdown every 100 ms.
    let until = Instant::now() + Duration::from_millis(300);
    const CLOSED: &str = "previous subscription closed to release its slot";
    loop {
        let (mut response, stream) =
            subscribe().map_err(|err| io::Error::new(err.kind(), format!("{CLOSED}: {err}")))?;
        if subscriber_limit(&response) && Instant::now() < until {
            thread::sleep(Duration::from_millis(25));
            continue;
        }
        if let Some(err) = &mut response.error {
            err.message = format!("{CLOSED}: {}", err.message);
        }
        return Ok((response, stream));
    }
}

fn tool_name(route: &str) -> String {
    format!("xyn_{}", route.replace('.', "_"))
}

fn tools(capabilities: &Capabilities) -> Vec<Value> {
    ROUTES
        .iter()
        .filter(|route| {
            **route != "session.restrict"
                && required_capability(route)
                    .is_some_and(|capability| capabilities.allows(capability))
        })
        .map(|route| tool(route))
        .collect()
}

fn tool(route: &str) -> Value {
    let action = xyn_protocol::action(route).expect("registered action");
    json!({"name": tool_name(action.id), "description": action.help, "inputSchema": action.arguments})
}

#[cfg(test)]
mod notification_tests {
    use super::*;
    use crate::{EngineControl, Session, unix::LocalListener};
    use std::{io::BufReader, time::Duration};
    use xyn_protocol::{Command, Error, Status};

    struct Engine;
    impl EngineControl for Engine {
        fn apply(&mut self, _: &Command) -> Result<(), Error> {
            Ok(())
        }
    }

    #[test]
    fn tool_listing_and_execution_enforce_each_bridge_scope() {
        use xyn_protocol::{TransportCommand, TransportState};
        struct ScopedEngine;
        impl EngineControl for ScopedEngine {
            fn apply(&mut self, _: &Command) -> Result<(), Error> {
                Ok(())
            }
            fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
                Ok(())
            }
            fn transport(&mut self, _: TransportCommand) -> Result<TransportState, Error> {
                Ok(TransportState::default())
            }
        }
        let dir = std::env::temp_dir().join(format!("xyn-mcp-scopes-{}", std::process::id()));
        let listener = LocalListener::bind(&dir).unwrap();
        let path = listener.path().to_owned();
        let projects = std::fs::canonicalize(&dir).unwrap();
        let store = crate::storage::RootedProjectStore::new(&projects).unwrap();
        let server = thread::spawn(move || {
            let mut session = Session::new(ScopedEngine).with_project_store(store);
            for _ in 0..26 {
                unix::serve_client(listener.accept().unwrap(), &mut session).unwrap();
            }
        });
        for name in ["read", "edit", "transport", "project", "default"] {
            let mut input = Vec::new();
            for message in [
                json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":PROTOCOL_VERSION,"capabilities":{},"clientInfo":{}}}),
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            ] {
                writeln!(input, "{message}").unwrap();
            }
            let mut routes = vec![
                ("read", "xyn_project_get", json!({})),
                ("read", "xyn_service_paths", json!({})),
                (
                    "edit",
                    "xyn_track_create",
                    json!({
                        "trackId": if name == "default" { "5f845e90-2f87-4832-89ca-373045cfee02" }
                                   else { "5f845e90-2f87-4832-89ca-373045cfee01" },
                        "name":"Kick"
                    }),
                ),
                ("transport", "xyn_transport_play", json!({})),
                ("project", "xyn_project_new", json!({})),
            ];
            if name == "default" {
                routes.push(("transport", "xyn_transport_record", json!({})));
            }
            for (index, (_, tool, args)) in routes.iter().enumerate() {
                writeln!(
                    input,
                    "{}",
                    json!({"jsonrpc":"2.0","id":index+2,
                    "method":"tools/call","params":{"name":tool,"arguments":args}})
                )
                .unwrap();
            }
            let mut output = Vec::new();
            if name == "default" {
                serve(&path, input.as_slice(), &mut output).unwrap();
            } else {
                serve_scoped(&path, &name.parse().unwrap(), input.as_slice(), &mut output).unwrap();
            }
            let replies: Vec<Value> = String::from_utf8(output)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let listed = replies[1]["result"]["tools"].as_array().unwrap();
            assert_eq!(
                listed
                    .iter()
                    .any(|tool| tool["name"] == "xyn_project_preview"),
                matches!(name, "read" | "default")
            );
            assert!(
                listed
                    .iter()
                    .all(|tool| tool["name"] != "xyn_session_restrict")
            );
            for (index, (capability, name_on_wire, _)) in routes.iter().enumerate() {
                let allowed = *capability == name
                    || (name == "default" && matches!(*capability, "read" | "edit"));
                assert_eq!(
                    listed.iter().any(|tool| tool["name"] == *name_on_wire),
                    allowed
                );
                let result = &replies[index + 2]["result"];
                assert_eq!(result["isError"], !allowed, "{result:?}");
                if !allowed {
                    assert_eq!(
                        result["structuredContent"]["error"]["code"],
                        "PERMISSION_DENIED"
                    );
                    assert_eq!(
                        result["structuredContent"]["error"]["message"],
                        format!("missing capability: {capability}")
                    );
                } else if *name_on_wire == "xyn_service_paths" {
                    assert_eq!(
                        result["structuredContent"]["result"]["sampleImportDir"],
                        json!(projects.join("Samples"))
                    );
                }
            }
        }
        server.join().unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    fn read(input: &mut impl BufRead) -> Value {
        let mut line = String::new();
        input.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    #[test]
    fn note_tool_schemas_include_conditional_arguments() {
        let range = &tool("pattern.notesInRange")["inputSchema"];
        assert_eq!(
            range["dependentRequired"]["cursor"],
            json!(["expectedRevision"])
        );
        let duplicate = &tool("pattern.duplicate")["inputSchema"];
        assert_eq!(
            duplicate["if"]["properties"]["mode"]["const"],
            "independent"
        );
        assert_eq!(duplicate["then"]["required"], json!(["newPatternId"]));
        assert_eq!(
            duplicate["else"]["not"]["required"],
            json!(["newPatternId"])
        );
    }

    #[test]
    fn reports_a_native_event_read_failure() {
        let dir = std::env::temp_dir().join(format!("xyn-mcp-read-error-{}", std::process::id()));
        let listener = LocalListener::bind(&dir).unwrap();
        let path = listener.path().to_owned();
        let (mut client, bridge) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut replies = BufReader::new(client.try_clone().unwrap());
        thread::scope(|scope| {
            scope.spawn(|| {
                serve(&path, BufReader::new(bridge.try_clone().unwrap()), bridge).unwrap()
            });
            scope.spawn(|| {
                let mut stream = listener.accept().unwrap();
                for (id, result) in [
                    ("session-scope", json!({"capabilities":["read","edit"]})),
                    ("sub", json!({"sequence":0})),
                ] {
                    let mut header = [0; 4];
                    stream.read_exact(&mut header).unwrap();
                    let mut body = vec![0; u32::from_be_bytes(header) as usize];
                    stream.read_exact(&mut body).unwrap();
                    let response =
                        json!({"requestId":id,"status":"applied","revision":0,"result":result})
                            .to_string();
                    stream
                        .write_all(&(response.len() as u32).to_be_bytes())
                        .unwrap();
                    stream.write_all(response.as_bytes()).unwrap();
                }
                stream.write_all(&1u32.to_be_bytes()).unwrap();
                stream.write_all(b"x").unwrap();
            });
            start_subscription(&mut client, &mut replies);
            let mut line = String::new();
            let result = replies.read_line(&mut line);
            client.shutdown(Shutdown::Both).unwrap();
            result.unwrap();
            let notice: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(notice["method"], "notifications/message");
            assert_eq!(notice["params"]["level"], "error");
            assert_eq!(notice["params"]["data"]["code"], "EVENT_STREAM_ERROR");
        });
        drop(listener);
        std::fs::remove_dir(dir).unwrap();
    }

    fn start_subscription(client: &mut UnixStream, replies: &mut impl BufRead) {
        for message in [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":PROTOCOL_VERSION,"capabilities":{},"clientInfo":{}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"xyn_events_subscribe"}}),
        ] {
            writeln!(client, "{message}").unwrap();
        }
        assert_eq!(read(replies)["id"], 1);
        let reply = read(replies);
        assert_eq!(reply["id"], 2);
        assert_eq!(reply["result"]["isError"], false, "{reply}");
    }

    #[test]
    fn replaces_its_subscription_at_the_native_limit() {
        let dir = std::env::temp_dir().join(format!("xyn-mcp-replace-{}", std::process::id()));
        let listener = LocalListener::bind(&dir).unwrap();
        let path = listener.path().to_owned();
        let (mut client, bridge) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut replies = BufReader::new(client.try_clone().unwrap());
        thread::scope(|scope| {
            let (done, stopped) = std::sync::mpsc::channel();
            scope.spawn(|| {
                serve(&path, BufReader::new(bridge.try_clone().unwrap()), bridge).unwrap()
            });
            scope.spawn(move || {
                let mut session = Session::new(Engine);
                while let Ok(stream) = listener.accept() {
                    if stopped.try_recv().is_ok() {
                        break;
                    }
                    unix::serve_client(stream, &mut session).unwrap();
                }
            });
            let _readers: Vec<_> = (0..15)
                .map(|n| {
                    let (reply, reader) = unix::subscribe(
                        &path,
                        &tool_request(
                            format!("limit-{n}"),
                            "events.subscribe".into(),
                            json!({}),
                            None,
                        ),
                    )
                    .unwrap();
                    assert_eq!(reply.status, Status::Applied);
                    reader.unwrap()
                })
                .collect();
            start_subscription(&mut client, &mut replies);
            writeln!(client, "{}", json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"xyn_events_subscribe","arguments":{"kinds":["history"]}}})).unwrap();
            let reply = read(&mut replies);
            client.shutdown(Shutdown::Both).unwrap();
            done.send(()).unwrap();
            drop(UnixStream::connect(&path).unwrap());
            assert_eq!(reply["id"], 3);
            assert_eq!(reply["result"]["isError"], false, "{reply}");
        });
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn rejected_replacement_preserves_the_original_filtered_native_events() {
        let dir = std::env::temp_dir().join(format!("xyn-mcp-events-{}", std::process::id()));
        let listener = LocalListener::bind(&dir).unwrap();
        let path = listener.path().to_owned();
        let (mut client, bridge) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut replies = BufReader::new(client.try_clone().unwrap());
        thread::scope(|scope| {
            let bridge_path = path.clone();
            scope.spawn(move || {
                let input = BufReader::new(bridge.try_clone().unwrap());
                serve(&bridge_path, input, bridge).unwrap();
            });
            scope.spawn(move || {
                let mut session = Session::new(Engine);
                for _ in 0..4 {
                    unix::serve_client(listener.accept().unwrap(), &mut session).unwrap();
                }
                // Keep the workers alive until the test has read both event streams.
                let _ = listener.accept();
            });
            let (reply, mut native) = unix::subscribe(
                &path,
                &tool_request(
                    "native".into(),
                    "events.subscribe".into(),
                    json!({"kinds":["model"]}),
                    None,
                ),
            )
            .unwrap();
            assert_eq!(reply.status, Status::Applied);
            for message in [
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":PROTOCOL_VERSION,"capabilities":{},"clientInfo":{}}}),
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"xyn_events_subscribe","arguments":{"kinds":["model"]}}}),
            ] {
                writeln!(client, "{message}").unwrap();
            }
            assert_eq!(read(&mut replies)["id"], 1);
            let reply = read(&mut replies);
            assert_eq!(reply["id"], 2);
            assert_eq!(
                reply["result"]["structuredContent"]["result"]["sequence"],
                0
            );
            writeln!(
                client,
                "{}",
                json!({
                    "jsonrpc":"2.0","id":3,"method":"tools/call","params":{
                        "name":"xyn_events_subscribe","arguments":{"kinds":["history","history"]}}
                })
            )
            .unwrap();
            let rejection = read(&mut replies);
            unix::call(
                &path,
                &tool_request(
                    "new".into(),
                    "track.create".into(),
                    json!({"trackId":"5f845e90-2f87-4832-89ca-373045cfee01","name":"Kick"}),
                    None,
                ),
            )
            .unwrap();
            let mut line = String::new();
            let received = replies.read_line(&mut line);
            let event = native.as_mut().unwrap().read_event().unwrap().unwrap();
            client.shutdown(Shutdown::Both).unwrap();
            drop(UnixStream::connect(&path).unwrap());
            assert_eq!(rejection["id"], 3);
            assert_eq!(rejection["result"]["isError"], true);
            assert_eq!(
                rejection["result"]["structuredContent"]["error"]["code"],
                "INVALID_ARGUMENT"
            );
            received.unwrap();
            let notification: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(notification["method"], "notifications/message");
            assert_eq!(notification["params"]["logger"], "xyn.events");
            assert_eq!(notification["params"]["level"], "info");
            assert_eq!(notification["params"]["data"], json!(event));
        });
        std::fs::remove_dir(dir).unwrap();
    }
}
