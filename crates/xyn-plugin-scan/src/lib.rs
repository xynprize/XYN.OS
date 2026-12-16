//! Asynchronous supervisor for a caller-configured scanner executable on Linux.
//!
//! One scan at a time per supervisor bounds concurrent resource use. The child receives
//! one absolute plugin path as an argument, after confinement by the installed
//! xyn-scan-sandbox launcher. Each completed attempt carries a sandbox report.
//!
//! A worker thread polls both pipes without blocking. Timeout and cancellation kill the
//! child process group while the child is running, then reap the direct child. Pipe limits
//! apply independently to stdout and stderr. Quarantine is in-memory and keyed by path.

pub mod discovery;
pub mod load;
pub mod paths;
pub mod queue;
pub mod registry;
pub mod sandbox;
pub mod state;

use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    io::{self, Read},
    os::{
        fd::AsFd,
        unix::{
            fs::PermissionsExt,
            process::{CommandExt, ExitStatusExt},
        },
    },
    path::{Component, Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use rustix::{
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid},
};
use serde::{Deserialize, Serialize};

pub const MAX_OUTPUT_BYTES: usize = 1024 * 1024;
const MAX_MANIFEST_TEXT_BYTES: usize = 4096;
const MAX_MANIFEST_PORTS: usize = 256;
const MAX_PORT_CHANNELS: u32 = 256;
const POLL_INTERVAL: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub timeout: Duration,
    pub output_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            output_bytes: MAX_OUTPUT_BYTES,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    #[serde(rename = "VST3")]
    Vst3,
    #[serde(rename = "LV2")]
    Lv2,
    #[serde(rename = "CLAP")]
    Clap,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub vendor: String,
    pub name: String,
    pub format: Format,
    pub uid: String,
    pub version: String,
    pub parameters: Vec<Parameter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<ManifestPort>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestPort {
    pub id: String,
    pub name: String,
    pub direction: PortDirection,
    pub kind: PortKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PortDirection {
    Input,
    Output,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type", deny_unknown_fields)]
pub enum PortKind {
    Audio { channels: u32 },
    Note,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parameter {
    pub id: String,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Output {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    Timeout,
    Crash { signal: i32 },
    BadExit { code: i32 },
    OutputOverflow { stream: Output, limit: usize },
    BadManifest,
    Exec { errno: i32 },
    SandboxSetup,
    SandboxStage { stage: sandbox::Stage },
    Changed,
    StagingLimit,
    StagingInvalid,
    StagingIo(#[serde(with = "state::error_kind")] io::ErrorKind),
    StagingDestinationIo(#[serde(with = "state::error_kind")] io::ErrorKind),
    StartChild(#[serde(with = "state::error_kind")] io::ErrorKind),
    ProcessIo(#[serde(with = "state::error_kind")] io::ErrorKind),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Running,
    Cancelling,
    Succeeded(Arc<Manifest>),
    Cancelled,
    Changed,
    Quarantined(Failure),
    LaunchFailed { errno: i32 },
    PreparationFailed(Failure),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConfigError {
    ScannerPath,
    Timeout,
    OutputLimit,
    Sandbox,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum StartError {
    PluginPath,
    Busy,
    Quarantined(Failure),
    WorkerStart(io::ErrorKind),
    Stage(Failure),
    Exec { errno: i32 },
}

/// A completed scan with the sandbox state actually observed by the supervisor.
#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
    pub status: Status,
    pub sandbox: sandbox::Report,
    /// Whether the supervisor created a launcher child.
    pub launched: bool,
}

#[derive(Debug, Clone)]
struct Active {
    path: PathBuf,
    cancelled: Arc<AtomicBool>,
    pid: Arc<AtomicU32>,
    expected: Option<(discovery::ContentHash, discovery::Limits)>,
}

#[derive(Debug, Default)]
struct State {
    active: Option<Active>,
    outcomes: BTreeMap<PathBuf, Completion>,
    quarantine: BTreeMap<PathBuf, Failure>,
}

#[derive(Debug)]
pub struct Supervisor {
    scanner: PathBuf,
    limits: Limits,
    sandbox: sandbox::Config,
    state: Arc<Mutex<State>>,
}

impl Supervisor {
    /// Find the trusted launcher alongside the calling executable.
    pub fn new(scanner: PathBuf, limits: Limits) -> Result<Self, ConfigError> {
        let current = std::env::current_exe().map_err(|_| ConfigError::Sandbox)?;
        let directory = current.parent().ok_or(ConfigError::Sandbox)?;
        // Cargo integration binaries sit in target/*/deps, one level below binaries.
        let directory = if directory.file_name().is_some_and(|part| part == "deps") {
            directory.parent().ok_or(ConfigError::Sandbox)?
        } else {
            directory
        };
        Self::new_with_sandbox(
            scanner,
            limits,
            sandbox::Config::system(directory.join("xyn-scan-sandbox")),
        )
    }

    /// O(scanner and policy path lengths). Configure a trusted installed launcher and
    /// explicit library paths, e.g. the scanner's runtime closure on NixOS.
    pub fn new_with_sandbox(
        scanner: PathBuf,
        limits: Limits,
        sandbox: sandbox::Config,
    ) -> Result<Self, ConfigError> {
        check_config(&scanner, limits, &sandbox)?;
        Ok(Self {
            scanner,
            limits,
            sandbox,
            state: Arc::default(),
        })
    }

    /// O(log recorded paths) plus spawning a worker thread. No child I/O on the caller.
    pub fn scan(&self, plugin: &Path) -> Result<(), StartError> {
        self.start(plugin, false, None)
    }

    /// O(log recorded paths) plus spawning a worker. Explicitly permits a quarantined path.
    pub fn retry(&self, plugin: &Path) -> Result<(), StartError> {
        self.start(plugin, true, None)
    }

    /// Start a scan only for the pinned content identity. Hashing and staging run off-thread.
    pub fn retry_verified(
        &self,
        plugin: &Path,
        hash: discovery::ContentHash,
    ) -> Result<(), StartError> {
        self.retry_verified_with_limits(plugin, hash, discovery::Limits::default())
    }

    /// O(path length). Schedule the worker with the inspection limits used
    /// when discovering the expected artifact.
    pub fn retry_verified_with_limits(
        &self,
        plugin: &Path,
        expected: discovery::ContentHash,
        limits: discovery::Limits,
    ) -> Result<(), StartError> {
        self.start(plugin, true, Some((expected, limits)))
    }

    fn start(
        &self,
        plugin: &Path,
        retry: bool,
        expected: Option<(discovery::ContentHash, discovery::Limits)>,
    ) -> Result<(), StartError> {
        if !valid_path(plugin) {
            return Err(StartError::PluginPath);
        }
        let mut state = self.state.lock().unwrap();
        if let Some(failure) = state.quarantine.get(plugin)
            && !retry
        {
            return Err(StartError::Quarantined(failure.clone()));
        }
        if state.active.is_some() {
            return Err(StartError::Busy);
        }

        let active = Active {
            path: plugin.to_owned(),
            cancelled: Arc::default(),
            pid: Arc::default(),
            expected,
        };
        let attempt = active.clone();
        let shared = self.state.clone();
        let scanner = self.scanner.clone();
        let sandbox = self.sandbox.clone();
        let limits = self.limits;
        thread::Builder::new()
            .name("xyn-plugin-scanner".into())
            .spawn(move || {
                let mut report = sandbox::Report::default();
                let outcome = run(&scanner, &sandbox, limits, &attempt, &mut report);
                let mut state = shared.lock().unwrap();
                publish(
                    &mut state,
                    attempt.path,
                    outcome,
                    attempt.cancelled.load(Ordering::Acquire),
                    report,
                    attempt.pid.load(Ordering::Acquire) != 0,
                );
            })
            .map_err(|error| StartError::WorkerStart(error.kind()))?;
        state.active = Some(active);
        Ok(())
    }

    /// O(log recorded paths), with a short lock shared only with start and publication.
    pub fn status(&self, plugin: &Path) -> Option<Status> {
        let state = self.state.lock().unwrap();
        if let Some(active) = &state.active
            && active.path == plugin
        {
            return Some(if active.cancelled.load(Ordering::Acquire) {
                Status::Cancelling
            } else {
                Status::Running
            });
        }
        state
            .outcomes
            .get(plugin)
            .map(|result| result.status.clone())
    }

    /// O(log recorded paths). The most recent completed attempt, including its report.
    pub fn result(&self, plugin: &Path) -> Option<Completion> {
        self.state.lock().unwrap().outcomes.get(plugin).cloned()
    }

    pub(crate) fn forget(&self, plugin: &Path) {
        let mut state = self.state.lock().unwrap();
        if state
            .active
            .as_ref()
            .is_none_or(|active| active.path != plugin)
        {
            state.outcomes.remove(plugin);
            state.quarantine.remove(plugin);
        }
    }

    pub(crate) fn launched(&self, plugin: &Path) -> bool {
        let state = self.state.lock().unwrap();
        if let Some(active) = state.active.as_ref().filter(|active| active.path == plugin) {
            active.pid.load(Ordering::Acquire) != 0
        } else {
            state
                .outcomes
                .get(plugin)
                .is_some_and(|completion| completion.launched)
        }
    }

    /// O(path length). A diagnostic snapshot of the running child ID.
    pub fn child_pid(&self, plugin: &Path) -> Option<u32> {
        let state = self.state.lock().unwrap();
        let active = state
            .active
            .as_ref()
            .filter(|active| active.path == plugin)?;
        let pid = active.pid.load(Ordering::Acquire);
        (pid != 0).then_some(pid)
    }

    /// O(log quarantined paths). A cancelled retry preserves the prior quarantine.
    pub fn quarantine_reason(&self, plugin: &Path) -> Option<Failure> {
        self.state.lock().unwrap().quarantine.get(plugin).cloned()
    }

    /// O(path length). Requests cancellation. The worker publishes Cancelled after reaping.
    pub fn cancel(&self, plugin: &Path) -> bool {
        if let Some(active) = &self.state.lock().unwrap().active
            && active.path == plugin
        {
            active.cancelled.store(true, Ordering::Release);
            return true;
        }
        false
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        if let Some(active) = &self.state.lock().unwrap().active {
            active.cancelled.store(true, Ordering::Release);
        }
    }
}

fn publish(
    state: &mut State,
    path: PathBuf,
    outcome: Result<Option<Manifest>, Failure>,
    cancelled: bool,
    sandbox: sandbox::Report,
    launched: bool,
) {
    let status = if cancelled {
        Status::Cancelled
    } else {
        match outcome {
            Ok(Some(manifest)) => {
                state.quarantine.remove(&path);
                Status::Succeeded(Arc::new(manifest))
            }
            Ok(None) => Status::Cancelled,
            Err(Failure::Changed) => Status::Changed,
            Err(Failure::Exec { errno }) => Status::LaunchFailed { errno },
            Err(
                failure @ (Failure::SandboxSetup
                | Failure::SandboxStage { .. }
                | Failure::StagingLimit
                | Failure::StagingInvalid
                | Failure::StagingIo(_)
                | Failure::StagingDestinationIo(_)),
            ) => Status::PreparationFailed(failure),
            Err(failure) => {
                state.quarantine.insert(path.clone(), failure.clone());
                Status::Quarantined(failure)
            }
        }
    };
    state.outcomes.insert(
        path,
        Completion {
            status,
            sandbox,
            launched,
        },
    );
    state.active = None;
}

pub fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && path.file_name().is_some()
        && !path.components().any(|part| part == Component::ParentDir)
}

struct RunningChild(Child, bool);

impl RunningChild {
    fn pid(&self) -> Pid {
        Pid::from_raw(self.0.id() as i32).expect("positive child pid")
    }

    fn reap(&mut self) -> io::Result<ExitStatus> {
        // Keep the group's leader waitable until after signalling, so Linux
        // cannot recycle its PID while we are targeting the process group.
        let _ = kill_process_group(self.pid(), Signal::KILL);
        let _ = self.0.kill();
        loop {
            match self.0.wait() {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                result => {
                    self.1 = true;
                    return result;
                }
            }
        }
    }

    fn poll_exit(&mut self) -> Result<Option<ExitStatus>, Failure> {
        match waitid(
            WaitId::Pid(self.pid()),
            WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
        ) {
            Ok(Some(_)) => self
                .reap()
                .map(Some)
                .map_err(|error| Failure::ProcessIo(error.kind())),
            Ok(None) | Err(rustix::io::Errno::INTR) => Ok(None),
            Err(error) => Err(Failure::ProcessIo(io::Error::from(error).kind())),
        }
    }
}

impl Drop for RunningChild {
    fn drop(&mut self) {
        if !self.1 {
            let _ = self.reap();
        }
    }
}

fn nonblocking(pipe: &impl AsFd) -> Result<(), Failure> {
    let apply = || fcntl_setfl(pipe, fcntl_getfl(pipe)? | OFlags::NONBLOCK);
    apply().map_err(|error| Failure::ProcessIo(io::Error::from(error).kind()))
}

fn staging_failure(error: discovery::Error) -> Failure {
    match error {
        discovery::Error::Changed(_) | discovery::Error::IncompleteBundle(_) => Failure::Changed,
        discovery::Error::Depth(_) | discovery::Error::Entries | discovery::Error::TooLarge(_) => {
            Failure::StagingLimit
        }
        discovery::Error::Io { error, .. } => Failure::StagingIo(error.kind()),
        discovery::Error::StagingDestinationIo(error) => {
            Failure::StagingDestinationIo(error.kind())
        }
        discovery::Error::InvalidModuleInfo(_) | discovery::Error::UnsafeEntry(_) => {
            Failure::StagingInvalid
        }
    }
}

fn private_tempdir() -> Result<tempfile::TempDir, Failure> {
    tempfile::Builder::new()
        .prefix("xyn-scan-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()
        .map_err(|error| Failure::StartChild(error.kind()))
}

/// O(stdout + stderr) child output work, bounded by the two configured limits.
/// The timeout starts before spawn, and the worker checks it at least every poll.
fn run(
    scanner: &Path,
    policy: &sandbox::Config,
    limits: Limits,
    attempt: &Active,
    report: &mut sandbox::Report,
) -> Result<Option<Manifest>, Failure> {
    if attempt.cancelled.load(Ordering::Acquire) {
        return Ok(None);
    }
    let deadline = Instant::now()
        .checked_add(limits.timeout)
        .ok_or(Failure::Timeout)?;
    let scanner = scanner
        .canonicalize()
        .map_err(|error| Failure::StartChild(error.kind()))?;
    let work = private_tempdir()?;
    let staged = attempt
        .expected
        .map(|(expected, inspection)| {
            let dir = private_tempdir()?;
            let (path, hash) =
                discovery::stage(&attempt.path, dir.path(), inspection).map_err(staging_failure)?;
            if hash != expected {
                return Err(Failure::Changed);
            }
            Ok((dir, path))
        })
        .transpose()?;
    let path = staged
        .as_ref()
        .map_or(attempt.path.as_path(), |(_, path)| path);
    if attempt.cancelled.load(Ordering::Acquire) {
        return Ok(None);
    }
    if Instant::now() >= deadline {
        return Err(Failure::Timeout);
    }
    let command = policy.command(
        &scanner,
        Some(path),
        &[path.as_os_str().to_owned()],
        work.path(),
    );
    let mut execution = Execution::default();
    let result = run_command(
        command,
        deadline,
        limits,
        &attempt.cancelled,
        &attempt.pid,
        &mut execution,
    );
    *report = execution.sandbox;
    if result? {
        decode_manifest(&execution.stdout).map(Some)
    } else {
        Ok(None)
    }
}

fn check_config(
    scanner: &Path,
    limits: Limits,
    sandbox: &sandbox::Config,
) -> Result<(), ConfigError> {
    if !valid_path(scanner) {
        return Err(ConfigError::ScannerPath);
    }
    if limits.timeout.is_zero() || Instant::now().checked_add(limits.timeout).is_none() {
        return Err(ConfigError::Timeout);
    }
    if !(1..=MAX_OUTPUT_BYTES).contains(&limits.output_bytes) {
        return Err(ConfigError::OutputLimit);
    }
    if !sandbox.valid() {
        return Err(ConfigError::Sandbox);
    }
    Ok(())
}

/// Output from a supervised host tool. Each stream is capped independently.
#[derive(Debug, Default)]
pub struct Execution {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: Option<ExitStatus>,
    pub failure: Option<Failure>,
    pub sandbox: sandbox::Report,
}

/// Run a trusted installed tool with host-constructed arguments. An optional
/// artifact is staged, verified and appended as a single read-only input.
/// O(argument bytes + artifact inspection + captured output). Blocks the caller
/// and uses the scanner's process-group supervision, so call off the audio thread.
pub fn run_sandboxed(
    program: &Path,
    policy: &sandbox::Config,
    limits: Limits,
    args: &[OsString],
    artifact: Option<(&Path, discovery::ContentHash, discovery::Limits)>,
) -> Result<Execution, ConfigError> {
    check_config(program, limits, policy)?;
    let mut execution = Execution::default();
    execution.failure = (|| {
        let deadline = Instant::now()
            .checked_add(limits.timeout)
            .ok_or(Failure::Timeout)?;
        let program = program
            .canonicalize()
            .map_err(|e| Failure::StartChild(e.kind()))?;
        let work = private_tempdir()?;
        let mut args = args.to_vec();
        let staged = artifact
            .map(|(path, expected, inspection)| {
                if !valid_path(path) {
                    return Err(Failure::Changed);
                }
                let dir = private_tempdir()?;
                let (path, hash) =
                    discovery::stage(path, dir.path(), inspection).map_err(staging_failure)?;
                if hash != expected {
                    return Err(Failure::Changed);
                }
                args.push(path.as_os_str().to_owned());
                Ok((dir, path))
            })
            .transpose()?;
        if Instant::now() >= deadline {
            return Err(Failure::Timeout);
        }
        let command = policy.command(
            &program,
            staged.as_ref().map(|(_, path)| path.as_path()),
            &args,
            work.path(),
        );
        run_command(
            command,
            deadline,
            limits,
            &AtomicBool::new(false),
            &AtomicU32::new(0),
            &mut execution,
        )
    })()
    .err();
    Ok(execution)
}

fn run_command(
    mut command: Command,
    deadline: Instant,
    limits: Limits,
    cancelled: &AtomicBool,
    pid: &AtomicU32,
    execution: &mut Execution,
) -> Result<bool, Failure> {
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let (child, exec_channel) = sandbox::spawn(command)?;
    pid.store(child.id(), Ordering::Release);
    let mut child = RunningChild(child, false);
    let mut stdout = child.0.stdout.take().expect("stdout piped");
    let mut stderr = child.0.stderr.take().expect("stderr piped");
    nonblocking(&stdout)?;
    nonblocking(&stderr)?;
    let (mut out, mut err) = (0, 0);
    let mut header_len = None;
    let mut authorized = false;
    let result = loop {
        let was_cancelled = cancelled.load(Ordering::Acquire);
        let timed_out = Instant::now() >= deadline;
        let launcher_status = if !was_cancelled && !timed_out {
            match child.poll_exit() {
                Ok(status) => status,
                Err(error) => break Err(error),
            }
        } else {
            None
        };
        let err_read = read_available(
            &mut stderr,
            Output::Stderr,
            limits.output_bytes + sandbox::MAX_REPORT_BYTES,
            &mut err,
            |bytes| execution.stderr.extend_from_slice(bytes),
        );
        if header_len.is_none()
            && let Some(end) = execution
                .stderr
                .iter()
                .take(sandbox::MAX_REPORT_BYTES)
                .position(|&b| b == b'\n')
            && let Some(body) = execution.stderr[..end].strip_prefix(sandbox::PREFIX)
            && let Ok(parsed) = serde_json::from_slice(body)
        {
            execution.sandbox = parsed;
            header_len = Some(end + 1);
        }
        if was_cancelled {
            break Ok(false);
        }
        if timed_out {
            break Err(Failure::Timeout);
        }
        if let Some(stage) = execution.sandbox.setup_error {
            break Err(Failure::SandboxStage { stage });
        }
        if !authorized && launcher_status.is_none() {
            match sandbox::authorize(&exec_channel) {
                Ok(ready) => authorized = ready,
                Err(error) => break Err(error),
            }
        }
        if header_len.is_some_and(|len| err - len > limits.output_bytes)
            || matches!(err_read, Err(Failure::OutputOverflow { .. }))
        {
            break Err(Failure::OutputOverflow {
                stream: Output::Stderr,
                limit: limits.output_bytes,
            });
        }
        if let Err(error) = err_read {
            break Err(error);
        }
        if let Err(error) = read_available(
            &mut stdout,
            Output::Stdout,
            limits.output_bytes,
            &mut out,
            |bytes| execution.stdout.extend_from_slice(bytes),
        ) {
            break Err(error);
        }
        if let Some(launcher_status) = launcher_status {
            if !authorized
                || header_len.is_none()
                || execution.sandbox.process_isolation != sandbox::ProcessIsolation::Applied
                || execution.sandbox.network != sandbox::Enforcement::Applied
                || !launcher_status.success()
            {
                break Err(Failure::SandboxSetup);
            }
            let (status, errno) = match sandbox::worker_status(&exec_channel) {
                Ok(status) => status,
                Err(error) => break Err(error),
            };
            execution.status = Some(status);
            break if let Some(errno) = errno {
                Err(Failure::Exec { errno })
            } else if let Some(signal) = status.signal() {
                Err(Failure::Crash { signal })
            } else if let Some(code) = status.code().filter(|code| *code != 0) {
                Err(Failure::BadExit { code })
            } else {
                Ok(true)
            };
        }
        thread::sleep(POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())));
    };
    if let Some(len) = header_len {
        execution.stderr.drain(..len);
    }
    execution.stderr.truncate(limits.output_bytes);
    result
}

fn read_available(
    pipe: &mut impl Read,
    stream: Output,
    limit: usize,
    used: &mut usize,
    mut on_bytes: impl FnMut(&[u8]),
) -> Result<(), Failure> {
    let mut buffer = [0; 8192];
    loop {
        let max_read = buffer.len().min(limit - *used + 1);
        match pipe.read(&mut buffer[..max_read]) {
            Ok(0) => return Ok(()),
            Ok(count) if count > limit - *used => {
                on_bytes(&buffer[..limit - *used]);
                *used = limit;
                return Err(Failure::OutputOverflow { stream, limit });
            }
            Ok(count) => {
                *used += count;
                on_bytes(&buffer[..count]);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Failure::ProcessIo(e.kind())),
        }
    }
}

fn decode_manifest(bytes: &[u8]) -> Result<Manifest, Failure> {
    let shape: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| Failure::BadManifest)?;
    if !shape.is_object()
        || !shape["parameters"]
            .as_array()
            .is_some_and(|parameters| parameters.iter().all(serde_json::Value::is_object))
    {
        return Err(Failure::BadManifest);
    }
    let manifest: Manifest = serde_json::from_slice(bytes).map_err(|_| Failure::BadManifest)?;
    valid_manifest(&manifest)
        .then_some(manifest)
        .ok_or(Failure::BadManifest)
}

pub fn valid_manifest(manifest: &Manifest) -> bool {
    let valid_text = |s: &str| {
        !s.trim().is_empty()
            && s.len() <= MAX_MANIFEST_TEXT_BYTES
            && !s.chars().any(char::is_control)
    };
    let strings = [
        &manifest.vendor,
        &manifest.name,
        &manifest.uid,
        &manifest.version,
    ];
    let mut ids = HashSet::new();
    let mut port_ids = HashSet::new();
    !(strings.into_iter().any(|s| !valid_text(s))
        || manifest.parameters.iter().any(|p| {
            !valid_text(&p.id)
                || !valid_text(&p.name)
                || !ids.insert(&p.id)
                || !p.min.is_finite()
                || !p.max.is_finite()
                || !p.default.is_finite()
                || p.min > p.default
                || p.default > p.max
        })
        || manifest.ports.len() > MAX_MANIFEST_PORTS
        || manifest.ports.iter().any(|port| {
            !valid_text(&port.id)
                || !valid_text(&port.name)
                || !port_ids.insert((port.direction, std::mem::discriminant(&port.kind), &port.id))
                || matches!(port.kind, PortKind::Audio { channels } if !(1..=MAX_PORT_CHANNELS).contains(&channels))
        }))
}

#[cfg(test)]
mod publication_tests {
    use super::*;

    #[test]
    fn accepted_cancel_wins_over_timeout_during_publication() {
        let path = PathBuf::from("/fixture/hanging.clap");
        for prior in [None, Some(Failure::BadManifest)] {
            let supervisor =
                Supervisor::new(PathBuf::from("/fixture/scanner"), Limits::default()).unwrap();
            let cancelled = Arc::new(AtomicBool::new(false));
            {
                let mut state = supervisor.state.lock().unwrap();
                state.active = Some(Active {
                    path: path.clone(),
                    cancelled: cancelled.clone(),
                    pid: Arc::default(),
                    expected: None,
                });
                if let Some(reason) = &prior {
                    state.quarantine.insert(path.clone(), reason.clone());
                }
            }
            // The child outcome is known, but the worker has yet to publish it.
            let result = Err(Failure::Timeout);
            assert!(supervisor.cancel(&path));
            {
                let mut state = supervisor.state.lock().unwrap();
                publish(
                    &mut state,
                    path.clone(),
                    result,
                    cancelled.load(Ordering::Acquire),
                    sandbox::Report::default(),
                    true,
                );
            }
            assert_eq!(supervisor.status(&path), Some(Status::Cancelled));
            assert!(supervisor.result(&path).unwrap().launched);
            assert_eq!(supervisor.quarantine_reason(&path), prior);
        }
    }
}
