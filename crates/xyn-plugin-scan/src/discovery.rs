//! Bounded Linux bundle discovery using directory-relative, no-follow opens.

use std::{
    collections::HashMap,
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::{Component, Path, PathBuf},
};

use rustix::fs::{Dir, FileType, Mode, OFlags, open, openat};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::Format;

pub type ContentHash = [u8; 32];

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_depth: usize,
    pub max_entries: usize,
    pub max_file_bytes: u64,
    pub max_moduleinfo_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_depth: 16,
            max_entries: 4096,
            max_file_bytes: 256 << 20,
            max_moduleinfo_bytes: 1 << 20,
        }
    }
}

const MAX_SCANNABLE_BUNDLE_BYTES: u64 = 512 << 20;

#[derive(Debug)]
pub struct Candidate {
    pub path: PathBuf,
    pub bundle: Option<PathBuf>,
    pub format: Format,
    pub hash: ContentHash,
    pub moduleinfo: Option<Value>,
}

#[derive(Debug)]
pub struct DiscoveryReport {
    pub candidates: Vec<Candidate>,
    /// Canonical VST3 bundle paths omitted because a size limit was exceeded.
    pub oversized_bundles: Vec<PathBuf>,
}

#[derive(Debug)]
pub enum Error {
    Depth(PathBuf),
    Entries,
    TooLarge(PathBuf),
    InvalidModuleInfo(PathBuf),
    Io { path: PathBuf, error: io::Error },
    UnsafeEntry(PathBuf),
    Changed(PathBuf),
    IncompleteBundle(PathBuf),
}

struct Walker {
    limits: Limits,
    entries: usize,
    found: Vec<Candidate>,
    bundles: HashMap<PathBuf, Option<BundleContents>>,
}

fn io_error(path: &Path, error: impl Into<io::Error>) -> Error {
    Error::Io {
        path: path.to_owned(),
        error: error.into(),
    }
}

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const FILE_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);

/// O(visited entries + bytes hashed + results log results). Explicit disk I/O.
/// Directory symlinks and oversized VST3 bundles are skipped. Use
/// [discover_with_report] to get the paths of oversized bundles.
pub fn discover(roots: &[PathBuf], limits: Limits) -> Result<Vec<Candidate>, Error> {
    Ok(discover_with_report(roots, limits)?.candidates)
}

/// O(visited entries + bytes hashed + results log results). Depth counts path
/// components below a root. Discovery caps VST3 bundles at 512 MiB because
/// a larger bundle cannot be staged by the scanner. Returns other candidates
/// alongside sorted oversized bundle paths.
pub fn discover_with_report(roots: &[PathBuf], limits: Limits) -> Result<DiscoveryReport, Error> {
    let mut walker = Walker {
        limits,
        entries: 0,
        found: Vec::new(),
        bundles: HashMap::new(),
    };
    for root in roots {
        let fd = open(root, DIR_FLAGS, Mode::empty()).map_err(|error| io_error(root, error))?;
        let canonical = std::fs::canonicalize(root).map_err(|error| io_error(root, error))?;
        if canonical.extension() == Some(OsStr::new("vst3")) {
            walker.walk(fd, &canonical, 0, Some((&canonical, 0)))?;
        } else {
            walker.walk(fd, &canonical, 0, None)?;
        }
    }
    walker.found.sort_by(|a, b| a.path.cmp(&b.path));
    walker.found.dedup_by(|a, b| a.path == b.path);
    let mut oversized_bundles: Vec<_> = walker
        .bundles
        .into_iter()
        .filter_map(|(path, contents)| contents.is_none().then_some(path))
        .collect();
    oversized_bundles.sort_unstable();
    Ok(DiscoveryReport {
        candidates: walker.found,
        oversized_bundles,
    })
}

impl Walker {
    fn walk(
        &mut self,
        root: OwnedFd,
        path: &Path,
        depth: usize,
        bundle: Option<(&Path, usize)>,
    ) -> Result<(), Error> {
        // An explicit stack avoids recursion and keeps only one open iterator per level.
        let mut stack = vec![(
            path.to_owned(),
            depth,
            bundle.map(|(p, d)| (p.to_owned(), d)),
            Dir::new(root).map_err(|error| io_error(path, error))?,
        )];
        while let [.., (directory, depth, bundle, stream)] = stack.as_mut_slice() {
            let Some(entry) = stream.next() else {
                stack.pop();
                continue;
            };
            let entry = entry.map_err(|error| io_error(directory, error))?;
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            let path = directory.join(OsStr::from_bytes(name.to_bytes()));
            self.entries = self.entries.checked_add(1).ok_or(Error::Entries)?;
            if self.entries > self.limits.max_entries {
                return Err(Error::Entries);
            }
            let kind = entry.file_type();
            let kind = if kind == FileType::Unknown {
                use rustix::fs::{AtFlags, statat};
                let stat = statat(
                    stream.fd().map_err(|e| io_error(&path, e))?,
                    name,
                    AtFlags::SYMLINK_NOFOLLOW,
                )
                .map_err(|e| io_error(&path, e))?;
                FileType::from_raw_mode(stat.st_mode)
            } else {
                kind
            };
            if kind == FileType::Symlink {
                continue;
            }
            let entry_depth = *depth + 1;
            if entry_depth > self.limits.max_depth {
                return Err(Error::Depth(path));
            }
            if kind == FileType::Directory {
                let next_bundle = if path.extension() == Some(OsStr::new("vst3")) {
                    Some((path.clone(), entry_depth))
                } else {
                    bundle.clone()
                };
                let fd = openat(
                    stream.fd().map_err(|e| io_error(&path, e))?,
                    name,
                    DIR_FLAGS,
                    Mode::empty(),
                )
                .map_err(|e| io_error(&path, e))?;
                let child = Dir::new(fd).map_err(|e| io_error(&path, e))?;
                stack.push((path, entry_depth, next_bundle, child));
                continue;
            }
            if kind != FileType::RegularFile {
                continue;
            }
            let format = if bundle.is_some()
                && path.extension() == Some(OsStr::new("so"))
                && directory.file_name() == Some(OsStr::new("x86_64-linux"))
                && directory.parent().and_then(Path::file_name) == Some(OsStr::new("Contents"))
                && bundle.as_ref().is_some_and(|(_, d)| entry_depth == *d + 3)
            {
                Format::Vst3
            } else if path.extension() == Some(OsStr::new("clap")) && bundle.is_none() {
                Format::Clap
            } else {
                continue;
            };
            let (hash, moduleinfo) = if let Some((root, _)) = bundle {
                if !self.bundles.contains_key(root) {
                    let contents = match inspect(
                        root,
                        self.limits,
                        None,
                        true,
                        Some(MAX_SCANNABLE_BUNDLE_BYTES),
                    ) {
                        Ok(contents) => Some(contents),
                        Err(Error::TooLarge(_)) => None,
                        Err(error) => return Err(error),
                    };
                    self.bundles.insert(root.clone(), contents);
                }
                let Some(contents) = &self.bundles[root] else {
                    continue;
                };
                (contents.hash, contents.moduleinfo.clone())
            } else {
                let fd = stream.fd().map_err(|e| io_error(&path, e))?;
                let module = read_regular(fd, name, &path)?;
                let (hash, _) = hash_file(module, &path, self.limits.max_file_bytes, None, |_| {})?;
                let combined = Sha256::digest(hash).into();
                (combined, None)
            };
            self.found.push(Candidate {
                path,
                bundle: bundle.as_ref().map(|(path, _)| path.clone()),
                format,
                hash,
                moduleinfo,
            });
        }
        Ok(())
    }
}

/// Open an absolute directory component by component without following symlinks.
/// The returned descriptor pins the directory. O(path components).
pub fn open_directory(path: &Path) -> io::Result<OwnedFd> {
    let mut components = path.components();
    if components.next() != Some(Component::RootDir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "absolute directory required",
        ));
    }
    let mut fd = open("/", DIR_FLAGS, Mode::empty())?;
    for component in components {
        let Component::Normal(name) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "directory traversal",
            ));
        };
        fd = openat(&fd, name, DIR_FLAGS, Mode::empty())?;
    }
    Ok(fd)
}

fn hash_file(
    mut file: File,
    path: &Path,
    limit: u64,
    mut copy: Option<&mut File>,
    mut observe: impl FnMut(&[u8]),
) -> Result<(ContentHash, u64), Error> {
    let first = file.metadata().map_err(|e| io_error(path, e))?;
    if first.len() > limit {
        return Err(Error::TooLarge(path.to_owned()));
    }
    let mut digest = Sha256::new();
    let mut buffer = [0; 8192];
    let mut size = 0u64;
    loop {
        let read = file.read(&mut buffer).map_err(|e| io_error(path, e))?;
        if read == 0 {
            break;
        }
        size = size
            .checked_add(read as u64)
            .filter(|&size| size <= limit)
            .ok_or_else(|| Error::TooLarge(path.to_owned()))?;
        digest.update(&buffer[..read]);
        observe(&buffer[..read]);
        if let Some(copy) = copy.as_mut() {
            copy.write_all(&buffer[..read])
                .map_err(|e| io_error(path, e))?;
        }
    }
    let last = file.metadata().map_err(|e| io_error(path, e))?;
    if size != first.len() || size != last.len() || first.modified().ok() != last.modified().ok() {
        return Err(Error::Changed(path.to_owned()));
    }
    Ok((digest.finalize().into(), size))
}

#[derive(Debug)]
pub struct BundleContents {
    pub hash: ContentHash,
    pub total_bytes: u64,
    pub moduleinfo: Option<Value>,
}

/// Inspect a complete Linux VST3 tree without loading it. O(bytes + entries log entries).
/// The digest covers all regular files and directory names in deterministic relative-path
/// order. Symlinks and special files are refused to prevent partial identities.
/// The caller's depth, entry and per-file limits apply. This inspection does
/// not make a staging copy or impose the scanner's aggregate byte limit.
pub fn inspect_vst3(path: &Path, limits: Limits) -> Result<BundleContents, Error> {
    inspect(path, limits, None, false, None)
}

// A private staging copy is populated from the same bytes read for hashing.
fn inspect(
    path: &Path,
    limits: Limits,
    stage: Option<&Path>,
    skip_symlinks: bool,
    bundle_byte_limit: Option<u64>,
) -> Result<BundleContents, Error> {
    let root = open_directory(path).map_err(|e| io_error(path, e))?;
    let mut stack = vec![(
        PathBuf::new(),
        0,
        Dir::new(root).map_err(|e| io_error(path, e))?,
    )];
    let mut tree = Vec::new();
    let mut entries = 0;
    let mut total_bytes = 0u64;
    let mut standard_info = None;
    let mut legacy_info = None;
    let mut linux_module = false;
    while let Some((parent, depth, dir)) = stack.last_mut() {
        let Some(entry) = dir.next() else {
            stack.pop();
            continue;
        };
        let entry = entry.map_err(|e| io_error(path, e))?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        entries += 1;
        if entries > limits.max_entries {
            return Err(Error::Entries);
        }
        let relative = parent.join(OsStr::from_bytes(name.to_bytes()));
        let full = path.join(&relative);
        let depth = *depth + 1;
        if depth > limits.max_depth {
            return Err(Error::Depth(full));
        }
        let fd = dir.fd().map_err(|e| io_error(&full, e))?;
        let kind = rustix::fs::statat(fd, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
            .map(|stat| FileType::from_raw_mode(stat.st_mode))
            .map_err(|e| io_error(&full, e))?;
        match kind {
            FileType::Symlink if skip_symlinks => continue,
            FileType::Directory => {
                if let Some(stage) = stage {
                    std::fs::create_dir(stage.join(&relative)).map_err(|e| io_error(&full, e))?;
                }
                let child =
                    openat(fd, name, DIR_FLAGS, Mode::empty()).map_err(|e| io_error(&full, e))?;
                tree.push((relative.clone(), None));
                stack.push((
                    relative,
                    depth,
                    Dir::new(child).map_err(|e| io_error(&full, e))?,
                ));
            }
            FileType::RegularFile => {
                let file = match read_regular(fd, name, &full) {
                    Err(Error::Io { error, .. })
                        if skip_symlinks
                            && error.raw_os_error()
                                == Some(rustix::io::Errno::LOOP.raw_os_error()) =>
                    {
                        continue;
                    }
                    result => result?,
                };
                let mut copy = stage
                    .map(|stage| {
                        File::create_new(stage.join(&relative)).map_err(|e| io_error(&full, e))
                    })
                    .transpose()?;
                let limit = bundle_byte_limit.map_or(limits.max_file_bytes, |limit| {
                    limits.max_file_bytes.min(limit.saturating_sub(total_bytes))
                });
                let mut prefix = Vec::new();
                let slot = match relative.to_str() {
                    Some("Contents/Resources/moduleinfo.json") => Some(&mut standard_info),
                    Some("Contents/moduleinfo.json") => Some(&mut legacy_info),
                    _ => None,
                };
                let prefix_limit = limits.max_moduleinfo_bytes.saturating_add(1);
                let (digest, size) = hash_file(file, &full, limit, copy.as_mut(), |bytes| {
                    if slot.is_some() {
                        let count = prefix_limit
                            .saturating_sub(prefix.len() as u64)
                            .min(bytes.len() as u64);
                        prefix.extend_from_slice(&bytes[..count as usize]);
                    }
                })?;
                if let Some(slot) = slot {
                    *slot = Some((full, prefix));
                }
                total_bytes = total_bytes
                    .checked_add(size)
                    .ok_or_else(|| Error::TooLarge(path.to_owned()))?;
                // A candidate must contain a module directly inside Contents/x86_64-linux.
                linux_module |= relative.parent() == Some(Path::new("Contents/x86_64-linux"))
                    && relative.extension() == Some(OsStr::new("so"));
                tree.push((relative, Some((digest, size))));
            }
            _ => return Err(Error::UnsafeEntry(full)),
        }
    }
    if !linux_module {
        return Err(Error::IncompleteBundle(path.to_owned()));
    }
    let moduleinfo = standard_info
        .or(legacy_info)
        .map(|(full, bytes)| {
            decode_moduleinfo(&bytes, limits.max_moduleinfo_bytes).map_err(|error| match error {
                ModuleInfoError::Invalid => Error::InvalidModuleInfo(full),
                ModuleInfoError::TooLarge => Error::TooLarge(full),
            })
        })
        .transpose()?;
    tree.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    let mut digest = Sha256::new();
    digest.update(b"xyn-vst3-bundle-1");
    for (relative, contents) in tree {
        let path = relative.as_os_str().as_bytes();
        digest.update((path.len() as u64).to_le_bytes());
        digest.update(path);
        if let Some((hash, size)) = contents {
            digest.update([1]);
            digest.update(size.to_le_bytes());
            digest.update(hash);
        } else {
            digest.update([0]);
        }
    }
    Ok(BundleContents {
        hash: digest.finalize().into(),
        total_bytes,
        moduleinfo,
    })
}

fn read_regular(dir: impl AsFd, name: impl rustix::path::Arg, path: &Path) -> Result<File, Error> {
    let file =
        File::from(openat(dir, name, FILE_FLAGS, Mode::empty()).map_err(|e| io_error(path, e))?);
    if !file.metadata().map_err(|e| io_error(path, e))?.is_file() {
        return Err(io_error(
            path,
            io::Error::new(io::ErrorKind::InvalidData, "expected regular file"),
        ));
    }
    Ok(file)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleInfoError {
    TooLarge,
    Invalid,
}

/// O(bytes), rejected before decoding if the configured byte limit is exceeded.
pub fn decode_moduleinfo(bytes: &[u8], limit: u64) -> Result<Value, ModuleInfoError> {
    if bytes.len() as u64 > limit {
        return Err(ModuleInfoError::TooLarge);
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ModuleInfoError::Invalid)?;
    value
        .is_object()
        .then_some(value)
        .ok_or(ModuleInfoError::Invalid)
}

/// Prepare a bounded private artifact from the exact descriptors used for hashing.
/// O(bytes + entries log entries). The launcher sees the staged bundle read-only.
pub(crate) fn stage(
    path: &Path,
    destination: &Path,
    limits: Limits,
) -> Result<(PathBuf, ContentHash), Error> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::UnsafeEntry(path.into()))?;
    let name = path
        .file_name()
        .ok_or_else(|| Error::UnsafeEntry(path.into()))?;
    if let Some(bundle) = path
        .ancestors()
        .find(|p| p.extension() == Some(OsStr::new("vst3")))
    {
        let staged = destination.join(
            bundle
                .file_name()
                .ok_or_else(|| Error::UnsafeEntry(path.into()))?,
        );
        std::fs::create_dir(&staged).map_err(|e| io_error(path, e))?;
        let contents = inspect(
            bundle,
            limits,
            Some(&staged),
            path != bundle,
            Some(MAX_SCANNABLE_BUNDLE_BYTES),
        )?;
        let relative = path
            .strip_prefix(bundle)
            .map_err(|_| Error::UnsafeEntry(path.into()))?;
        let target = if relative.as_os_str().is_empty() {
            staged
        } else {
            staged.join(relative)
        };
        if !target.exists() {
            return Err(Error::Changed(path.into()));
        }
        Ok((target, contents.hash))
    } else {
        let dir = open_directory(parent).map_err(|e| io_error(path, e))?;
        let file = read_regular(&dir, name, path)?;
        let target = destination.join(name);
        let mut stream = File::create_new(&target).map_err(|e| io_error(path, e))?;
        let (hash, _) = hash_file(file, path, limits.max_file_bytes, Some(&mut stream), |_| {})?;
        Ok((target, Sha256::digest(hash).into()))
    }
}
