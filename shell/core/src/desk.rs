//! A control session with a fake engine, and the mixer as that session reports it.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use xyn_control::storage::{ProjectFileAccess, ProjectStore};
use xyn_control::{EngineControl, Session, unix};
use xyn_protocol::{
    API_VERSION, Command, Error, ErrorCode, Request, Response, Status, TransportCommand,
    TransportMode, TransportState,
};

/// The project file the desk keeps, by the name the session knows it.
const FILE: &str = "demo.xyn";

/// An engine that accepts every command and plays nothing. The session in front of it still validates
/// each request and keeps the project, which is all the shell sees of an engine. Its transport is a state that
/// plays, stops and seeks as the silent preview service's does (`crates/xyn-preview`), without moving.
#[derive(Debug, Default)]
pub struct QuietEngine {
    transport: TransportState,
}

impl EngineControl for QuietEngine {
    fn apply(&mut self, _command: &Command) -> Result<(), Error> {
        Ok(())
    }

    /// The `xyn` command line sends a script's edits as one transaction.
    fn apply_transaction(&mut self, _commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        Ok(())
    }

    fn transport(&mut self, command: TransportCommand) -> Result<TransportState, Error> {
        match command {
            TransportCommand::Play => self.transport.mode = TransportMode::Playing,
            TransportCommand::Stop => self.transport.mode = TransportMode::Stopped,
            TransportCommand::Record => {
                return Err(Error {
                    code: ErrorCode::Unsupported,
                    message: "the shell's own session has no engine to record with".into(),
                    cycle_path: Vec::new(),
                });
            }
            TransportCommand::Seek(tick) => self.transport.position_ticks = tick,
            TransportCommand::SetTempo(bpm) => self.transport.bpm = bpm,
        }
        Ok(self.transport)
    }

    fn restore_project(&mut self, _snapshot: &Value) -> Result<(), Error> {
        Ok(())
    }

    /// Silent in either mode; the switch moves the playhead to the start, as the engines' does.
    fn set_play_mode(
        &mut self,
        _mode: &xyn_protocol::PlayMode,
        _project: &Value,
    ) -> Result<TransportState, Error> {
        self.transport.position_ticks = 0;
        Ok(self.transport)
    }
}

/// The session's project file, held in memory: its checkpoint and its journal. The session saves and opens
/// through it, and nothing is written to a disk.
#[derive(Debug, Default, Clone)]
struct Memory(Arc<Mutex<(Vec<u8>, Vec<u8>)>>);

impl Memory {
    fn with<T>(&self, f: impl FnOnce(&mut Vec<u8>, &mut Vec<u8>) -> T) -> T {
        let mut file = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (checkpoint, journal) = &mut *file;
        f(checkpoint, journal)
    }
}

impl ProjectStore for Memory {
    fn read(&mut self, _path: &str) -> io::Result<Vec<u8>> {
        self.read_checkpoint()
    }

    fn write_atomic(&mut self, _path: &str, bytes: &[u8]) -> io::Result<()> {
        self.replace_checkpoint(bytes)
    }

    fn attach(
        &mut self,
        _path: &str,
        _read_only: bool,
        _take_over: bool,
    ) -> io::Result<Box<dyn ProjectFileAccess>> {
        Ok(Box::new(self.clone()))
    }
}

impl ProjectFileAccess for Memory {
    fn read_checkpoint(&self) -> io::Result<Vec<u8>> {
        self.with(|checkpoint, _| match checkpoint.is_empty() {
            true => Err(io::Error::from(io::ErrorKind::NotFound)),
            false => Ok(checkpoint.clone()),
        })
    }

    fn read_journal(&self) -> io::Result<Vec<u8>> {
        self.with(|_, journal| Ok(journal.clone()))
    }

    fn replace_checkpoint(&self, bytes: &[u8]) -> io::Result<()> {
        self.with(|checkpoint, _| *checkpoint = bytes.to_vec());
        Ok(())
    }

    fn append_journal(&self, expected_len: usize, bytes: &[u8]) -> io::Result<()> {
        self.with(|_, journal| match journal.len() == expected_len {
            true => {
                journal.extend_from_slice(bytes);
                Ok(())
            }
            false => Err(io::Error::other(
                "the journal is not the length the session expects",
            )),
        })
    }

    fn truncate_journal(&self, len: usize) -> io::Result<()> {
        self.with(|_, journal| journal.truncate(len));
        Ok(())
    }
}

/// A request id no other request to the session has had: a session refuses an id it has seen for another
/// command, and a service hears from many clients. The process, when it started, and a count in the process.
fn request_id() -> String {
    static STARTED: OnceLock<u128> = OnceLock::new();
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let started = STARTED.get_or_init(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    });
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    format!("shell-{}-{started:x}-{count}", std::process::id())
}

/// Where the desk's commands go.
enum Link {
    /// A session of the shell's own, in its process, with the quiet engine.
    Here(Box<Session<QuietEngine>>),
    /// A control service, through its socket (`xyn_control::unix`), one request to a connection.
    Socket(PathBuf),
}

/// The session the shell talks to, a counter for request ids, and the last revision the session reported.
pub struct Desk {
    link: Link,
    sent: u64,
    revision: u64,
}

impl std::fmt::Debug for Desk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let link = match &self.link {
            Link::Here(_) => "here".to_owned(),
            Link::Socket(path) => path.display().to_string(),
        };
        f.debug_struct("Desk")
            .field("link", &link)
            .field("sent", &self.sent)
            .field("revision", &self.revision)
            .finish()
    }
}

impl Default for Desk {
    fn default() -> Self {
        Self::new()
    }
}

impl Desk {
    /// A session of the shell's own, with an engine that plays nothing and a project file held in memory.
    pub fn new() -> Self {
        Self {
            link: Link::Here(Box::new(
                Session::new(QuietEngine::default()).with_project_store(Memory::default()),
            )),
            sent: 0,
            revision: 0,
        }
    }

    /// A session of the shell's own whose projects and assets live under `root`, as the service keeps them under
    /// the projects root: for tests that bring samples in.
    pub fn rooted(root: &std::path::Path) -> io::Result<Self> {
        Ok(Self {
            link: Link::Here(Box::new(
                Session::new(QuietEngine::default())
                    .with_project_store(xyn_control::storage::RootedProjectStore::new(root)?),
            )),
            sent: 0,
            revision: 0,
        })
    }

    /// A control service, reached through the socket at `path`, as the `xyn` command line reaches it.
    pub fn connect(path: impl Into<PathBuf>) -> Self {
        Self {
            link: Link::Socket(path.into()),
            sent: 0,
            revision: 0,
        }
    }

    /// Whether the desk reaches a control service through its socket.
    pub fn linked(&self) -> bool {
        matches!(self.link, Link::Socket(_))
    }

    pub fn socket(&self) -> Option<&std::path::Path> {
        match &self.link {
            Link::Socket(path) => Some(path),
            Link::Here(_) => None,
        }
    }

    /// Read the optional meter feed separately from project commands.
    pub fn meters(path: &std::path::Path) -> io::Result<Option<unix::EventStream>> {
        let request = xyn_protocol::tool_request(
            request_id(),
            "events.subscribe".into(),
            json!({"kinds":["meters"], "metersHz":60}),
            None,
        );
        unix::subscribe(path, &request).map(|(_, stream)| stream)
    }

    /// The session's revision in its last answer.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Sends one command and returns the session's answer. A service that cannot be reached gives an answer
    /// that failed, with the reason.
    pub fn send(&mut self, command: &str, args: Value) -> Response {
        self.send_at(command, args, None, None)
    }

    /// Sends edits as one transaction: the session applies all of them or none, and Undo takes them back
    /// together. `label` names the transaction in the session's history.
    pub fn send_together(&mut self, label: &str, edits: &[(&str, Value)]) -> Response {
        let commands: Vec<Value> = edits
            .iter()
            .map(|(command, args)| json!({"command": command, "args": args}))
            .collect();
        self.send_at(
            "project.transaction",
            json!({"commands": commands}),
            None,
            Some(label.to_owned()),
        )
    }

    /// As [`Desk::send`], applied only if the session is still at `expected`: for an edit that replaces a whole
    /// list read at that revision, so that a change made since by someone else is not overwritten.
    pub fn send_expecting(&mut self, command: &str, args: Value, expected: u64) -> Response {
        self.send_at(command, args, Some(expected), None)
    }

    /// As [`Desk::send_together`], applied only if the session is still at `expected`.
    pub fn send_together_expecting(
        &mut self,
        label: &str,
        edits: &[(&str, Value)],
        expected: u64,
    ) -> Response {
        let commands: Vec<Value> = edits
            .iter()
            .map(|(command, args)| json!({"command": command, "args": args}))
            .collect();
        self.send_at(
            "project.transaction",
            json!({"commands": commands}),
            Some(expected),
            Some(label.to_owned()),
        )
    }

    /// As [`Desk::send`], for a session still at `expected` (a page of a project that does not fit one answer).
    fn send_at(
        &mut self,
        command: &str,
        args: Value,
        expected: Option<u64>,
        transaction: Option<String>,
    ) -> Response {
        self.sent += 1;
        let request = Request {
            api_version: API_VERSION,
            request_id: request_id(),
            expected_revision: expected,
            command: command.to_owned(),
            args,
            transaction_id: transaction,
        };
        let answer = match &mut self.link {
            Link::Here(session) => session.dispatch(request),
            Link::Socket(path) => unix::call(path, &request).unwrap_or_else(|why| Response {
                request_id: request.request_id,
                status: Status::Failed,
                revision: self.revision,
                result: None,
                error: Some(Error {
                    code: ErrorCode::IoError,
                    message: format!(
                        "the control service at {} did not answer: {why}",
                        path.display()
                    ),
                    cycle_path: Vec::new(),
                }),
            }),
        };
        self.revision = answer.revision;
        answer
    }

    /// Serves the desk's own session to clients of `listener`, one request each, as a control service does,
    /// and saves after each so that its journal never fills. Returns only if the listener fails.
    pub fn serve(&mut self, listener: &unix::LocalListener) -> io::Error {
        loop {
            let stream = match listener.accept() {
                Ok(stream) => stream,
                Err(why) => return why,
            };
            let Link::Here(session) = &mut self.link else {
                return io::Error::other("a desk linked to a service cannot serve");
            };
            if let Err(why) = unix::serve_client(stream, session) {
                eprintln!("a client failed: {why}");
            }
            if let Err(why) = self.keep() {
                eprintln!("could not save the project: {}", why.message);
            }
        }
    }

    /// Saves the project and opens it again, so that the session's undo history starts here: what was done
    /// before cannot be taken back.
    pub fn begin_here(&mut self) -> Result<(), Error> {
        self.keep()?;
        self.applied("project.open", json!({"path": FILE}))
    }

    /// Saves the project, which empties the session's journal. The session journals every edit once a file is
    /// open, and refuses edits once the journal is full, so the mixer saves after each change. A control service
    /// keeps its own file, so through a socket this does nothing.
    pub fn keep(&mut self) -> Result<(), Error> {
        match self.link {
            Link::Here(_) => self.applied("project.save", json!({"path": FILE})),
            Link::Socket(_) => Ok(()),
        }
    }

    fn applied(&mut self, command: &str, args: Value) -> Result<(), Error> {
        let answer = self.send(command, args);
        match (answer.status, answer.error) {
            (Status::Applied, _) => Ok(()),
            (_, Some(error)) => Err(error),
            (status, None) => Err(Error {
                code: ErrorCode::IoError,
                message: format!("the session answered {status:?} to {command} with no reason"),
                cycle_path: Vec::new(),
            }),
        }
    }

    /// The project as the session holds it now. A project too large for one answer comes in pages
    /// (`projectChunks` and `nextCursor`); they are asked for at the first page's revision and joined.
    pub fn snapshot(&mut self) -> Result<Value, Error> {
        let first = self.page(json!({}), None)?;
        let revision = self.revision;
        join_pages(first, |cursor| {
            self.page(json!({ "cursor": cursor }), Some(revision))
        })
    }

    fn page(&mut self, args: Value, expected: Option<u64>) -> Result<Value, Error> {
        let answer = self.send_at("project.get", args, expected, None);
        match (answer.status, answer.result, answer.error) {
            (Status::Applied, Some(result), _) => Ok(result),
            (_, _, Some(error)) => Err(error),
            _ => unreachable!(
                "an answer that is neither applied with a result nor failed with an error"
            ),
        }
    }
}

/// The most a paged project may add up to before the shell gives up on it, as the `xyn` command line does.
const MOST_PAGED: usize = 4 * xyn_control::storage::MAX_CHECKPOINT_BYTES;

fn refused(message: &str) -> Error {
    Error {
        code: ErrorCode::IoError,
        message: message.to_owned(),
        cycle_path: Vec::new(),
    }
}

/// The whole project from its first answer: that answer itself if it is the project, or else its pages joined,
/// `next` giving the page that starts at a cursor. Each page must start where the text so far ends.
fn join_pages(
    first: Value,
    mut next: impl FnMut(u64) -> Result<Value, Error>,
) -> Result<Value, Error> {
    if first.get("projectChunks").is_none() {
        return Ok(first);
    }
    let mut encoded = String::new();
    let mut page = first;
    loop {
        let chunks = page["projectChunks"]
            .as_array()
            .ok_or_else(|| refused("a project page without its chunks"))?;
        for chunk in chunks {
            encoded.push_str(
                chunk
                    .as_str()
                    .ok_or_else(|| refused("a project page chunk that is not text"))?,
            );
        }
        if encoded.len() > MOST_PAGED {
            return Err(refused("the paged project is larger than the shell takes"));
        }
        if page["nextCursor"].is_null() {
            return serde_json::from_str(&encoded)
                .map_err(|why| refused(&format!("the joined project pages are not JSON: {why}")));
        }
        let cursor = page["nextCursor"]
            .as_u64()
            .ok_or_else(|| refused("a project page cursor that is not a number"))?;
        if cursor != encoded.len() as u64 || chunks.is_empty() {
            return Err(refused(
                "a project page cursor that does not follow the text so far",
            ));
        }
        page = next(cursor)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pages a session gives for `project`, cut every `size` bytes (on character boundaries).
    fn pages(project: &Value, size: usize) -> Vec<Value> {
        let text = project.to_string();
        let mut cuts = vec![0];
        while *cuts.last().unwrap() < text.len() {
            cuts.push(
                text.floor_char_boundary(cuts.last().unwrap() + size)
                    .max(cuts.last().unwrap() + 1),
            );
        }
        cuts.windows(2)
            .map(|cut| {
                let end = (cut[1] < text.len()).then_some(cut[1]);
                json!({"projectChunks": [&text[cut[0]..cut[1]]], "nextCursor": end})
            })
            .collect()
    }

    #[test]
    fn a_paged_project_is_joined_and_an_unpaged_one_kept() {
        let project = json!({"tracks": {"a": {"name": "Gitarre 🎸 und Stimme", "gainDb": -3.5}}, "revision": 7});
        assert_eq!(
            join_pages(project.clone(), |_| unreachable!()).unwrap(),
            project
        );
        let paged = pages(&project, 9);
        assert!(paged.len() > 3);
        let mut asked = Vec::new();
        let joined = join_pages(paged[0].clone(), |cursor| {
            asked.push(cursor);
            let at = asked.len();
            Ok(paged[at].clone())
        })
        .unwrap();
        assert_eq!(joined, project);
        assert_eq!(asked.len(), paged.len() - 1);
    }

    #[test]
    fn a_page_that_does_not_follow_on_is_refused() {
        let project = json!({"tracks": {}, "name": "a project of some length"});
        let paged = pages(&project, 8);
        let wrong = join_pages(paged[0].clone(), |_| Ok(paged[2].clone())).unwrap_err();
        assert!(
            wrong.message.contains("does not follow"),
            "{}",
            wrong.message
        );
        let mut stuck = paged[0].clone();
        stuck["nextCursor"] = 3.into();
        let refusal = join_pages(stuck, |_| unreachable!()).unwrap_err();
        assert!(
            refusal.message.contains("does not follow"),
            "{}",
            refusal.message
        );
    }
}
