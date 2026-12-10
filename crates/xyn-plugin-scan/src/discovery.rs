//! Bounded Linux bundle discovery using directory-relative, no-follow opens.

use std::{
    collections::{BTreeSet, HashMap},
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
    /// Canonical bundle paths omitted because a size limit was exceeded.
    pub oversized_bundles: Vec<PathBuf>,
    /// Candidates omitted independently of the rest of the installation.
    pub exclusions: Vec<Exclusion>,
    // Keep the store allowlist independent of the public candidate metadata.
    store_clap: Option<(crate::paths::SearchPaths, BTreeSet<PathBuf>)>,
}

impl DiscoveryReport {
    pub(crate) fn admits_store_clap(&self, paths: &crate::paths::SearchPaths, path: &Path) -> bool {
        self.store_clap
            .as_ref()
            .is_some_and(|(scanned, targets)| scanned == paths && targets.contains(path))
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Exclusion {
    pub path: PathBuf,
    pub reason: ExclusionReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExclusionReason {
    TooLarge,
    InvalidModuleInfo,
    UnsafeBundleEntry,
    IncompleteBundle,
    UnreadableArtifact,
    Changed,
}

#[derive(Debug)]
pub enum Error {
    Depth(PathBuf),
    Entries,
    TooLarge(PathBuf),
    InvalidModuleInfo(PathBuf),
    Io { path: PathBuf, error: io::Error },
    StagingDestinationIo(io::Error),
    UnsafeEntry(PathBuf),
    Changed(PathBuf),
    IncompleteBundle(PathBuf),
}

struct Walker {
    limits: Limits,
    entries: usize,
    found: Vec<Candidate>,
    bundles: HashMap<PathBuf, Option<BundleContents>>,
    store: Option<PathBuf>,
    exclude_invalid: bool,
    exclusions: Vec<Exclusion>,
    oversized_bundles: BTreeSet<PathBuf>,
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
/// components below a root. Discovery caps bundles at 512 MiB because
/// a larger bundle cannot be staged by the scanner. Returns other candidates
/// alongside sorted oversized bundle paths.
pub fn discover_with_report(roots: &[PathBuf], limits: Limits) -> Result<DiscoveryReport, Error> {
    discover_roots(roots, limits, None, false)
}

/// Discover in root precedence order. Follow links to canonical plug-in
/// files or directories under the configured Nix store. Bundle contents
/// still use descriptor-relative no-follow inspection. Invalid artifacts are
/// reported individually. Directory traversal and its depth/entry limits
/// remain run-wide. O(visited entries
/// + bytes hashed + results log results), within the same discovery limits.
pub fn discover_installation(
    paths: &crate::paths::SearchPaths,
    limits: Limits,
) -> Result<DiscoveryReport, Error> {
    let mut report = discover_roots(paths.roots(), limits, paths.store(), true)?;
    if let Some(store) = paths.store() {
        let clap = report
            .candidates
            .iter()
            .filter(|candidate| {
                candidate.format == Format::Clap && candidate.path.starts_with(store)
            })
            .map(|candidate| candidate.path.clone())
            .collect();
        report.store_clap = Some((paths.clone(), clap));
    }
    Ok(report)
}

fn discover_roots(
    roots: &[PathBuf],
    limits: Limits,
    store: Option<&Path>,
    ordered: bool,
) -> Result<DiscoveryReport, Error> {
    let mut walker = Walker {
        limits,
        entries: 0,
        found: Vec::new(),
        bundles: HashMap::new(),
        store: store.map(Path::to_owned),
        exclude_invalid: ordered,
        exclusions: Vec::new(),
        oversized_bundles: BTreeSet::new(),
    };
    for root in roots {
        let fd = if ordered {
            open_directory(root).map_err(|error| io_error(root, error))?
        } else {
            open(root, DIR_FLAGS, Mode::empty()).map_err(|error| io_error(root, error))?
        };
        let canonical = if ordered {
            root.clone()
        } else {
            std::fs::canonicalize(root).map_err(|error| io_error(root, error))?
        };
        let start = walker.found.len();
        if canonical.extension() == Some(OsStr::new("vst3")) && ordered {
            walker.vst3(canonical, 0)?;
        } else if canonical.extension() == Some(OsStr::new("vst3")) {
            walker.walk(fd, &canonical, 0, Some((&canonical, 0)))?;
        } else if canonical.extension() == Some(OsStr::new("lv2")) {
            walker.lv2(canonical, 0)?;
        } else {
            walker.walk(fd, &canonical, 0, None)?;
        }
        if ordered {
            walker.found[start..].sort_by(|a, b| a.path.cmp(&b.path));
        }
    }
    if !ordered {
        walker.found.sort_by(|a, b| a.path.cmp(&b.path));
    }
    let mut seen = BTreeSet::new();
    walker.found.retain(|item| seen.insert(item.path.clone()));
    walker.exclusions.sort_unstable();
    walker.exclusions.dedup();
    Ok(DiscoveryReport {
        candidates: walker.found,
        oversized_bundles: walker.oversized_bundles.into_iter().collect(),
        exclusions: walker.exclusions,
        store_clap: None,
    })
}

fn visit(entries: &mut usize, limit: usize) -> Result<(), Error> {
    *entries = entries
        .checked_add(1)
        .filter(|&count| count <= limit)
        .ok_or(Error::Entries)?;
    Ok(())
}

impl Walker {
    fn exclude(&mut self, path: &Path, error: Error, bundle: bool) -> Result<(), Error> {
        let reason = match error {
            Error::TooLarge(_) if bundle || self.exclude_invalid => ExclusionReason::TooLarge,
            Error::InvalidModuleInfo(_) if self.exclude_invalid => {
                ExclusionReason::InvalidModuleInfo
            }
            Error::UnsafeEntry(_) if bundle && self.exclude_invalid => {
                ExclusionReason::UnsafeBundleEntry
            }
            Error::IncompleteBundle(_) if bundle && self.exclude_invalid => {
                ExclusionReason::IncompleteBundle
            }
            Error::Io { ref error, .. }
                if self.exclude_invalid
                    && (matches!(
                        error.kind(),
                        io::ErrorKind::PermissionDenied
                            | io::ErrorKind::NotFound
                            | io::ErrorKind::NotADirectory
                            | io::ErrorKind::InvalidData
                    ) || error.raw_os_error() == Some(libc::ELOOP)) =>
            {
                ExclusionReason::UnreadableArtifact
            }
            Error::Changed(_) if self.exclude_invalid => ExclusionReason::Changed,
            error => return Err(error),
        };
        if bundle && reason == ExclusionReason::TooLarge {
            self.oversized_bundles.insert(path.to_owned());
        }
        self.exclusions.push(Exclusion {
            path: path.to_owned(),
            reason,
        });
        Ok(())
    }

    fn remember_bundle(
        &mut self,
        path: PathBuf,
        contents: Result<BundleContents, Error>,
    ) -> Result<(), Error> {
        let contents = match contents {
            Ok(contents) => Some(contents),
            Err(error) => {
                self.exclude(&path, error, true)?;
                None
            }
        };
        self.bundles.insert(path, contents);
        Ok(())
    }

    fn lv2(&mut self, path: PathBuf, depth: usize) -> Result<(), Error> {
        if self.bundles.contains_key(&path) {
            return Ok(());
        }
        let contents = inspect(
            &path,
            self.limits,
            None,
            false,
            Some(MAX_SCANNABLE_BUNDLE_BYTES),
            &mut self.entries,
            depth,
        );
        self.remember_bundle(path.clone(), contents)?;
        if let Some(contents) = &self.bundles[&path] {
            self.found.push(Candidate {
                bundle: Some(path.clone()),
                path,
                format: Format::Lv2,
                hash: contents.hash,
                moduleinfo: None,
            });
        }
        Ok(())
    }

    fn vst3(&mut self, path: PathBuf, depth: usize) -> Result<(), Error> {
        if self.bundles.contains_key(&path) {
            return Ok(());
        }
        let contents = inspect(
            &path,
            self.limits,
            None,
            true,
            Some(MAX_SCANNABLE_BUNDLE_BYTES),
            &mut self.entries,
            depth,
        );
        self.remember_bundle(path.clone(), contents)?;
        if let Some(contents) = &self.bundles[&path] {
            self.found
                .extend(contents.linux_modules.iter().map(|module| Candidate {
                    path: path.join(module),
                    bundle: Some(path.clone()),
                    format: Format::Vst3,
                    hash: contents.hash,
                    moduleinfo: contents.moduleinfo.clone(),
                }));
        }
        Ok(())
    }

    fn store_target(&self, path: &Path) -> Result<Option<PathBuf>, Error> {
        let Some(store) = &self.store else {
            return Ok(None);
        };
        match std::fs::canonicalize(path) {
            Ok(real) if real != *store && real.starts_with(store) => Ok(Some(real)),
            Ok(_) => Ok(None),
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(libc::ELOOP) =>
            {
                Ok(None)
            }
            Err(error) => Err(io_error(path, error)),
        }
    }

    fn clap(&mut self, fd: impl AsFd, name: &OsStr, path: PathBuf) -> Result<(), Error> {
        let hash = match clap_hash(fd, name, &path, self.limits.max_file_bytes) {
            Ok(hash) => hash,
            Err(error) => return self.exclude(&path, error, false),
        };
        self.found.push(Candidate {
            path,
            bundle: None,
            format: Format::Clap,
            hash,
            moduleinfo: None,
        });
        Ok(())
    }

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
            visit(&mut self.entries, self.limits.max_entries)?;
            let kind = entry.file_type();
            let kind = if kind == FileType::Unknown {
                use rustix::fs::{AtFlags, statat};
                let stat = statat(
                    stream.fd().map_err(|e| io_error(&path, e))?,
                    name,
                    AtFlags::SYMLINK_NOFOLLOW,
                );
                let stat = match stat {
                    Ok(stat) => stat,
                    Err(error) if self.exclude_invalid && is_artifact(&path) => {
                        self.exclude(&path, io_error(&path, error), false)?;
                        continue;
                    }
                    Err(error) => return Err(io_error(&path, error)),
                };
                FileType::from_raw_mode(stat.st_mode)
            } else {
                kind
            };
            let entry_depth = *depth + 1;
            if kind == FileType::Symlink {
                if bundle.is_some() {
                    continue;
                }
                let Some(real) = (match self.store_target(&path) {
                    Ok(real) => real,
                    Err(error) if is_artifact(&path) => {
                        self.exclude(&path, error, false)?;
                        continue;
                    }
                    Err(error) => return Err(error),
                }) else {
                    continue;
                };
                if entry_depth > self.limits.max_depth {
                    return Err(Error::Depth(path));
                }
                let metadata = match std::fs::symlink_metadata(&real) {
                    Ok(metadata) => metadata,
                    Err(error) if is_artifact(&real) => {
                        self.exclude(&real, io_error(&real, error), false)?;
                        continue;
                    }
                    Err(error) => return Err(io_error(&real, error)),
                };
                if metadata.is_dir() && !stack.iter().any(|entry| entry.0 == real) {
                    if real.extension() == Some(OsStr::new("lv2")) {
                        self.lv2(real, entry_depth)?;
                    } else if self.exclude_invalid && real.extension() == Some(OsStr::new("vst3")) {
                        self.vst3(real, entry_depth)?;
                    } else {
                        let directory = open_directory(&real).map_err(|e| io_error(&real, e))?;
                        let bundle = (real.extension() == Some(OsStr::new("vst3")))
                            .then(|| (real.clone(), entry_depth));
                        let child = Dir::new(directory).map_err(|e| io_error(&real, e))?;
                        stack.push((real, entry_depth, bundle, child));
                    }
                } else if metadata.is_file() && real.extension() == Some(OsStr::new("clap")) {
                    let directory = match open_directory(real.parent().expect("absolute target")) {
                        Ok(directory) => directory,
                        Err(error) => {
                            self.exclude(&real, io_error(&real, error), false)?;
                            continue;
                        }
                    };
                    let name = real.file_name().expect("file target").to_owned();
                    self.clap(directory, &name, real)?;
                }
                continue;
            }
            if entry_depth > self.limits.max_depth {
                return Err(Error::Depth(path));
            }
            if kind == FileType::Directory {
                if bundle.is_none() && path.extension() == Some(OsStr::new("lv2")) {
                    self.lv2(path, entry_depth)?;
                    continue;
                }
                if self.exclude_invalid && path.extension() == Some(OsStr::new("vst3")) {
                    self.vst3(path, entry_depth)?;
                    continue;
                }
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
            let fd = stream.fd().map_err(|e| io_error(&path, e))?;
            let Some((root, depth)) = bundle else {
                if path.extension() == Some(OsStr::new("clap")) {
                    self.clap(fd, OsStr::from_bytes(name.to_bytes()), path)?;
                }
                continue;
            };
            if path.extension() != Some(OsStr::new("so"))
                || directory.file_name() != Some(OsStr::new("x86_64-linux"))
                || directory.parent().and_then(Path::file_name) != Some(OsStr::new("Contents"))
                || entry_depth != *depth + 3
            {
                continue;
            }
            if !self.bundles.contains_key(root) {
                // VST3's entries also pass through this walk. Inspection needs its
                // own bounded counter to avoid charging them twice.
                let contents = inspect(
                    root,
                    self.limits,
                    None,
                    true,
                    Some(MAX_SCANNABLE_BUNDLE_BYTES),
                    &mut 0,
                    0,
                );
                self.remember_bundle(root.clone(), contents)?;
            }
            let Some(contents) = &self.bundles[root] else {
                continue;
            };
            self.found.push(Candidate {
                path,
                bundle: Some(root.clone()),
                format: Format::Vst3,
                hash: contents.hash,
                moduleinfo: contents.moduleinfo.clone(),
            });
        }
        Ok(())
    }
}

fn is_artifact(path: &Path) -> bool {
    matches!(
        path.extension().and_then(OsStr::to_str),
        Some("clap" | "lv2" | "vst3")
    )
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
                .map_err(Error::StagingDestinationIo)?;
        }
    }
    let last = file.metadata().map_err(|e| io_error(path, e))?;
    if size != first.len() || size != last.len() || first.modified().ok() != last.modified().ok() {
        return Err(Error::Changed(path.to_owned()));
    }
    Ok((digest.finalize().into(), size))
}

pub(crate) fn clap_hash(
    dir: impl AsFd,
    name: &OsStr,
    path: &Path,
    limit: u64,
) -> Result<ContentHash, Error> {
    let module = read_regular(dir, name, path)?;
    let (digest, _) = hash_file(module, path, limit, None, |_| {})?;
    Ok(Sha256::digest(digest).into())
}

#[derive(Debug)]
pub struct BundleContents {
    pub hash: ContentHash,
    pub total_bytes: u64,
    pub moduleinfo: Option<Value>,
    linux_modules: Vec<PathBuf>,
}

/// Inspect a complete Linux VST3 tree without loading it. O(bytes + entries log entries).
/// The digest covers all regular files and directory names in deterministic relative-path
/// order. Symlinks and special files are refused to prevent partial identities.
/// The caller's depth, entry and per-file limits apply. This inspection does
/// not make a staging copy or impose the scanner's aggregate byte limit.
pub fn inspect_vst3(path: &Path, limits: Limits) -> Result<BundleContents, Error> {
    inspect(path, limits, None, false, None, &mut 0, 0)
}

// A private staging copy is populated from the same bytes read for hashing.
fn inspect(
    path: &Path,
    limits: Limits,
    stage: Option<&Path>,
    skip_symlinks: bool,
    bundle_byte_limit: Option<u64>,
    entries: &mut usize,
    bundle_depth: usize,
) -> Result<BundleContents, Error> {
    let root = open_directory(path).map_err(|e| io_error(path, e))?;
    let mut stack = vec![(
        PathBuf::new(),
        bundle_depth,
        Dir::new(root).map_err(|e| io_error(path, e))?,
    )];
    let mut tree = Vec::new();
    let mut total_bytes = 0u64;
    let mut standard_info = None;
    let mut legacy_info = None;
    let is_lv2 = path.extension() == Some(OsStr::new("lv2"));
    let mut linux_modules = Vec::new();
    let mut lv2_manifest = false;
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
        visit(entries, limits.max_entries)?;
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
                    std::fs::create_dir(stage.join(&relative))
                        .map_err(Error::StagingDestinationIo)?;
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
                    .map(|stage| File::create_new(stage.join(&relative)))
                    .transpose()
                    .map_err(Error::StagingDestinationIo)?;
                let limit = bundle_byte_limit.map_or(limits.max_file_bytes, |limit| {
                    limits.max_file_bytes.min(limit.saturating_sub(total_bytes))
                });
                let mut prefix = Vec::new();
                let slot = match relative.to_str() {
                    Some("manifest.ttl") if is_lv2 => {
                        lv2_manifest = true;
                        None
                    }
                    Some("Contents/Resources/moduleinfo.json") if !is_lv2 => {
                        Some(&mut standard_info)
                    }
                    Some("Contents/moduleinfo.json") if !is_lv2 => Some(&mut legacy_info),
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
                if relative.parent() == Some(Path::new("Contents/x86_64-linux"))
                    && relative.extension() == Some(OsStr::new("so"))
                {
                    linux_modules.push(relative.clone());
                }
                tree.push((relative, Some((digest, size))));
            }
            _ => return Err(Error::UnsafeEntry(full)),
        }
    }
    if if is_lv2 {
        !lv2_manifest
    } else {
        linux_modules.is_empty()
    } {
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
    if is_lv2 {
        digest.update(b"xyn-lv2-bundle-1");
    } else {
        digest.update(b"xyn-vst3-bundle-1");
    }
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
        linux_modules,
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
    if let Some(bundle) = path
        .ancestors()
        .find(|p| matches!(p.extension().and_then(OsStr::to_str), Some("vst3" | "lv2")))
    {
        let staged = destination.join(
            bundle
                .file_name()
                .ok_or_else(|| Error::UnsafeEntry(path.into()))?,
        );
        std::fs::create_dir(&staged).map_err(Error::StagingDestinationIo)?;
        let contents = inspect(
            bundle,
            limits,
            Some(&staged),
            path != bundle,
            Some(MAX_SCANNABLE_BUNDLE_BYTES),
            &mut 0,
            0,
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
        stage_clap(path, destination, limits.max_file_bytes)
    }
}

/// Copy and hash a single CLAP file using the same bounded read. O(file bytes).
pub(crate) fn stage_clap(
    path: &Path,
    destination: &Path,
    limit: u64,
) -> Result<(PathBuf, ContentHash), Error> {
    let parent = path
        .parent()
        .ok_or_else(|| Error::UnsafeEntry(path.into()))?;
    let name = path
        .file_name()
        .ok_or_else(|| Error::UnsafeEntry(path.into()))?;
    let dir = open_directory(parent).map_err(|e| io_error(path, e))?;
    let file = read_regular(&dir, name, path)?;
    let target = destination.join(name);
    let mut stream = File::create_new(&target).map_err(Error::StagingDestinationIo)?;
    let (hash, _) = hash_file(file, path, limit, Some(&mut stream), |_| {})?;
    Ok((target, Sha256::digest(hash).into()))
}
