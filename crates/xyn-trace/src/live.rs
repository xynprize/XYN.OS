//! Poll-driven PipeWire monitor. All child I/O belongs on the control plane.
use std::{
    io::{self, Read},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use serde_json::Value;

use crate::{
    DumpError, Graph, GraphDiff, MAX_DUMP_BYTES,
    events::{EventError, Registry},
};

pub const MAX_OBJECTS: usize = 4096;
pub const MAX_LINE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    File,
    Live,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub source: Source,
    pub graph: Graph,
}

impl Snapshot {
    /// O(dump bytes + objects log objects).
    pub fn file(bytes: &[u8]) -> Result<Self, DumpError> {
        Ok(Self {
            source: Source::File,
            graph: Graph::parse(bytes)?,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Io(io::ErrorKind),
    Exited,
    DrainBudget,
    LineLimit,
    BatchLimit,
    RegistryLimit,
    InvalidJson,
    Event(EventError),
}

#[derive(Debug)]
pub struct Replay {
    registry: Registry,
    frame: Vec<u8>,
    line: usize,
    depth: usize,
    quoted: bool,
    escaped: bool,
    snapshot: Option<Snapshot>,
}

impl Default for Replay {
    fn default() -> Self {
        Self {
            registry: Registry::new(MAX_OBJECTS),
            frame: Vec::new(),
            line: 0,
            depth: 0,
            quoted: false,
            escaped: false,
            snapshot: None,
        }
    }
}

impl Replay {
    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Consume arbitrary chunks of successive JSON arrays. Framing is O(bytes).
    /// Each completed batch also costs O(registry bytes + objects log objects).
    /// Discard this replay after an error and start a new connection.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<GraphDiff>, Error> {
        let mut diffs = Vec::new();
        self.push_with(bytes, |_, diff| diffs.push(diff))?;
        Ok(diffs)
    }

    fn push_with(
        &mut self,
        bytes: &[u8],
        mut on_batch: impl FnMut(&Snapshot, GraphDiff),
    ) -> Result<(), Error> {
        for &byte in bytes {
            if byte == b'\n' {
                self.line = 0;
            } else {
                self.line += 1;
                if self.line > MAX_LINE_BYTES {
                    return Err(Error::LineLimit);
                }
            }
            if self.depth == 0 && byte.is_ascii_whitespace() {
                continue;
            }
            if self.depth == 0 && byte != b'[' {
                return Err(Error::InvalidJson);
            }
            if self.frame.len() == MAX_DUMP_BYTES {
                return Err(Error::BatchLimit);
            }
            self.frame.push(byte);
            if self.quoted {
                if self.escaped {
                    self.escaped = false;
                } else if byte == b'\\' {
                    self.escaped = true;
                } else if byte == b'"' {
                    self.quoted = false;
                }
                continue;
            }
            match byte {
                b'"' => self.quoted = true,
                b'{' | b'[' => self.depth += 1,
                b'}' | b']' => self.depth -= 1,
                _ => {}
            }
            if self.depth == 0 {
                let values: Vec<Value> =
                    serde_json::from_slice(&self.frame).map_err(|_| Error::InvalidJson)?;
                self.frame.clear();
                if values.len() > MAX_OBJECTS {
                    return Err(Error::RegistryLimit);
                }
                for value in values {
                    self.registry.monitor_update(value).map_err(Error::Event)?;
                }
                if !self.registry.monitor_within(MAX_OBJECTS) {
                    return Err(Error::RegistryLimit);
                }
                let graph = self.registry.snapshot().map_err(Error::Event)?;
                let changes = self.snapshot.as_ref().map_or_else(
                    || Graph::default().diff(&graph),
                    |old| old.graph.diff(&graph),
                );
                let snapshot = self.snapshot.insert(Snapshot {
                    source: Source::Live,
                    graph,
                });
                on_batch(snapshot, changes);
            }
        }
        Ok(())
    }
}

const INITIAL_BACKOFF: Duration = Duration::from_millis(50);
const MAX_BACKOFF: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct Monitor {
    program: PathBuf,
    child: Option<(Child, ChildStdout)>,
    replay: Replay,
    snapshot: Option<Snapshot>,
    retry_at: Instant,
    backoff: Duration,
    stale: bool,
    generation: u64,
}

impl Monitor {
    /// Use an installed pw-dump, resolved on PATH by default.
    pub fn new() -> Self {
        Self::with_program("pw-dump".into())
    }

    pub fn with_program(program: PathBuf) -> Self {
        Self {
            program,
            child: None,
            replay: Replay::default(),
            snapshot: None,
            retry_at: Instant::now(),
            backoff: INITIAL_BACKOFF,
            stale: true,
            generation: 0,
        }
    }

    pub fn snapshot(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    pub fn is_stale(&self) -> bool {
        self.stale
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(|(child, _)| child.id())
    }

    pub fn registry(&self) -> Option<&Registry> {
        (!self.stale).then_some(self.replay.registry())
    }

    /// Poll on the control thread. Read at most 8 KiB and return each complete
    /// batch's stable-key diff in wire order. Call regularly through backoff.
    pub fn poll(&mut self) -> Result<Vec<GraphDiff>, Error> {
        let mut diffs = Vec::new();
        self.poll_with(|_, diff| diffs.push(diff))?;
        Ok(diffs)
    }

    /// Observe each completed graph and diff without retaining extra snapshots.
    pub fn poll_with(&mut self, on_batch: impl FnMut(&Snapshot, GraphDiff)) -> Result<(), Error> {
        self.poll_step(on_batch).map(|_| ())
    }

    fn poll_step(&mut self, on_batch: impl FnMut(&Snapshot, GraphDiff)) -> Result<bool, Error> {
        let result = self.read(on_batch);
        if result.is_err() {
            self.stop_child();
            self.stale = true;
            self.retry_at = Instant::now() + self.backoff;
            self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
        }
        result
    }

    fn read(&mut self, mut on_batch: impl FnMut(&Snapshot, GraphDiff)) -> Result<bool, Error> {
        let io_error = |error: io::Error| Error::Io(error.kind());
        if self.child.is_none() {
            if Instant::now() < self.retry_at {
                return Ok(false);
            }
            let mut child = Command::new(&self.program)
                .arg("--monitor")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(io_error)?;
            let stdout = child.stdout.take().expect("piped");
            self.child = Some((child, stdout));
            let stdout = &self.child.as_ref().expect("started").1;
            let flags = fcntl_getfl(stdout).map_err(|e| io_error(e.into()))?;
            fcntl_setfl(stdout, flags | OFlags::NONBLOCK).map_err(|e| io_error(e.into()))?;
            self.replay = Replay::default();
            self.generation = self.generation.saturating_add(1);
        }
        let (_, pipe) = self.child.as_mut().expect("started");
        let mut bytes = [0; 8192];
        let count = match pipe.read(&mut bytes) {
            Ok(0) => return Err(Error::Exited),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Ok(true),
            Err(error) => return Err(io_error(error)),
        };
        self.replay.push_with(&bytes[..count], |next, diff| {
            let diff = if self.stale {
                self.snapshot
                    .as_ref()
                    .map_or(diff, |old| old.graph.diff(&next.graph))
            } else {
                diff
            };
            self.snapshot = Some(next.clone());
            self.stale = false;
            self.backoff = INITIAL_BACKOFF;
            on_batch(next, diff);
        })?;
        Ok(true)
    }

    fn stop_child(&mut self) {
        if let Some((mut child, _)) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop_child();
    }
}

impl Monitor {
    /// Read through the last queued batch before control-plane graph edits.
    /// At most 128 reads (1 MiB), also bounded by the caller's wait budget.
    pub(crate) fn drain(&mut self, budget: Duration) -> Result<(), Error> {
        let start = Instant::now();
        for _ in 0..128 {
            let read = self.poll_step(|_, _| {})?;
            if !read && self.replay.frame.is_empty() {
                return Ok(());
            }
            let remaining = budget.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err(Error::DrainBudget);
            }
            if !read {
                thread::sleep(remaining.min(Duration::from_millis(1)));
            }
        }
        Err(Error::DrainBudget)
    }
}
