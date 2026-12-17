//! Control-thread project storage with descriptor-relative, symlink-free lookup.

mod bundle;
mod render;
pub(crate) use bundle::valid_hash;
pub use bundle::{AssetStatus, BundleAsset, SnapshotInfo};

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{
    AtFlags, FileType, FlockOperation, Mode, OFlags, flock, mkdirat, open, openat, renameat,
    statat, unlinkat,
};
use rustix::io::Errno;
use sha2::{Digest, Sha256};
use xyn_protocol::MAX_MESSAGE_BYTES;

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const TEMP_PREFIX: &str = ".xyn-save-";
const LOCK_DIRECTORY: &str = ".xyn-locks";
const JOURNAL_DIRECTORY: &str = ".xyn-journals";
const MAX_ASSET_BYTES: u64 = 1 << 30;
const LEGACY_CONTENT_BYTES: usize = 2 * 1024 * 1024;
const EMPTY_SCENE_FIELDS_BYTES: usize = b",\"scenes\":{},\"sceneOrder\":[]".len();

/// Canonical content budget with space for the fixed scene fields,
/// excluding fixed-width note IDs.
pub const MAX_CHECKPOINT_BYTES: usize = LEGACY_CONTENT_BYTES + EMPTY_SCENE_FIELDS_BYTES;
/// Each legacy note needs more bytes than its stable ID adds. Doubling the
/// content ceiling covers all note IDs, with 256 bytes for the envelope.
pub const MAX_CHECKPOINT_FILE_BYTES: usize =
    2 * LEGACY_CONTENT_BYTES + EMPTY_SCENE_FIELDS_BYTES + 256;
pub(crate) const MAX_JOURNAL_BYTES: usize = 32 * MAX_MESSAGE_BYTES;

/// Host-supplied storage accessed only by the control thread. Implementations
/// must enforce their project root and publish replacements atomically.
pub trait ProjectStore: std::fmt::Debug + Send {
    fn read(&mut self, path: &str) -> io::Result<Vec<u8>>;
    fn write_atomic(&mut self, path: &str, bytes: &[u8]) -> io::Result<()>;

    /// Host-selected absolute asset base for the engine's control thread.
    fn asset_root(&self) -> Option<&Path> {
        None
    }

    /// Clone an anchored project root for a background export worker.
    fn render_store(&self) -> io::Result<RootedProjectStore> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "project storage does not support offline export",
        ))
    }

    /// Check a registered asset from the configured root.
    fn verify_asset(&self, _path: &str, _sha256: &str) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "project storage does not support asset verification",
        ))
    }

    /// Verify an asset without exceeding the caller's aggregate byte budget.
    fn verify_asset_bounded(
        &self,
        _path: &str,
        _sha256: &str,
        _remaining: &mut u64,
    ) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "project storage does not support bounded asset verification",
        ))
    }

    /// Atomically publish a new directory with an environment and verified sources.
    fn create_bundle(
        &self,
        _path: &str,
        _checkpoint: &[u8],
        _environment: &[u8],
        _assets: &[BundleAsset],
    ) -> io::Result<()> {
        Err(bundle_unsupported())
    }

    /// Inspect an asset under the caller's shared hashing budget.
    fn audit_asset(
        &self,
        _path: &str,
        _hash: &str,
        _remaining: &mut u64,
    ) -> io::Result<AssetStatus> {
        Err(bundle_unsupported())
    }

    /// Attach one project. For write access, hold exclusive ownership until the returned
    /// handle is dropped. WouldBlock denotes a live writer and AlreadyExists a stale marker
    /// that requires explicit takeover. The handle must remain anchored to the selected path.
    fn attach(
        &mut self,
        _path: &str,
        _read_only: bool,
        _take_over_stale_lock: bool,
    ) -> io::Result<Box<dyn ProjectFileAccess>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "project storage does not support journal and lock access",
        ))
    }
}

/// A project checkpoint and its sidecars. Writes must be refused in read-only mode.
pub trait ProjectFileAccess: std::fmt::Debug + Send {
    fn is_bundle(&self) -> bool {
        false
    }

    /// Read at most `MAX_CHECKPOINT_FILE_BYTES` of checkpoint data.
    fn read_checkpoint(&self) -> io::Result<Vec<u8>>;
    /// Return at most 32 MiB plus one byte to detect an oversized tail.
    fn read_journal(&self) -> io::Result<Vec<u8>>;
    /// Atomically publish the checkpoint and sync its parent before reporting success.
    fn replace_checkpoint(&self, bytes: &[u8]) -> io::Result<()>;
    /// Verify the expected length, append the record, and sync it before reporting success.
    fn append_journal(&self, expected_len: usize, bytes: &[u8]) -> io::Result<()>;
    fn truncate_journal(&self, len: usize) -> io::Result<()>;
    fn snapshot_create(&self, _info: &SnapshotInfo, _checkpoint: &[u8]) -> io::Result<()> {
        Err(bundle_unsupported())
    }
    fn snapshot_list(&self) -> io::Result<Vec<SnapshotInfo>> {
        Err(bundle_unsupported())
    }
    fn snapshot_read(&self, _name: &str) -> io::Result<Vec<u8>> {
        Err(bundle_unsupported())
    }
    fn replace_environment(&self, _bytes: &[u8]) -> io::Result<()> {
        Err(bundle_unsupported())
    }
}

/// The allowed project root is held open for the lifetime of the store.
#[derive(Debug)]
pub struct RootedProjectStore {
    root: File,
    root_path: PathBuf,
}

impl RootedProjectStore {
    /// Open an existing host-selected directory. Clients cannot change the root.
    pub fn new(root: &Path) -> io::Result<Self> {
        Ok(Self {
            root: open(root, DIRECTORY, Mode::empty())?.into(),
            root_path: root.canonicalize()?,
        })
    }

    /// O(path length) traversal, opening each component without following links.
    fn parent<'a>(&self, path: &'a str) -> io::Result<(File, &'a str)> {
        validate_path(path)?;
        let mut folder = self.root.try_clone()?;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                return Ok((folder, part));
            }
            folder = openat(&folder, part, DIRECTORY, Mode::empty())
                .map_err(path_error)?
                .into();
        }
        unreachable!("validated path has at least one component")
    }

    /// O(path length + bytes written). The destination remains intact until rename.
    fn publish(
        &self,
        path: &str,
        bytes: &[u8],
        before_rename: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let (dir, name) = self.parent(path)?;
        publish_to(&dir, name, bytes, before_rename)
    }
}

impl ProjectStore for RootedProjectStore {
    fn asset_root(&self) -> Option<&Path> {
        Some(&self.root_path)
    }
    fn render_store(&self) -> io::Result<RootedProjectStore> {
        Ok(Self {
            root: self.root.try_clone()?,
            root_path: self.root_path.clone(),
        })
    }

    /// O(path length + file size) with the checkpoint file limit.
    fn read(&mut self, path: &str) -> io::Result<Vec<u8>> {
        bundle::checkpoint_path(path)?;
        let (dir, name) = self.parent(path)?;
        read_checkpoint(&dir, name)
    }

    fn write_atomic(&mut self, path: &str, bytes: &[u8]) -> io::Result<()> {
        bundle::checkpoint_path(path)?;
        self.publish(path, bytes, || Ok(()))
    }

    /// O(path length + file bytes) with bounded memory and no symlink traversal.
    fn verify_asset(&self, path: &str, sha256: &str) -> io::Result<()> {
        let mut remaining = MAX_ASSET_BYTES;
        match self.verify_asset_bounded(path, sha256, &mut remaining) {
            Err(err) if err.kind() == io::ErrorKind::FileTooLarge => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "asset exceeds 1 GiB",
            )),
            result => result,
        }
    }

    /// O(path length + remaining bytes). A single extra byte detects growth.
    fn verify_asset_bounded(
        &self,
        path: &str,
        sha256: &str,
        remaining: &mut u64,
    ) -> io::Result<()> {
        let (parent, name) = self.parent(path)?;
        verify_file_bounded(
            open_regular(&parent, name, OFlags::RDONLY)?,
            sha256,
            remaining,
        )
    }

    fn create_bundle(
        &self,
        path: &str,
        checkpoint: &[u8],
        environment: &[u8],
        assets: &[BundleAsset],
    ) -> io::Result<()> {
        self.publish_bundle(path, checkpoint, environment, assets)
    }

    fn audit_asset(&self, path: &str, hash: &str, remaining: &mut u64) -> io::Result<AssetStatus> {
        self.inspect_asset(path, hash, remaining)
    }

    /// O(path length), using a nonblocking lock in a sibling directory.
    fn attach(
        &mut self,
        path: &str,
        read_only: bool,
        take_over_stale_lock: bool,
    ) -> io::Result<Box<dyn ProjectFileAccess>> {
        bundle::checkpoint_path(path)?;
        let (dir, name) = self.parent(path)?;
        let is_bundle = match statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => match FileType::from_raw_mode(stat.st_mode) {
                FileType::RegularFile => false,
                FileType::Directory if name.ends_with(".xyn") && name != ".xyn" => true,
                _ => return Err(untrusted_path()),
            },
            Err(Errno::NOENT) => false,
            Err(err) => return Err(path_error(err)),
        };
        let (dir, name) = if is_bundle {
            let bundle_dir = bundle::bundle_directory(&dir, name)?;
            let _ = bundle::history_directory(&bundle_dir)?;
            let _ = bundle::bundle_directory(&bundle_dir, "assets")?;
            let _ = open_regular(&bundle_dir, "environment.lock.json", OFlags::RDONLY)?;
            (bundle_dir, "project.json")
        } else {
            (dir, name)
        };
        check_destination(&dir, name)?;
        let lock = if read_only {
            None
        } else {
            Some(WriterLock::acquire(&dir, name, take_over_stale_lock)?)
        };
        Ok(Box::new(RootedProject {
            dir,
            name: name.into(),
            lock,
            is_bundle,
        }))
    }
}

/// O(remaining bytes). Charge the bytes read even if the digest differs.
fn verify_file_bounded(file: File, sha256: &str, remaining: &mut u64) -> io::Result<()> {
    let limit = (*remaining).min(MAX_ASSET_BYTES);
    let too_large = || {
        io::Error::new(
            io::ErrorKind::FileTooLarge,
            "asset exceeds verification byte budget",
        )
    };
    if file.metadata()?.len() > limit {
        return Err(too_large());
    }
    let mut input = file.take(limit);
    let mut digest = Sha256::new();
    let count = io::copy(&mut input, &mut digest)?;
    *remaining -= count;
    if count == limit && input.into_inner().read(&mut [0])? != 0 {
        return Err(too_large());
    }
    if format!("{:x}", digest.finalize()) != sha256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "asset SHA-256 does not match",
        ));
    }
    Ok(())
}

/// O(bytes written). The destination remains intact until the synchronized rename.
fn publish_to(
    dir: &File,
    name: &str,
    bytes: &[u8],
    before_rename: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    if bytes.len() > MAX_CHECKPOINT_FILE_BYTES {
        return Err(oversized());
    }
    check_destination(dir, name)?;
    let (mut temp, mut file) = TemporaryFile::create(dir)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    before_rename()?;
    renameat(dir, temp.name.as_str(), dir, name)?;
    temp.published = true;
    dir.sync_all()
}

fn check_destination(dir: &File, name: &str) -> io::Result<()> {
    match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile => Ok(()),
        Ok(_) => Err(untrusted_path()),
        Err(Errno::NOENT) => Ok(()),
        Err(err) => Err(path_error(err)),
    }
}

/// O(file bytes) up to the checkpoint file limit plus one byte.
fn read_checkpoint(dir: &File, name: &str) -> io::Result<Vec<u8>> {
    let file = open_regular(dir, name, OFlags::RDONLY)?;
    let mut bytes = Vec::new();
    file.take(MAX_CHECKPOINT_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_CHECKPOINT_FILE_BYTES {
        return Err(oversized());
    }
    Ok(bytes)
}

#[derive(Debug)]
struct RootedProject {
    dir: File,
    name: String,
    lock: Option<WriterLock>,
    is_bundle: bool,
}

impl RootedProject {
    fn require_writer(&self) -> io::Result<()> {
        if self.lock.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "project opened read-only",
            ));
        }
        Ok(())
    }

    fn journal_folder(&self, create: bool) -> io::Result<File> {
        if self.is_bundle {
            bundle::history_directory(&self.dir)
        } else {
            sidecar_directory(&self.dir, JOURNAL_DIRECTORY, create)
        }
    }

    fn journal_name(&self) -> &str {
        if self.is_bundle {
            "journal"
        } else {
            &self.name
        }
    }

    fn require_bundle(&self) -> io::Result<()> {
        if !self.is_bundle {
            return Err(bundle_unsupported());
        }
        Ok(())
    }
}

impl ProjectFileAccess for RootedProject {
    fn is_bundle(&self) -> bool {
        self.is_bundle
    }

    fn read_checkpoint(&self) -> io::Result<Vec<u8>> {
        read_checkpoint(&self.dir, &self.name)
    }

    fn read_journal(&self) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let opened = self
            .journal_folder(false)
            .and_then(|dir| open_sidecar(&dir, self.journal_name(), OFlags::RDONLY));
        match opened {
            Ok(file) => {
                file.take(MAX_JOURNAL_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(bytes)
    }

    fn replace_checkpoint(&self, bytes: &[u8]) -> io::Result<()> {
        self.require_writer()?;
        publish_to(&self.dir, &self.name, bytes, || Ok(()))
    }

    fn append_journal(&self, expected_len: usize, bytes: &[u8]) -> io::Result<()> {
        self.require_writer()?;
        let folder = self.journal_folder(true)?;
        let mut file = open_sidecar(
            &folder,
            self.journal_name(),
            OFlags::WRONLY | OFlags::APPEND | OFlags::CREATE,
        )?;
        if file.metadata()?.len() != expected_len as u64 {
            return Err(io::Error::other("journal length changed"));
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        if expected_len == 0 {
            folder.sync_all()?;
        }
        Ok(())
    }

    fn truncate_journal(&self, len: usize) -> io::Result<()> {
        self.require_writer()?;
        let opened = self
            .journal_folder(false)
            .and_then(|dir| open_sidecar(&dir, self.journal_name(), OFlags::WRONLY));
        match opened {
            Ok(file) => {
                if file.metadata()?.len() < len as u64 {
                    return Err(io::Error::other("journal length changed"));
                }
                file.set_len(len as u64)?;
                file.sync_all()
            }
            Err(error) if len == 0 && error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
    fn snapshot_create(&self, info: &SnapshotInfo, checkpoint: &[u8]) -> io::Result<()> {
        self.require_writer()?;
        self.require_bundle()?;
        bundle::create_snapshot(&self.dir, info, checkpoint)
    }

    fn snapshot_list(&self) -> io::Result<Vec<SnapshotInfo>> {
        self.require_bundle()?;
        bundle::list_snapshots(&self.dir)
    }

    fn snapshot_read(&self, name: &str) -> io::Result<Vec<u8>> {
        self.require_bundle()?;
        bundle::read_snapshot(&self.dir, name)
    }

    fn replace_environment(&self, bytes: &[u8]) -> io::Result<()> {
        self.require_bundle()?;
        self.require_writer()?;
        publish_to(&self.dir, "environment.lock.json", bytes, || Ok(()))
    }
}

fn sidecar_directory(parent: &File, name: &str, create: bool) -> io::Result<File> {
    if create {
        match mkdirat(parent, name, Mode::RUSR | Mode::WUSR | Mode::XUSR) {
            Ok(()) => parent.sync_all()?,
            Err(Errno::EXIST) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let folder = File::from(openat(parent, name, DIRECTORY, Mode::empty()).map_err(path_error)?);
    if folder.metadata()?.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "project sidecar directory must be private",
        ));
    }
    Ok(folder)
}

fn open_regular(dir: &File, name: &str, flags: OFlags) -> io::Result<File> {
    let flags = flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(openat(dir, name, flags, Mode::RUSR | Mode::WUSR).map_err(path_error)?);
    if !file.metadata()?.is_file() {
        return Err(untrusted_path());
    }
    Ok(file)
}

fn open_sidecar(dir: &File, name: &str, flags: OFlags) -> io::Result<File> {
    let file = open_regular(dir, name, flags)?;
    let metadata = file.metadata()?;
    if metadata.nlink() != 1 || metadata.mode() & 0o077 != 0 {
        return Err(untrusted_path());
    }
    Ok(file)
}

#[derive(Debug)]
struct WriterLock(File);

impl WriterLock {
    fn acquire(parent: &File, name: &str, takeover: bool) -> io::Result<Self> {
        let directory = sidecar_directory(parent, LOCK_DIRECTORY, true)?;
        let mut file = open_sidecar(&directory, name, OFlags::RDWR | OFlags::CREATE)?;
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {}
            Err(Errno::WOULDBLOCK) => {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "project has an active writer; open with readOnly to inspect it",
                ));
            }
            Err(error) => return Err(error.into()),
        }
        let initialized = (|| {
            if file.metadata()?.len() != 0 && !takeover {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "project lock is stale; explicitly set takeOverStaleLock to recover it",
                ));
            }
            // An empty file marks a clean close. Hold the lock on this inode throughout
            // the session, including marker updates, and never unlink the lock file.
            let marker = format!("pid {}\n", std::process::id());
            file.write_all(marker.as_bytes())?;
            file.set_len(marker.len() as u64)?;
            file.sync_all()?;
            directory.sync_all()?;
            Ok(())
        })();
        if let Err(err) = initialized {
            // Even a probe that rejects a stale marker temporarily owns the flock.
            let _ = flock(&file, FlockOperation::Unlock);
            return Err(err);
        }
        Ok(Self(file))
    }
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        if self.0.set_len(0).is_ok() {
            let _ = self.0.sync_all();
        }
        // Release the open-file-description lock even if a forked process still
        // has an inherited descriptor pending exec.
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

const MAX_PATH_BYTES: usize = 4096;

pub(crate) fn validate_path(path: &str) -> io::Result<()> {
    if path.len() > MAX_PATH_BYTES
        || path.contains('\0')
        || path.split('/').any(|part| {
            matches!(
                part,
                "" | "." | ".." | ".xyn-daemon" | LOCK_DIRECTORY | JOURNAL_DIRECTORY
            ) || part.starts_with(TEMP_PREFIX)
                || bundle::reserved_path(part)
        })
    {
        return Err(untrusted_path());
    }
    Ok(())
}

fn path_error(err: Errno) -> io::Error {
    if matches!(err, Errno::LOOP | Errno::NOTDIR) {
        untrusted_path()
    } else {
        err.into()
    }
}

fn untrusted_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "expected a relative project path with no symlinks or traversal",
    )
}

fn bundle_unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "operation requires a project bundle",
    )
}

fn oversized() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "project file exceeds size limit",
    )
}

struct TemporaryFile<'a> {
    directory: &'a File,
    name: String,
    published: bool,
}

impl<'a> TemporaryFile<'a> {
    fn create(directory: &'a File) -> io::Result<(Self, File)> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        for _ in 0..32 {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("{TEMP_PREFIX}{}-{serial}", std::process::id());
            match openat(directory, name.as_str(), flags, Mode::RUSR | Mode::WUSR) {
                Ok(file) => {
                    return Ok((
                        Self {
                            directory,
                            name,
                            published: false,
                        },
                        file.into(),
                    ));
                }
                Err(Errno::EXIST) => continue,
                Err(err) => return Err(err.into()),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not reserve a temporary project file",
        ))
    }
}

impl Drop for TemporaryFile<'_> {
    fn drop(&mut self) {
        if !self.published {
            let _ = unlinkat(self.directory, self.name.as_str(), AtFlags::empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn dropping_writer_unlocks_even_with_inherited_descriptor_open() {
        let path = std::env::temp_dir().join(format!("xyn-writer-drop-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let parent = File::open(&path).unwrap();
        let writer = WriterLock::acquire(&parent, "project.json", false).unwrap();
        // A duplicated descriptor and a descriptor inherited during fork own the
        // same open file description and keep its flock alive until explicit unlock.
        let inherited = writer.0.try_clone().unwrap();
        drop(writer);
        let reopened = WriterLock::acquire(&parent, "project.json", false);
        drop(inherited);
        fs::remove_dir_all(path).unwrap();
        assert!(reopened.is_ok(), "{reopened:?}");
    }

    #[test]
    fn relative_path_byte_limit() {
        let path = "a/".repeat(MAX_PATH_BYTES / 2 - 1) + "ab";
        assert!(validate_path(&path).is_ok());
        assert_eq!(
            validate_path(&(path + "c")).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn interruption_after_temp_sync_preserves_the_previous_file() {
        let root = std::env::temp_dir().join(format!("xyn-save-crash-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let mut store = RootedProjectStore::new(&root).unwrap();
        let previous = b"{\"schemaVersion\":1,\"project\":{\"tracks\":{},\"routes\":{}}}";
        store.write_atomic("project.json", previous).unwrap();

        let interrupted = store.publish("project.json", b"replacement", || {
            let temp = fs::read_dir(&root)
                .unwrap()
                .map(|entry| entry.unwrap())
                .find(|entry| entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX))
                .expect("synced temporary file exists");
            assert_eq!(fs::read(temp.path()).unwrap(), b"replacement");
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "simulated interruption before rename",
            ))
        });
        assert_eq!(interrupted.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(store.read("project.json").unwrap(), previous);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_file(root.join("project.json")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
