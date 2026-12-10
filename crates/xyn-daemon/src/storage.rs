use std::{
    fs::{self, DirBuilder, File},
    io,
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt},
    path::Path,
    time::{Duration, Instant},
};

use rustix::{
    fs::{FlockOperation, Mode, OFlags, flock, open, openat},
    io::Errno,
    net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with},
    process::geteuid,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use xyn_control::{
    EngineControl, Session,
    storage::{ProjectStore, RootedProjectStore},
    unix::LocalListener,
};
use xyn_protocol::ErrorCode;

use crate::{DaemonConfig, DaemonError};

const ACTIVE: &str = "active.json";
const CHECKPOINT_EDITS: usize = 256;
const CHECKPOINT_TIME: Duration = Duration::from_secs(5);
const CHECKPOINT_RETRY: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Attachment {
    path: String,
    read_only: bool,
}

pub(super) struct Lifecycle {
    _journal_lock: File,
    _listener_lock: File,
    state_store: RootedProjectStore,
    last: Option<Attachment>,
    dirty_since: Option<Instant>,
    checkpoint_retry_at: Option<Instant>,
}

impl Lifecycle {
    pub(super) fn start(config: &DaemonConfig) -> Result<Self, DaemonError> {
        let journal = private_directory(&config.journal_dir)?;
        let journal_lock = lock(&journal, "writer.lock", "journal writer lock")?;
        let runtime = private_directory(&config.runtime_dir)?;
        let listener_lock = lock(&runtime, "listener.lock", "runtime listener lock")?;
        let mut state_store = RootedProjectStore::new(&config.journal_dir)?;
        let last = match state_store.read(ACTIVE) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            _journal_lock: journal_lock,
            _listener_lock: listener_lock,
            state_store,
            last,
            dirty_since: None,
            checkpoint_retry_at: None,
        })
    }

    /// O(checkpoint and journal bytes + model validation and replay).
    pub(super) fn restore<E: EngineControl>(
        &self,
        session: &mut Session<E>,
    ) -> Result<(), DaemonError> {
        if let Some(attachment) = &self.last {
            let result = session
                .recover_attached_project(&attachment.path, attachment.read_only)
                .map_err(|err| match err.code {
                    ErrorCode::ProjectLocked => DaemonError::AlreadyRunning(err.message),
                    _ => DaemonError::Project(err),
                })?;
            Self::log_warning(result.as_ref());
        }
        Ok(())
    }

    /// O(path bytes) for the comparison. Save a changed attachment before its acknowledgment.
    pub(super) fn remember<E: EngineControl>(&mut self, session: &Session<E>) -> io::Result<()> {
        let current = session.attached_project();
        let previous = self.last.as_ref().map(|a| (a.path.as_str(), a.read_only));
        if current != previous {
            let attachment = current.map(|(path, read_only)| Attachment {
                path: path.into(),
                read_only,
            });
            self.state_store
                .write_atomic(ACTIVE, &serde_json::to_vec(&attachment)?)?;
            self.last = attachment;
            self.dirty_since = None;
            self.checkpoint_retry_at = None;
        }
        Ok(())
    }

    /// The control thread calls this between requests. Only dirty writable
    /// attachments can checkpoint, and failures are retried at a bounded rate.
    pub(super) fn poll_checkpoint<E: EngineControl>(&mut self, session: &mut Session<E>) {
        let records = session.attached_journal_records();
        let cleanup_pending = session.attached_checkpoint_cleanup_pending();
        if records == 0 && !cleanup_pending {
            self.dirty_since = None;
            self.checkpoint_retry_at = None;
            return;
        }
        let now = Instant::now();
        let since = *self.dirty_since.get_or_insert(now);
        if !cleanup_pending
            && records < CHECKPOINT_EDITS
            && now.duration_since(since) < CHECKPOINT_TIME
        {
            return;
        }
        if self.checkpoint_retry_at.is_some_and(|retry| now < retry) {
            return;
        }
        match self.save(session) {
            Ok(()) => {
                self.dirty_since = None;
                self.checkpoint_retry_at = None;
            }
            Err(err) => {
                let warning = format!("automatic checkpoint failed: {err}");
                eprintln!("xynd: {warning}");
                session.report_checkpoint_warning(&warning);
                self.checkpoint_retry_at = Some(Instant::now() + CHECKPOINT_RETRY);
            }
        }
    }

    pub(super) fn save<E: EngineControl>(
        &mut self,
        session: &mut Session<E>,
    ) -> Result<(), DaemonError> {
        let result = session
            .save_attached_project()
            .map_err(DaemonError::Project)?;
        Self::log_warning(result.as_ref());
        // A missing remembered checkpoint leaves no live handle. Retain
        // its name unless a client explicitly changes the attachment.
        if session.attached_project().is_some() {
            self.remember(session)?;
        }
        if let Some(warning) = result
            .as_ref()
            .and_then(|value| value["journalWarning"].as_str())
        {
            return Err(io::Error::other(warning).into());
        }
        Ok(())
    }

    fn log_warning(result: Option<&Value>) {
        if let Some(warning) = result.and_then(|value| value["journalWarning"].as_str()) {
            eprintln!("xynd: {warning}");
        }
    }
}

fn private_directory(path: &Path) -> io::Result<File> {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let directory: File = open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?
    .into();
    let metadata = directory.metadata()?;
    if metadata.mode() & 0o777 != 0o700 || metadata.uid() != geteuid().as_raw() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} must be an owner-only (0700) directory", path.display()),
        ));
    }
    Ok(directory)
}

fn lock(directory: &File, name: &str, label: &str) -> Result<File, DaemonError> {
    let file: File = openat(
        directory,
        name,
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )
    .map_err(io::Error::from)?
    .into();
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.nlink() != 1
        || metadata.mode() & 0o777 != 0o600
        || metadata.uid() != geteuid().as_raw()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{label} must be an owner-only regular file"),
        )
        .into());
    }
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(file),
        Err(Errno::WOULDBLOCK) => Err(DaemonError::AlreadyRunning(label.into())),
        Err(error) => Err(io::Error::from(error).into()),
    }
}

/// Recover only an owned socket that positively refused a nonblocking connect.
/// The runtime lock spans probing, binding and the lifetime of the listener.
pub(super) fn bind(runtime: &Path) -> Result<LocalListener, DaemonError> {
    let in_use = match LocalListener::bind(runtime) {
        Ok(listener) => return Ok(listener),
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => error,
        Err(error) => return Err(error.into()),
    };
    let path = runtime.join("control.sock");
    let before = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(LocalListener::bind(runtime)?);
        }
        Err(error) => return Err(error.into()),
    };
    if !before.file_type().is_socket() || before.uid() != geteuid().as_raw() {
        return Err(io::Error::new(
            in_use.kind(),
            format!("refusing to replace {}", path.display()),
        )
        .into());
    }
    let probe = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )
    .map_err(io::Error::from)?;
    let addr = SocketAddrUnix::new(&path).map_err(io::Error::from)?;
    match connect(&probe, &addr) {
        Ok(()) | Err(Errno::AGAIN | Errno::INPROGRESS | Errno::ALREADY) => {
            return Err(DaemonError::AlreadyRunning(path.display().to_string()));
        }
        Err(Errno::NOENT) => return Ok(LocalListener::bind(runtime)?),
        Err(Errno::CONNREFUSED) => {}
        Err(error) => return Err(io::Error::from(error).into()),
    }
    let current = fs::symlink_metadata(&path)?;
    if !current.file_type().is_socket()
        || (before.dev(), before.ino()) != (current.dev(), current.ino())
    {
        return Err(DaemonError::AlreadyRunning(path.display().to_string()));
    }
    fs::remove_file(path)?;
    Ok(LocalListener::bind(runtime)?)
}
