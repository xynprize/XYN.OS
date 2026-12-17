//! Control-plane Plugin Lab. Registration inspects files and never loads a module.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Arc,
};

use rustix::fs::Dir;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use xyn_plugin_scan::discovery::{self, BundleContents};

pub mod measure;
pub mod session;
mod store;
pub mod validator;

pub use store::{Load, StoreError, StoreWarning, WarningReason};

pub type BuildHash = discovery::ContentHash;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Vst3,
    Clap,
    Lv2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Architecture {
    X86_64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildRecord {
    pub hash: BuildHash,
    pub source_commit: Option<String>,
    pub format: Format,
    pub architecture: Architecture,
    pub class_uids: Vec<String>,
    pub vendor_version: String,
    pub dependencies: Vec<String>,
    pub registered_at: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Metadata {
    pub source_commit: Option<String>,
    pub dependencies: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub settle_ticks: u64,
    pub max_pending: usize,
    pub max_records: usize,
    pub inspection: discovery::Limits,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            settle_ticks: 500,
            max_pending: 256,
            max_records: 1024,
            inspection: discovery::Limits {
                max_depth: 10,
                max_entries: 4096,
                max_file_bytes: 256 * 1024 * 1024,
                max_moduleinfo_bytes: 256 * 1024,
            },
        }
    }
}

#[derive(Debug)]
pub enum Registration {
    Pending,
    Registered(Arc<BuildRecord>),
    Existing(Arc<BuildRecord>),
}

#[derive(Debug)]
pub enum Error {
    UnsupportedFormat(Format),
    FormatMismatch,
    Inspection(discovery::Error),
    DropDirectory(std::io::Error),
    DropLimit,
    Metadata(&'static str),
    PendingLimit,
    RecordLimit,
    StorageCapacity,
    ClockReversed,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DuplicateGroup {
    pub class_uid: String,
    pub vendor_version: String,
    pub builds: Vec<BuildHash>,
}

#[derive(Debug)]
struct Observation {
    hash: BuildHash,
    bytes: u64,
    first_seen: u64,
}

#[derive(Debug)]
pub struct Registry {
    limits: Limits,
    builds: BTreeMap<BuildHash, Arc<BuildRecord>>,
    validations: BTreeMap<BuildHash, BTreeMap<validator::Kind, validator::Report>>,
    encoded_bytes: usize,
    // (tick, hash) gives a deterministic tie-break for simultaneous registrations.
    by_class: BTreeMap<String, BTreeSet<(u64, BuildHash)>>,
    versions: BTreeMap<(String, String), BTreeSet<BuildHash>>,
    observations: BTreeMap<PathBuf, Observation>,
    tick: u64,
}

impl Registry {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            builds: BTreeMap::new(),
            validations: BTreeMap::new(),
            encoded_bytes: store::EMPTY_BYTES,
            by_class: BTreeMap::new(),
            versions: BTreeMap::new(),
            observations: BTreeMap::new(),
            tick: 0,
        }
    }

    /// Explicit observation of a build. Requires two matching looks at least
    /// settle_ticks apart. Inspection costs O(bytes + entries log entries).
    pub fn register(
        &mut self,
        path: &Path,
        format: Format,
        metadata: &Metadata,
        tick: u64,
    ) -> Result<Registration, Error> {
        if format != Format::Vst3 {
            return Err(Error::UnsupportedFormat(format));
        }
        if path.extension() != Some(OsStr::new("vst3")) {
            return Err(Error::FormatMismatch);
        }
        self.advance(tick)?;
        let inspected = discovery::inspect_vst3(path, self.limits.inspection);
        let contents = match inspected {
            Ok(contents) => contents,
            Err(
                discovery::Error::IncompleteBundle(_)
                | discovery::Error::Changed(_)
                | discovery::Error::InvalidModuleInfo(_),
            ) => {
                self.observations.remove(path);
                return Ok(Registration::Pending);
            }
            Err(error) => {
                self.observations.remove(path);
                return Err(Error::Inspection(error));
            }
        };
        let Some(moduleinfo) = contents.moduleinfo.as_ref() else {
            self.observations.remove(path);
            return Ok(Registration::Pending);
        };
        let settled = self.observations.get(path).is_some_and(|before| {
            before.hash == contents.hash
                && before.bytes == contents.total_bytes
                && tick - before.first_seen >= self.limits.settle_ticks
        });
        if let Some(record) = self.builds.get(&contents.hash) {
            self.observations.remove(path);
            return Ok(Registration::Existing(record.clone()));
        }
        if !settled {
            if !self.observations.contains_key(path)
                && self.observations.len() >= self.limits.max_pending
            {
                return Err(Error::PendingLimit);
            }
            let observation = self
                .observations
                .entry(path.to_owned())
                .or_insert(Observation {
                    hash: contents.hash,
                    bytes: contents.total_bytes,
                    first_seen: tick,
                });
            if observation.hash != contents.hash || observation.bytes != contents.total_bytes {
                *observation = Observation {
                    hash: contents.hash,
                    bytes: contents.total_bytes,
                    first_seen: tick,
                };
            }
            return Ok(Registration::Pending);
        }
        self.observations.remove(path);
        let record = build_record(&contents, moduleinfo, metadata, tick)?;
        if self.builds.len() >= self.limits.max_records {
            return Err(Error::RecordLimit);
        }
        let encoded_bytes = store::record_bytes(&record);
        if self.encoded_bytes + encoded_bytes + usize::from(!self.builds.is_empty())
            > store::MAX_BYTES
        {
            return Err(Error::StorageCapacity);
        }
        Ok(Registration::Registered(self.insert(record, encoded_bytes)))
    }

    /// Poll the caller's drop directory. Stage builds elsewhere and publish by
    /// rename. O(directory entries log entries + sum of inspected bundle costs).
    pub fn poll_drop(&mut self, directory: &Path, tick: u64) -> Result<PollResults, Error> {
        self.advance(tick)?;
        let open = |e| Error::DropDirectory(e);
        let dir = discovery::open_directory(directory).map_err(open)?;
        let reader = Dir::new(dir).map_err(|e| open(e.into()))?;
        let mut paths = BTreeSet::new();
        let mut count = 0;
        for entry in reader {
            let entry = entry.map_err(|e| open(e.into()))?;
            let name = entry.file_name().to_bytes();
            if matches!(name, b"." | b"..") {
                continue;
            }
            count += 1;
            if count > self.limits.inspection.max_entries {
                return Err(Error::DropLimit);
            }
            let path = directory.join(OsStr::from_bytes(name));
            if path.extension() == Some(OsStr::new("vst3")) {
                paths.insert(path);
            }
        }
        self.observations
            .retain(|path, _| path.parent() != Some(directory) || paths.contains(path));
        Ok(paths
            .into_iter()
            .map(|path| {
                let result = self.register(&path, Format::Vst3, &Metadata::default(), tick);
                (path, result)
            })
            .collect())
    }

    fn advance(&mut self, tick: u64) -> Result<(), Error> {
        if tick < self.tick {
            return Err(Error::ClockReversed);
        }
        self.tick = tick;
        Ok(())
    }

    fn insert(&mut self, record: BuildRecord, encoded_bytes: usize) -> Arc<BuildRecord> {
        self.encoded_bytes += encoded_bytes + usize::from(!self.builds.is_empty());
        let record = Arc::new(record);
        for uid in &record.class_uids {
            self.by_class
                .entry(uid.clone())
                .or_default()
                .insert((record.registered_at, record.hash));
            self.versions
                .entry((uid.clone(), record.vendor_version.clone()))
                .or_default()
                .insert(record.hash);
        }
        self.builds.insert(record.hash, record.clone());
        record
    }

    /// Iterate the registered build archive in stable content-hash order.
    pub fn builds(&self) -> impl Iterator<Item = &BuildRecord> {
        self.builds.values().map(Arc::as_ref)
    }

    /// O(log builds). Select a build by content identity.
    pub fn by_hash(&self, hash: &BuildHash) -> Option<&Arc<BuildRecord>> {
        self.builds.get(hash)
    }

    /// Newest first, O(log classes + results × log builds).
    pub fn by_uid(&self, uid: &str) -> impl Iterator<Item = &Arc<BuildRecord>> {
        self.by_class
            .get(uid)
            .into_iter()
            .flat_map(|builds| builds.iter().rev())
            .map(|(_, hash)| &self.builds[hash])
    }

    /// O(groups + returned hashes). A group shares both UID and vendor version.
    pub fn duplicate_groups(&self) -> impl Iterator<Item = DuplicateGroup> + '_ {
        self.versions
            .iter()
            .filter(|(_, builds)| builds.len() > 1)
            .map(|((uid, version), builds)| DuplicateGroup {
                class_uid: uid.clone(),
                vendor_version: version.clone(),
                builds: builds.iter().copied().collect(),
            })
    }

    /// O(log builds + log classes + log builds of this UID). Returns the previous build for this class.
    pub fn previous_build(&self, uid: &str, current: &BuildHash) -> Option<&Arc<BuildRecord>> {
        let record = self.by_hash(current)?;
        let builds = self.by_class.get(uid)?;
        let key = (record.registered_at, *current);
        if !builds.contains(&key) {
            return None;
        }
        let (_, previous) = builds.range(..key).next_back()?;
        self.by_hash(previous)
    }
}

pub type PollResults = Vec<(PathBuf, Result<Registration, Error>)>;

fn label(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
}

fn uid(value: &str) -> Option<String> {
    (value.len() == 32 && value.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| value.to_ascii_uppercase())
}

fn valid_commit(value: &str) -> bool {
    matches!(value.len(), 7..=64) && value.bytes().all(|c| c.is_ascii_hexdigit())
}

fn build_record(
    contents: &BundleContents,
    info: &Value,
    metadata: &Metadata,
    tick: u64,
) -> Result<BuildRecord, Error> {
    let vendor_version = info["Version"]
        .as_str()
        .filter(|value| label(value))
        .ok_or(Error::Metadata("Version"))?;
    let classes = info["Classes"]
        .as_array()
        .filter(|classes| !classes.is_empty() && classes.len() <= 512)
        .ok_or(Error::Metadata("Classes"))?;
    let class_uids = classes
        .iter()
        .map(|class| {
            class["CID"]
                .as_str()
                .and_then(uid)
                .ok_or(Error::Metadata("Classes.CID"))
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    let mut dependencies = BTreeSet::new();
    if let Some(value) = info.get("Dependencies") {
        for value in value.as_array().ok_or(Error::Metadata("Dependencies"))? {
            dependencies.insert(
                value
                    .as_str()
                    .filter(|value| label(value))
                    .ok_or(Error::Metadata("Dependencies"))?
                    .to_owned(),
            );
        }
    }
    for dependency in &metadata.dependencies {
        if !label(dependency) {
            return Err(Error::Metadata("Dependencies"));
        }
        dependencies.insert(dependency.clone());
    }
    if dependencies.len() > 512 {
        return Err(Error::Metadata("Dependencies"));
    }
    if metadata
        .source_commit
        .as_deref()
        .is_some_and(|commit| !valid_commit(commit))
    {
        return Err(Error::Metadata("source commit"));
    }
    Ok(BuildRecord {
        hash: contents.hash,
        source_commit: metadata.source_commit.clone(),
        format: Format::Vst3,
        architecture: Architecture::X86_64,
        class_uids: class_uids.into_iter().collect(),
        vendor_version: vendor_version.into(),
        dependencies: dependencies.into_iter().collect(),
        registered_at: tick,
    })
}
