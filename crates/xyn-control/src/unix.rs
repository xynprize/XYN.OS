//! Native Unix transport. A frame is a big-endian u32 length followed by UTF-8 JSON.
//! Ordinary connections carry one response. Event subscriptions keep their response stream open.

use std::fs::{self, DirBuilder};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use serde::Serialize;
use xyn_protocol::{
    Capabilities, DecodeError, ErrorCode, Event, MAX_MESSAGE_BYTES, Request, Response, Status,
    decode_request, required_capability, tool_request,
};

use crate::{
    EngineControl, Session,
    events::{Delivery, Subscription},
    project::error,
};

const IO_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_RESTRICTIONS: usize = 8;

/// A per-user listener accessible through a private directory and a mode 0600 socket.
#[derive(Debug)]
pub struct LocalListener {
    listener: UnixListener,
    path: PathBuf,
    identity: (u64, u64),
}

impl LocalListener {
    /// Bind `control.sock` inside a private absolute directory, typically
    /// `$XDG_RUNTIME_DIR/xyn`. An existing socket is left in place.
    pub fn bind(directory: &Path) -> io::Result<Self> {
        if !directory.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "runtime directory must be absolute",
            ));
        }
        match DirBuilder::new().mode(0o700).create(directory) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
        let metadata = fs::symlink_metadata(directory)?;
        if !metadata.is_dir() || metadata.mode() & 0o777 != 0o700 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "runtime directory must be private (0700)",
            ));
        }
        let path = directory.join("control.sock");
        let listener = UnixListener::bind(&path)?;
        let result = fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .and_then(|()| fs::symlink_metadata(&path));
        match result {
            Ok(socket) if socket.uid() == metadata.uid() => Ok(Self {
                listener,
                path,
                identity: (socket.dev(), socket.ino()),
            }),
            result => {
                let _ = fs::remove_file(&path);
                Err(result.err().unwrap_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "socket and runtime directory must have the same owner",
                    )
                }))
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Switch the listener to nonblocking accepts. Accepted streams still use
    /// the native framing deadlines.
    pub fn set_nonblocking(&self, enabled: bool) -> io::Result<()> {
        self.listener.set_nonblocking(enabled)
    }

    /// Accept one client. Callers can distinguish an accept failure
    /// from a terminated or malformed client and decide whether to keep serving.
    pub fn accept(&self) -> io::Result<UnixStream> {
        self.listener.accept().map(|(stream, _)| stream)
    }
}

impl Drop for LocalListener {
    fn drop(&mut self) {
        if let Ok(metadata) = fs::symlink_metadata(&self.path)
            && metadata.file_type().is_socket()
            && (metadata.dev(), metadata.ino()) == self.identity
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Dispatch validated native frames on the session owner. A daemon may
/// implement this interface with a bounded cross-thread handoff.
pub trait ClientDispatch {
    fn revision(&self) -> u64;

    fn dispatch_request(&mut self, request: Request, capabilities: &Capabilities) -> ClientReply;
}

/// One native response, optionally switching to a narrowed scope or event delivery.
#[derive(Debug)]
pub struct ClientReply {
    response: Response,
    narrowed: Option<Capabilities>,
    subscription: Option<Subscription>,
}

impl ClientReply {
    fn new(response: Response) -> Self {
        Self {
            response,
            narrowed: None,
            subscription: None,
        }
    }

    pub fn was_applied(&self) -> bool {
        self.response.status == Status::Applied
    }

    /// Report a daemon durability warning without changing an applied status.
    pub fn add_journal_warning(&mut self, warning: &str) {
        if self.response.status != Status::Applied || self.subscription.is_some() {
            return;
        }
        let result = self
            .response
            .result
            .get_or_insert_with(|| serde_json::json!({}));
        if let Some(fields) = result.as_object_mut() {
            let message = fields
                .get("journalWarning")
                .and_then(serde_json::Value::as_str)
                .map_or_else(
                    || warning.to_owned(),
                    |previous| format!("{previous}; {warning}"),
                );
            fields.insert("journalWarning".into(), message.into());
        }
    }

    /// Reject an unqueued request without executing it or recording its receipt.
    pub fn failed(
        request_id: String,
        revision: u64,
        code: ErrorCode,
        message: &'static str,
    ) -> Self {
        let request_id = if request_id.len() <= 128 {
            request_id
        } else {
            String::new()
        };
        Self::new(Response {
            request_id,
            revision,
            status: Status::Failed,
            result: None,
            error: Some(error(code, message)),
        })
    }
}

impl<E: EngineControl> ClientDispatch for Session<E> {
    fn revision(&self) -> u64 {
        self.revision()
    }

    fn dispatch_request(&mut self, request: Request, capabilities: &Capabilities) -> ClientReply {
        if request.command == "session.restrict" {
            return match self.restrict(&request, capabilities) {
                Ok((response, narrowed)) => ClientReply {
                    response,
                    narrowed: Some(narrowed),
                    subscription: None,
                },
                Err(err) => ClientReply::new(self.failed(request.request_id, err)),
            };
        }
        if let Some(capability) = required_capability(&request.command)
            && !capabilities.allows(capability)
        {
            return ClientReply::new(self.failed(
                request.request_id,
                error(
                    ErrorCode::PermissionDenied,
                    format!("missing capability: {capability}"),
                ),
            ));
        }
        if request.command == "events.subscribe" {
            return match self.subscribe(&request) {
                Ok((response, subscription)) => ClientReply {
                    response,
                    narrowed: None,
                    subscription: Some(subscription),
                },
                Err(err) => ClientReply::new(self.failed(request.request_id, err)),
            };
        }
        ClientReply::new(self.dispatch(request))
    }
}

/// O(frame size) framing and dispatch for callers that own a session on the
/// same thread. Event delivery is handed off to an independent writer.
pub fn serve_client<E: EngineControl>(
    stream: UnixStream,
    session: &mut Session<E>,
) -> io::Result<()> {
    serve_client_before(stream, session, Instant::now() + IO_TIMEOUT)
}

/// O(frame size) framing on a dedicated reader. This thread also handles an
/// accepted subscription, so the session owner never performs client I/O.
pub fn serve_client_via(
    stream: UnixStream,
    capabilities: Capabilities,
    dispatcher: &mut impl ClientDispatch,
) -> io::Result<()> {
    if let Some((stream, reply)) = serve_requests(
        stream,
        capabilities,
        dispatcher,
        Instant::now() + IO_TIMEOUT,
    )? {
        deliver_subscription(stream, reply);
    }
    Ok(())
}

fn serve_client_before<E: EngineControl>(
    stream: UnixStream,
    session: &mut Session<E>,
    deadline: Instant,
) -> io::Result<()> {
    if let Some((stream, reply)) = serve_requests(stream, Capabilities::full(), session, deadline)?
    {
        std::thread::Builder::new()
            .name("xyn-events".into())
            .spawn(move || deliver_subscription(stream, reply))?;
    }
    Ok(())
}

fn serve_requests(
    mut stream: UnixStream,
    mut capabilities: Capabilities,
    dispatcher: &mut impl ClientDispatch,
    deadline: Instant,
) -> io::Result<Option<(UnixStream, ClientReply)>> {
    let mut restrictions = 0;
    loop {
        let frame = match read_frame_before(&mut stream, deadline) {
            Ok(frame) => frame,
            Err(err)
                if restrictions != 0
                    && (err.kind() == io::ErrorKind::UnexpectedEof
                        || Instant::now() >= deadline) =>
            {
                return Ok(None);
            }
            Err(err) => {
                let code = match err.kind() {
                    io::ErrorKind::InvalidData => ErrorCode::ResourceLimit,
                    io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::WouldBlock => ErrorCode::InvalidArgument,
                    _ => return Err(err),
                };
                let response = ClientReply::failed(
                    String::new(),
                    dispatcher.revision(),
                    code,
                    "invalid or incomplete request frame",
                )
                .response;
                write_frame(&mut stream, &response)?;
                return Ok(None);
            }
        };
        let request = match decode_request(&frame) {
            Ok(request) => request,
            Err(err) => {
                let code = match err {
                    DecodeError::TooLarge(_) | DecodeError::StructuralLimit(_) => {
                        ErrorCode::ResourceLimit
                    }
                    DecodeError::Malformed(_) => ErrorCode::InvalidArgument,
                    DecodeError::UnsupportedVersion(_) => ErrorCode::Unsupported,
                };
                let mut message = err.to_string();
                message
                    .truncate(message.floor_char_boundary(crate::session::MAX_ERROR_MESSAGE_BYTES));
                let response = Response {
                    request_id: String::new(),
                    revision: dispatcher.revision(),
                    status: Status::Failed,
                    result: None,
                    error: Some(error(code, message)),
                };
                write_frame(&mut stream, &response)?;
                return Ok(None);
            }
        };
        if request.command == "session.restrict" {
            if restrictions == MAX_RESTRICTIONS {
                let response = ClientReply::failed(
                    request.request_id,
                    dispatcher.revision(),
                    ErrorCode::ResourceLimit,
                    "connection scope frame limit reached",
                )
                .response;
                write_frame_before(&mut stream, &response, deadline)?;
                return Ok(None);
            }
            let reply = dispatcher.dispatch_request(request, &capabilities);
            if let Some(narrowed) = reply.narrowed {
                capabilities = narrowed;
            }
            write_frame_before(&mut stream, &reply.response, deadline)?;
            if restrictions == 0 && reply.response.status == Status::Failed {
                return Ok(None);
            }
            restrictions += 1;
            continue;
        }
        let reply = dispatcher.dispatch_request(request, &capabilities);
        if reply.subscription.is_some() {
            return Ok(Some((stream, reply)));
        }
        write_frame(&mut stream, &reply.response)?;
        return Ok(None);
    }
}

fn deliver_subscription(mut stream: UnixStream, reply: ClientReply) {
    let mut subscription = reply.subscription.expect("accepted subscription");
    if write_frame(&mut stream, &reply.response).is_err() {
        return;
    }
    loop {
        match subscription.next() {
            Delivery::Event(event) => {
                if write_frame(&mut stream, event.as_ref()).is_err() {
                    return;
                }
            }
            Delivery::Closed => return,
            Delivery::Pending => {
                let flags = if subscription.meter_due() {
                    PollFlags::IN | PollFlags::OUT
                } else {
                    PollFlags::IN
                };
                let mut peer = [PollFd::new(&stream, flags)];
                match poll(
                    &mut peer,
                    Some(&Timespec {
                        tv_sec: 0,
                        tv_nsec: 0,
                    }),
                ) {
                    Ok(_) => {
                        let observed = peer[0].revents();
                        if !(observed - PollFlags::OUT).is_empty() {
                            return;
                        }
                        if observed.contains(PollFlags::OUT)
                            && let Some(event) = subscription.next_meter()
                        {
                            if write_frame(&mut stream, event.as_ref()).is_err() {
                                return;
                            }
                            continue;
                        }
                        subscription.wait(Duration::from_millis(100));
                    }
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(_) => return,
                }
            }
        }
    }
}

/// Open a local socket and perform a native request.
pub fn call(path: &Path, request: &Request) -> io::Result<Response> {
    exchange(&mut UnixStream::connect(path)?, request)
}

pub(crate) fn call_restricted(
    path: &Path,
    capabilities: &Capabilities,
    request: &Request,
) -> io::Result<Response> {
    exchange(&mut restricted_connection(path, capabilities)?, request)
}

fn restricted_connection(path: &Path, capabilities: &Capabilities) -> io::Result<UnixStream> {
    let mut stream = UnixStream::connect(path)?;
    let request = tool_request(
        "session-scope".into(),
        "session.restrict".into(),
        serde_json::json!({"capabilities": capabilities}),
        None,
    );
    let response = exchange(&mut stream, &request)?;
    if response.status != Status::Applied || response.request_id != request.request_id {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "could not restrict the native connection",
        ));
    }
    Ok(stream)
}

fn exchange(stream: &mut UnixStream, request: &Request) -> io::Result<Response> {
    write_frame(stream, request)?;
    let response = read_frame(stream)?;
    xyn_protocol::check_response_json_limits(&response).map_err(io::Error::other)?;
    serde_json::from_slice(&response).map_err(io::Error::other)
}

/// The read side of an acknowledged native event subscription.
#[derive(Debug)]
pub struct EventStream(UnixStream);

/// Read the normal response first, then retain the stream only on success.
pub fn subscribe(path: &Path, request: &Request) -> io::Result<(Response, Option<EventStream>)> {
    subscribe_on(UnixStream::connect(path)?, request)
}

pub(crate) fn subscribe_restricted(
    path: &Path,
    capabilities: &Capabilities,
    request: &Request,
) -> io::Result<(Response, Option<EventStream>)> {
    subscribe_on(restricted_connection(path, capabilities)?, request)
}

fn subscribe_on(
    mut stream: UnixStream,
    request: &Request,
) -> io::Result<(Response, Option<EventStream>)> {
    let response = exchange(&mut stream, request)?;
    let reader = (response.status == Status::Applied).then_some(EventStream(stream));
    Ok((response, reader))
}

impl EventStream {
    /// Clone a handle whose shutdown interrupts a waiting frame reader.
    pub fn cancellation(&self) -> io::Result<UnixStream> {
        self.0.try_clone()
    }

    /// Wait for an event or EOF. Once its first byte arrives, the frame must
    /// complete within the ordinary framing deadline.
    pub fn read_event(&mut self) -> io::Result<Option<Event>> {
        let mut header = [0; 4];
        self.0.set_read_timeout(None)?;
        loop {
            match self.0.read(&mut header[..1]) {
                Ok(0) => return Ok(None),
                Ok(_) => break,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
        let deadline = Instant::now() + IO_TIMEOUT;
        read_exact(&mut self.0, &mut header[1..], deadline)?;
        let bytes = read_body(&mut self.0, header, deadline)?;
        xyn_protocol::check_response_json_limits(&bytes).map_err(io::Error::other)?;
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(io::Error::other)
    }
}

fn read_frame(stream: &mut UnixStream) -> io::Result<Vec<u8>> {
    read_frame_before(stream, Instant::now() + IO_TIMEOUT)
}

fn read_frame_before(stream: &mut UnixStream, deadline: Instant) -> io::Result<Vec<u8>> {
    let mut header = [0; 4];
    read_exact(stream, &mut header, deadline)?;
    read_body(stream, header, deadline)
}

fn read_body(stream: &mut UnixStream, header: [u8; 4], deadline: Instant) -> io::Result<Vec<u8>> {
    let size = u32::from_be_bytes(header) as usize;
    if size > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame exceeds size limit",
        ));
    }
    let mut frame = vec![0; size];
    read_exact(stream, &mut frame, deadline)?;
    Ok(frame)
}

fn read_exact(stream: &mut UnixStream, mut buffer: &mut [u8], deadline: Instant) -> io::Result<()> {
    while !buffer.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "frame read timed out",
            ));
        }
        stream.set_read_timeout(Some(remaining))?;
        match stream.read(buffer) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Ok(size) => buffer = &mut buffer[size..],
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

fn write_frame(stream: &mut UnixStream, value: &impl Serialize) -> io::Result<()> {
    write_frame_before(stream, value, Instant::now() + IO_TIMEOUT)
}

fn write_frame_before(
    stream: &mut UnixStream,
    value: &impl Serialize,
    deadline: Instant,
) -> io::Result<()> {
    let frame = serde_json::to_vec(value).map_err(io::Error::other)?;
    if frame.len() > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame exceeds size limit",
        ));
    }
    for mut bytes in [&(frame.len() as u32).to_be_bytes()[..], &frame] {
        while !bytes.is_empty() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "frame write timed out",
                ));
            }
            stream.set_write_timeout(Some(remaining))?;
            match stream.write(bytes) {
                Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
                Ok(size) => bytes = &bytes[size..],
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod event_tests {
    use super::*;
    use serde_json::{Value, json};
    use xyn_protocol::{Command, Error, EventKind, TransportCommand, TransportState, tool_request};

    const TRACK: &str = "5f845e90-2f87-4832-89ca-373045cfee01";

    struct Engine;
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
        fn transport(&mut self, _: TransportCommand) -> Result<TransportState, Error> {
            Ok(TransportState {
                position_ticks: 120,
                ..TransportState::default()
            })
        }
    }

    fn connect(session: &mut Session<Engine>, args: Value) -> (UnixStream, Response) {
        let (mut client, server) = UnixStream::pair().unwrap();
        write_frame(
            &mut client,
            &tool_request("subscribe".into(), "events.subscribe".into(), args, None),
        )
        .unwrap();
        serve_client(server, session).unwrap();
        let response = serde_json::from_slice(&read_frame(&mut client).unwrap()).unwrap();
        (client, response)
    }

    #[test]
    fn ordered_native_events_for_three_readers() {
        let mut session = Session::new(Engine);
        let mut readers: Vec<_> = (0..3)
            .map(|_| {
                let (reader, reply) = connect(&mut session, json!({}));
                assert_eq!(reply.result.unwrap()["sequence"], 0);
                reader
            })
            .collect();

        for (i, (route, args, kind)) in [
            (
                "track.create",
                json!({"trackId":TRACK,"name":"Kick"}),
                EventKind::Model,
            ),
            (
                "track.set",
                json!({"trackId":TRACK,"gainDb":-3}),
                EventKind::Model,
            ),
            (
                "project.transaction",
                json!({"commands":[{"command":"track.set","args":{"trackId":TRACK,"gainDb":-6}}]}),
                EventKind::Model,
            ),
            ("project.undo", json!({}), EventKind::History),
            ("project.redo", json!({}), EventKind::History),
            ("transport.play", json!({}), EventKind::Transport),
        ]
        .into_iter()
        .enumerate()
        {
            let mut request = tool_request(i.to_string(), route.into(), args, None);
            if route == "project.transaction" {
                request.transaction_id = Some("batch".into());
            }
            let applied = session.dispatch(request.clone());
            assert_eq!(applied.status, Status::Applied, "{applied:?}");
            assert_eq!(session.dispatch(request), applied);
            let mut matching = None;
            for reader in &mut readers {
                let event: Event = serde_json::from_slice(&read_frame(reader).unwrap()).unwrap();
                assert_eq!(
                    (event.sequence, event.revision, event.kind),
                    (i as u64 + 1, applied.revision, kind)
                );
                if kind == EventKind::Transport {
                    assert_eq!(event.payload["positionTicks"], 120);
                }
                if kind == EventKind::Model {
                    assert_eq!(event.payload["commands"].as_array().unwrap().len(), 1);
                }
                if let Some(other) = &matching {
                    assert_eq!(&event, other);
                }
                matching = Some(event);
            }
        }
        drop(session);
        for reader in &mut readers {
            assert_eq!(
                read_frame(reader).unwrap_err().kind(),
                io::ErrorKind::UnexpectedEof
            );
        }
    }

    #[test]
    fn read_only_open_sends_a_project_boundary_then_closes_the_stream() {
        use crate::storage::RootedProjectStore;
        let directory = std::env::temp_dir().join(format!("xyn-event-open-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        fs::write(
            directory.join("project.json"),
            br#"{"schemaVersion":1,"project":{"tracks":{},"routes":{}}}"#,
        )
        .unwrap();
        let mut session =
            Session::new(Engine).with_project_store(RootedProjectStore::new(&directory).unwrap());
        let (mut stream, _) = connect(&mut session, json!({"kinds":["model"]}));
        let opened = session.dispatch(tool_request(
            "open".into(),
            "project.open".into(),
            json!({"path":"project.json","readOnly":true}),
            None,
        ));
        assert_eq!(opened.status, Status::Applied);
        for (index, kind) in [EventKind::Project, EventKind::Resync]
            .into_iter()
            .enumerate()
        {
            let event: Event = serde_json::from_slice(&read_frame(&mut stream).unwrap()).unwrap();
            assert_eq!(
                (event.sequence, event.revision, event.kind),
                (index as u64 + 1, opened.revision, kind)
            );
        }
        assert_eq!(
            read_frame(&mut stream).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        let (_, response) = connect(&mut session, json!({}));
        assert_eq!(response.status, Status::Applied);
        drop(session);
        fs::remove_dir_all(directory).unwrap();
    }

    fn on_socket(client: &mut UnixStream, route: &str, args: Value) -> Response {
        exchange(
            client,
            &tool_request(route.into(), route.into(), args, None),
        )
        .unwrap()
    }

    #[test]
    fn transport_feed_reports_committed_loop_before_and_after_acknowledgment() {
        let mut session = Session::new(Engine);
        let (mut stream, reply) = connect(&mut session, json!({"kinds":["transport"]}));
        assert_eq!(reply.status, Status::Applied);
        for (route, args) in [
            (
                "loop.set",
                json!({"startTick":0,"endTick":960,"enabled":true}),
            ),
            ("transport.play", json!({})),
            ("project.undo", json!({})),
        ] {
            assert_eq!(
                session
                    .dispatch(tool_request(route.into(), route.into(), args, None))
                    .status,
                Status::Applied
            );
        }
        let mut next = || {
            serde_json::from_slice::<Event>(&read_frame(&mut stream).unwrap())
                .unwrap()
                .payload
        };
        let set = next();
        assert!(set["mode"].is_null());
        assert_eq!(set["loop"]["endTick"], 960);
        let ack = next();
        assert_eq!(ack["positionTicks"], 120);
        assert_eq!(ack["loop"], set["loop"]);
        let undo = next();
        assert_eq!(undo["mode"], ack["mode"]);
        assert!(undo["loop"].is_null());
    }

    #[test]
    fn scopes_allow_only_the_named_capability_before_dispatch() {
        for only in ["read", "edit", "transport", "project"] {
            for (required, route, args) in [
                ("read", "project.get", json!({})),
                (
                    "edit",
                    "track.create",
                    json!({"trackId":TRACK,"name":"Kick"}),
                ),
                ("transport", "transport.play", json!({})),
                ("project", "project.new", json!({})),
            ] {
                let (mut client, server) = UnixStream::pair().unwrap();
                let mut session = Session::new(Engine);
                std::thread::scope(|scope| {
                    scope.spawn(|| serve_client(server, &mut session).unwrap());
                    let restrict = on_socket(
                        &mut client,
                        "session.restrict",
                        json!({"capabilities":[only]}),
                    );
                    assert_eq!(restrict.status, Status::Applied);
                    let reply = on_socket(&mut client, route, args);
                    if required == only {
                        assert_eq!(reply.status, Status::Applied, "{reply:?}");
                    } else {
                        assert_eq!(reply.revision, 0);
                        let error = reply.error.unwrap();
                        assert_eq!(error.code, ErrorCode::PermissionDenied);
                        assert_eq!(error.message, format!("missing capability: {required}"));
                    }
                });
            }
        }
    }

    #[test]
    fn limits_the_number_of_scope_frames() {
        let (mut client, server) = UnixStream::pair().unwrap();
        let mut session = Session::new(Engine);
        std::thread::scope(|scope| {
            scope.spawn(|| serve_client(server, &mut session).unwrap());
            for _ in 0..8 {
                let reply = on_socket(
                    &mut client,
                    "session.restrict",
                    json!({"capabilities":["read"]}),
                );
                assert_eq!(reply.status, Status::Applied);
            }
            let reply = on_socket(
                &mut client,
                "session.restrict",
                json!({"capabilities":["read"]}),
            );
            drop(client);
            assert_eq!(reply.error.unwrap().code, ErrorCode::ResourceLimit);
        });
    }

    #[test]
    fn scope_frames_share_one_connection_deadline() {
        let (mut client, server) = UnixStream::pair().unwrap();
        let mut session = Session::new(Engine);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                serve_client_before(
                    server,
                    &mut session,
                    Instant::now() + Duration::from_millis(200),
                )
                .unwrap()
            });
            assert_eq!(
                on_socket(
                    &mut client,
                    "session.restrict",
                    json!({"capabilities":["read"]})
                )
                .status,
                Status::Applied
            );
            client
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            assert_eq!(client.read(&mut [0]).unwrap(), 0);
        });
    }

    #[test]
    fn repeated_narrowing_cannot_restore_transport_or_reuse_a_receipt() {
        let mut session = Session::new(Engine);
        let seed = session.dispatch(tool_request(
            "transport.record".into(),
            "track.create".into(),
            json!({"trackId":TRACK,"name":"Kick"}),
            None,
        ));
        assert_eq!(seed.status, Status::Applied);
        let (mut client, server) = UnixStream::pair().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| serve_client(server, &mut session).unwrap());
            for kept in [json!(["read", "edit", "transport"]), json!(["edit"])] {
                let reply = on_socket(
                    &mut client,
                    "session.restrict",
                    json!({"capabilities":kept}),
                );
                assert_eq!(reply.status, Status::Applied);
                assert_eq!(reply.revision, 1);
            }
            let widen = on_socket(
                &mut client,
                "session.restrict",
                json!({"capabilities":["edit","transport"]}),
            );
            assert_eq!(widen.error.unwrap().code, ErrorCode::PermissionDenied);
            let record = on_socket(&mut client, "transport.record", json!({}));
            assert_eq!(record.revision, 1);
            let error = record.error.unwrap();
            assert_eq!(error.code, ErrorCode::PermissionDenied);
            assert!(error.message.contains("transport"));
        });
    }

    #[test]
    fn malformed_subscription_arguments_are_refused() {
        let mut session = Session::new(Engine);
        for args in [
            json!({"fromSequence":-1}),
            json!({"kinds":["resync"]}),
            json!({"kinds":["model","model"]}),
            json!({"extra":true}),
        ] {
            let (_, response) = connect(&mut session, args);
            assert_eq!(response.error.unwrap().code, ErrorCode::InvalidArgument);
        }
    }
}
