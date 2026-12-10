//! Verified load preparation for the engine adapter, called off the audio thread.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use crate::{
    Format, ManifestPort,
    discovery::{self, ContentHash, DiscoveryReport, Limits},
    paths::SearchPaths,
    registry::{Entry, Registry},
    state::{SavedStatus, Snapshot},
};

/// Registry metadata paired with search roots and quarantine from the scanner.
/// Profile aliases that resolve outside those roots need a discovery report
/// produced for these same search paths.
#[derive(Debug)]
pub struct LoadRegistry<'a> {
    registry: &'a Registry,
    paths: &'a SearchPaths,
    state: &'a Snapshot,
    discovered: Option<&'a DiscoveryReport>,
    limits: Limits,
}

impl<'a> LoadRegistry<'a> {
    pub fn new(registry: &'a Registry, paths: &'a SearchPaths, state: &'a Snapshot) -> Self {
        Self {
            registry,
            paths,
            state,
            discovered: None,
            limits: Limits::default(),
        }
    }

    pub fn with_discovery(mut self, discovered: &'a DiscoveryReport) -> Self {
        self.discovered = Some(discovered);
        self
    }

    /// Use the same inspection limits as the scan that populated this registry.
    pub fn with_inspection_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    fn admits(&self, path: &Path) -> bool {
        self.paths.roots().iter().any(|root| path.starts_with(root))
            || self
                .discovered
                .is_some_and(|report| report.admits_store_clap(self.paths, path))
    }
}

/// Installation already selected by the Control API for this load.
#[derive(Debug, Clone, Copy)]
pub struct SelectedPlugin<'a> {
    pub plugin_id: &'a str,
    pub format: Format,
    pub path: &'a Path,
    pub sha256: ContentHash,
    pub quarantined: bool,
}

/// Verified load arguments and ownership of the private staged CLAP module.
#[derive(Debug)]
pub struct LoadPlan {
    _artifact: tempfile::TempDir,
    path: PathBuf,
    format: Format,
    class_id: String,
    ports: Vec<ManifestPort>,
}

impl LoadPlan {
    /// Pass this path to the host and retain the plan through module unload.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn class_id(&self) -> &str {
        &self.class_id
    }

    pub fn ports(&self) -> &[ManifestPort] {
        &self.ports
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum LoadRefusal {
    UnknownPlugin,
    AmbiguousPlugin,
    SelectionChanged,
    InvalidEntry,
    Quarantined,
    UnsupportedFormat(Format),
    OutsideSearchRoots,
    Unreadable,
    TooLarge,
    Changed,
    StagingFailed,
}

/// Prepare a class by UID when there is only one installation.
/// O(registry entries + roots + log(discovery entries) + quarantine entries
/// + manifest validation + path components + file bytes), within scanner limits.
pub fn load_plan(registry: &LoadRegistry<'_>, plugin_id: &str) -> Result<LoadPlan, LoadRefusal> {
    let matches = registry
        .registry
        .entries
        .iter()
        .filter(|item| item.manifest.uid == plugin_id);
    prepare_match(registry, matches, LoadRefusal::UnknownPlugin)
}

/// Prepare the exact selected installation from the current registry.
/// O(registry entries + roots + log(discovery entries) + quarantine entries
/// + manifest validation + path components + file bytes), within scanner limits.
pub fn load_selected(
    registry: &LoadRegistry<'_>,
    selected: SelectedPlugin<'_>,
) -> Result<LoadPlan, LoadRefusal> {
    if selected.quarantined {
        return Err(LoadRefusal::Quarantined);
    }
    let matches = registry.registry.entries.iter().filter(|item| {
        item.manifest.uid == selected.plugin_id
            && item.manifest.format == selected.format
            && item.path == selected.path
            && item.hash == selected.sha256
    });
    prepare_match(registry, matches, LoadRefusal::SelectionChanged)
}

fn prepare_match<'a>(
    registry: &LoadRegistry<'_>,
    mut matches: impl Iterator<Item = &'a Entry>,
    missing: LoadRefusal,
) -> Result<LoadPlan, LoadRefusal> {
    let entry = matches.next().ok_or(missing)?;
    if matches.next().is_some() {
        return Err(LoadRefusal::AmbiguousPlugin);
    }
    if !crate::valid_path(&entry.path) || !crate::valid_manifest(&entry.manifest) {
        return Err(LoadRefusal::InvalidEntry);
    }
    let quarantine = |path: &Path| {
        registry.state.entries.iter().any(|saved| {
            saved.path == path
                && saved.hash == entry.hash
                && matches!(saved.state, SavedStatus::Quarantined { .. })
        })
    };
    if quarantine(&entry.path) {
        return Err(LoadRefusal::Quarantined);
    }
    if entry.manifest.format != Format::Clap {
        return Err(LoadRefusal::UnsupportedFormat(entry.manifest.format));
    }
    let path = fs::canonicalize(&entry.path).map_err(|_| LoadRefusal::Unreadable)?;
    if !registry.admits(&path) {
        return Err(LoadRefusal::OutsideSearchRoots);
    }
    if path != entry.path && quarantine(&path) {
        return Err(LoadRefusal::Quarantined);
    }
    if path.extension().is_none_or(|extension| extension != "clap") {
        return Err(LoadRefusal::InvalidEntry);
    }
    let artifact = crate::private_tempdir().map_err(|_| LoadRefusal::StagingFailed)?;
    let (path, hash) =
        discovery::stage_clap(&path, artifact.path(), registry.limits.max_file_bytes).map_err(
            |error| match error {
                discovery::Error::TooLarge(_) => LoadRefusal::TooLarge,
                discovery::Error::Changed(_) => LoadRefusal::Changed,
                discovery::Error::StagingDestinationIo(_) => LoadRefusal::StagingFailed,
                _ => LoadRefusal::Unreadable,
            },
        )?;
    if hash != entry.hash {
        return Err(LoadRefusal::Changed);
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o500))
        .map_err(|_| LoadRefusal::StagingFailed)?;
    Ok(LoadPlan {
        _artifact: artifact,
        path,
        format: entry.manifest.format,
        class_id: entry.manifest.uid.clone(),
        ports: entry.manifest.ports.clone(),
    })
}

pub const MAX_PLUGIN_STATE_BYTES: usize = 16 * 1024 * 1024;
const STATE_MAGIC: &[u8; 8] = b"XYNSTATE";
const STATE_VERSION: u8 = 1;

#[derive(Debug, PartialEq, Eq)]
pub enum StateRefusal {
    TooLarge,
    Malformed,
    UnsupportedVersion(u8),
    WrongPlugin,
}

/// Validate XYNSTATE framing before passing the opaque payload to the host.
/// O(plugin ID bytes), no allocation and no inspection of the payload.
pub fn validate_state(plan: &LoadPlan, bytes: &[u8]) -> Result<(), StateRefusal> {
    if bytes.len() > MAX_PLUGIN_STATE_BYTES {
        return Err(StateRefusal::TooLarge);
    }
    let body = bytes
        .strip_prefix(STATE_MAGIC)
        .ok_or(StateRefusal::Malformed)?;
    let (&version, body) = body.split_first().ok_or(StateRefusal::Malformed)?;
    if version != STATE_VERSION {
        return Err(StateRefusal::UnsupportedVersion(version));
    }
    let (length, body) = body
        .split_first_chunk::<2>()
        .ok_or(StateRefusal::Malformed)?;
    let length = u16::from_le_bytes(*length) as usize;
    if !(1..=crate::MAX_MANIFEST_TEXT_BYTES).contains(&length) {
        return Err(StateRefusal::Malformed);
    }
    let id = body.get(..length).ok_or(StateRefusal::Malformed)?;
    let id = std::str::from_utf8(id).map_err(|_| StateRefusal::Malformed)?;
    if id != plan.class_id() {
        return Err(StateRefusal::WrongPlugin);
    }
    Ok(())
}
