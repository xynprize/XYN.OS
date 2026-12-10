use super::*;
use rustix::fs::{Dir, RenameFlags, fchmod, renameat_with};

const SNAPSHOT_PREFIX: &str = ".xyn-snapshot-";
const BUNDLE_HISTORY: &str = "history";
const MAX_SNAPSHOTS: usize = 256;
const MAX_AUDIT_SIBLINGS: usize = 4096;

#[derive(Debug)]
pub struct BundleAsset {
    pub sha256: String,
    pub source: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AssetStatus {
    Present,
    Changed,
    Missing,
    Unverified,
    Moved(String),
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnapshotInfo {
    pub name: String,
    pub revision: u64,
    pub created_unix_seconds: u64,
}

pub(crate) fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn reserved_path(name: &str) -> bool {
    name.starts_with(SNAPSHOT_PREFIX)
}

pub(super) fn checkpoint_path(path: &str) -> io::Result<()> {
    // Bundle internals are addressed through an anchored bundle handle only.
    if path
        .split('/')
        .rev()
        .skip(1)
        .any(|part| part.ends_with(".xyn"))
    {
        return Err(untrusted_path());
    }
    Ok(())
}

pub(super) fn bundle_directory(parent: &File, name: &str) -> io::Result<File> {
    openat(parent, name, DIRECTORY, Mode::empty())
        .map(Into::into)
        .map_err(path_error)
}

pub(super) fn history_directory(dir: &File) -> io::Result<File> {
    bundle_directory(dir, BUNDLE_HISTORY)
}

impl RootedProjectStore {
    /// O(path + metadata + asset bytes) with a fixed-size copy buffer.
    pub(super) fn publish_bundle(
        &self,
        path: &str,
        checkpoint: &[u8],
        environment: &[u8],
        assets: &[BundleAsset],
    ) -> io::Result<()> {
        checkpoint_path(path)?;
        let (parent, name) = self.parent(path)?;
        if !name.ends_with(".xyn") || name == ".xyn" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bundle path must end in .xyn",
            ));
        }
        let staged = StagedDirectory::new(&parent)?;
        let assets_dir = create_directory(&staged.dir, "assets")?;
        let history = create_directory(&staged.dir, BUNDLE_HISTORY)?;
        for asset in assets {
            if !valid_hash(&asset.sha256) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid asset digest",
                ));
            }
            let (parent, name) = self.parent(&asset.source)?;
            let input = open_regular(&parent, name, OFlags::RDONLY)?;
            let mut output: File = openat(
                &assets_dir,
                asset.sha256.as_str(),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                Mode::RUSR | Mode::WUSR,
            )?
            .into();
            copy_asset(input, &mut output, &asset.sha256)?;
            output.sync_all()?;
        }
        assets_dir.sync_all()?;
        history.sync_all()?;
        publish_to(&staged.dir, "project.json", checkpoint, || Ok(()))?;
        publish_to(&staged.dir, "environment.lock.json", environment, || Ok(()))?;
        staged.publish(name)
    }

    /// O(bytes verified + at most 4096 sibling entries when looking for a moved file).
    pub(super) fn inspect_asset(
        &self,
        path: &str,
        hash: &str,
        remaining: &mut u64,
    ) -> io::Result<AssetStatus> {
        match self.verify_asset_bounded(path, hash, remaining) {
            Ok(()) => return Ok(AssetStatus::Present),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                return Ok(AssetStatus::Changed);
            }
            Err(error) if error.kind() == io::ErrorKind::FileTooLarge => {
                return Ok(AssetStatus::Unverified);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let folder = match self.parent(path) {
            Ok((folder, _)) => folder,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(AssetStatus::Missing);
            }
            Err(error) => return Err(error),
        };
        let prefix = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let mut candidates = Vec::new();
        for (index, entry) in Dir::read_from(&folder)?.enumerate() {
            if index >= MAX_AUDIT_SIBLINGS {
                return Err(io::Error::new(
                    io::ErrorKind::FileTooLarge,
                    "asset audit sibling limit reached",
                ));
            }
            let entry = entry?;
            if entry.file_type() == FileType::RegularFile
                && let Ok(name) = entry.file_name().to_str()
                && validate_path(name).is_ok()
            {
                candidates.push(name.to_owned());
            }
        }
        candidates.sort_unstable();
        let mut skipped = false;
        for name in candidates {
            let result = open_regular(&folder, &name, OFlags::RDONLY)
                .and_then(|file| verify_file_bounded(file, hash, remaining));
            match result {
                Ok(()) => {
                    let path = if prefix.is_empty() {
                        name
                    } else {
                        format!("{prefix}/{name}")
                    };
                    return Ok(AssetStatus::Moved(path));
                }
                Err(error) if error.kind() == io::ErrorKind::FileTooLarge => skipped = true,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::InvalidData | io::ErrorKind::NotFound
                    ) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(if skipped {
            AssetStatus::Unverified
        } else {
            AssetStatus::Missing
        })
    }
}

fn copy_asset(file: File, output: &mut File, expected: &str) -> io::Result<()> {
    if file.metadata()?.len() > MAX_ASSET_BYTES {
        return Err(oversized());
    }
    let mut input = file.take(MAX_ASSET_BYTES + 1);
    let mut buffer = [0u8; 32 * 1024];
    let mut count = 0usize;
    let mut digest = Sha256::new();
    loop {
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        count += read;
        if count as u64 > MAX_ASSET_BYTES {
            return Err(oversized());
        }
        digest.update(&buffer[..read]);
        output.write_all(&buffer[..read])?;
    }
    if format!("{:x}", digest.finalize()) != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "asset SHA-256 changed while copying",
        ));
    }
    Ok(())
}

fn snapshot_name(name: &str) -> String {
    format!("{SNAPSHOT_PREFIX}{:x}", Sha256::digest(name))
}

/// O(checkpoint bytes + history entries). One atomic publish for data and metadata.
pub(super) fn create_snapshot(dir: &File, info: &SnapshotInfo, bytes: &[u8]) -> io::Result<()> {
    let history = history_directory(dir)?;
    if list_snapshots(dir)?.len() >= MAX_SNAPSHOTS {
        return Err(io::Error::new(
            io::ErrorKind::StorageFull,
            "snapshot capacity reached",
        ));
    }
    let staged = StagedDirectory::new(&history)?;
    publish_to(&staged.dir, "project.json", bytes, || Ok(()))?;
    let snapshot = open_regular(&staged.dir, "project.json", OFlags::RDONLY)?;
    fchmod(&snapshot, Mode::RUSR)?;
    snapshot.sync_all()?;
    let metadata = serde_json::to_vec(info).map_err(io::Error::other)?;
    publish_to(&staged.dir, "metadata.json", &metadata, || Ok(()))?;
    staged.publish(&snapshot_name(&info.name))
}

pub(super) fn list_snapshots(dir: &File) -> io::Result<Vec<SnapshotInfo>> {
    let history = history_directory(dir)?;
    let mut snapshots = Vec::new();
    for (index, entry) in Dir::read_from(&history)?.enumerate() {
        if index >= 1024 {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "snapshot listing limit reached",
            ));
        }
        let entry = entry?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if !name.starts_with(SNAPSHOT_PREFIX) {
            continue;
        }
        let snapshot = bundle_directory(&history, name)?;
        let mut bytes = Vec::new();
        open_regular(&snapshot, "metadata.json", OFlags::RDONLY)?
            .take(4097)
            .read_to_end(&mut bytes)?;
        if bytes.len() > 4096 {
            return Err(oversized());
        }
        let info: SnapshotInfo = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        if snapshot_name(&info.name) != name {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "snapshot metadata does not match its name",
            ));
        }
        snapshots.push(info);
        if snapshots.len() > MAX_SNAPSHOTS {
            return Err(oversized());
        }
    }
    snapshots.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    Ok(snapshots)
}

pub(super) fn read_snapshot(dir: &File, name: &str) -> io::Result<Vec<u8>> {
    let history = history_directory(dir)?;
    let snapshot = bundle_directory(&history, &snapshot_name(name))?;
    read_checkpoint(&snapshot, "project.json")
}

fn create_directory(parent: &File, name: &str) -> io::Result<File> {
    mkdirat(parent, name, Mode::RUSR | Mode::WUSR | Mode::XUSR)?;
    bundle_directory(parent, name)
}

pub(super) struct StagedDirectory<'a> {
    parent: &'a File,
    pub(super) dir: File,
    name: String,
    published: bool,
}

impl<'a> StagedDirectory<'a> {
    pub(super) fn new(parent: &'a File) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..32 {
            let name = format!(
                "{TEMP_PREFIX}dir-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            match mkdirat(parent, name.as_str(), Mode::RUSR | Mode::WUSR | Mode::XUSR) {
                Ok(()) => {
                    let dir = bundle_directory(parent, &name)?;
                    return Ok(Self {
                        parent,
                        dir,
                        name,
                        published: false,
                    });
                }
                Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not stage project directory",
        ))
    }

    pub(super) fn publish(mut self, target: &str) -> io::Result<()> {
        self.dir.sync_all()?;
        renameat_with(
            self.parent,
            self.name.as_str(),
            self.parent,
            target,
            RenameFlags::NOREPLACE,
        )?;
        self.published = true;
        self.parent.sync_all()
    }
}

impl Drop for StagedDirectory<'_> {
    fn drop(&mut self) {
        if !self.published {
            clear_staged(&self.dir, 1);
            let _ = unlinkat(self.parent, self.name.as_str(), AtFlags::REMOVEDIR);
        }
    }
}

fn clear_staged(dir: &File, depth: u8) {
    if let Ok(entries) = Dir::read_from(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            if depth > 0 && entry.file_type() == FileType::Directory {
                if let Ok(child) = openat(dir, name, DIRECTORY, Mode::empty()) {
                    clear_staged(&child.into(), depth - 1);
                }
                let _ = unlinkat(dir, name, AtFlags::REMOVEDIR);
            } else {
                let _ = unlinkat(dir, name, AtFlags::empty());
            }
        }
    }
}
