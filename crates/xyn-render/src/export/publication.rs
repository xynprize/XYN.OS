use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use rustix::fs::{CWD, FlockOperation, Mode, OFlags, RenameFlags, flock, open, renameat_with};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tempfile::NamedTempFile;

use super::{REPORT_SCHEMA_VERSION, Report};
use crate::Result;

pub(super) const REJECTED_REPORT_KIND: &str = "xyn-render.rejected";
const OUTPUT_KIND: &str = "xyn-render.output";
const STEM_KIND: &str = "xyn-render.stem";
const MAX_REPORT_BYTES: u64 = 4096;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Ownership {
    schema_version: u32,
    kind: String,
    wav_sha256: String,
    /// Hash of the WAV this report replaces, kept only while the
    /// replacement is in flight. A run killed between the report and WAV
    /// renames leaves the new report beside that WAV; the next run
    /// recognises the pair as its own and finishes the job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_wav_sha256: Option<String>,
}

impl Ownership {
    /// Marker for a single-WAV export that replaces `previous`, the hash of
    /// the WAV now at the destination, if any.
    pub(super) fn for_output(path: &Path, previous: Option<String>) -> Result<Self> {
        Ok(Self {
            schema_version: REPORT_SCHEMA_VERSION,
            kind: OUTPUT_KIND.into(),
            wav_sha256: xyn_media::hash_file(path)?.to_string(),
            previous_wav_sha256: previous,
        })
    }

    /// Forget the replaced WAV once the new one is in place, so a copy of
    /// it restored later is not mistaken for an interrupted replacement.
    pub(super) fn settle(&mut self) {
        self.previous_wav_sha256 = None;
    }

    /// Marker for a member of a stem bundle. Its own kind keeps a separate
    /// single-WAV export saved inside the bundle from passing as a member.
    pub(super) fn for_stem(path: &Path) -> Result<Self> {
        Ok(Self {
            schema_version: REPORT_SCHEMA_VERSION,
            kind: STEM_KIND.into(),
            wav_sha256: xyn_media::hash_file(path)?.to_string(),
            previous_wav_sha256: None,
        })
    }
}

/// What a single-WAV export found at its destination and may replace.
#[derive(Default)]
pub(super) struct Existing {
    /// Hash of the owned WAV at the destination.
    pub(super) wav: Option<String>,
    /// Whether an owned report is at the destination.
    pub(super) report: bool,
}

#[derive(Deserialize)]
struct OutputMarker {
    ownership: Ownership,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RejectionMarker {
    schema_version: u32,
    kind: String,
    clipped: bool,
}

fn marker<T: DeserializeOwned>(path: &Path) -> Option<T> {
    // Avoid opening symlinks, blocking devices or implausibly large reports.
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_REPORT_BYTES {
        return None;
    }
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .ok()?;
    let file = File::from(fd);
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_REPORT_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_REPORT_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

pub(super) fn append(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

pub(super) fn check_inputs(parent: &Path, paths: &[&Path], inputs: &[PathBuf]) -> Result<()> {
    let root = parent.canonicalize()?;
    let identity = |path: &Path| fs::metadata(path).ok().map(|meta| (meta.dev(), meta.ino()));
    let input_ids: BTreeSet<_> = inputs.iter().filter_map(|input| identity(input)).collect();
    for destination in paths {
        let name = destination
            .file_name()
            .ok_or("output must name a file or directory")?;
        let canonical = root.join(name);
        let resolved = canonical.canonicalize().ok();
        if inputs.iter().any(|input| {
            input.starts_with(&canonical)
                || resolved
                    .as_ref()
                    .is_some_and(|target| input.starts_with(target))
        }) || identity(&canonical).is_some_and(|id| input_ids.contains(&id))
        {
            return Err(format!(
                "output path collides with a render input: {}",
                destination.display()
            )
            .into());
        }
    }
    Ok(())
}

pub(super) fn lock(parent: &Path) -> io::Result<File> {
    let directory = File::open(parent)?;
    flock(&directory, FlockOperation::LockExclusive)?;
    Ok(directory)
}

pub(super) fn write_report(parent: &Path, report: &Report) -> Result<NamedTempFile> {
    let mut staged = NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut staged, report)?;
    staged.write_all(b"\n")?;
    staged.as_file().sync_all()?;
    Ok(staged)
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn conflict(path: &Path) -> Box<dyn std::error::Error> {
    format!("render output path conflict: {}", path.display()).into()
}

fn marked(report: &Path, kind: &str) -> Result<Ownership> {
    let marked = marker::<OutputMarker>(report)
        .ok_or_else(|| conflict(report))?
        .ownership;
    if marked.schema_version != REPORT_SCHEMA_VERSION || marked.kind != kind {
        return Err(conflict(report));
    }
    Ok(marked)
}

fn wav_hash(wav: &Path) -> Result<String> {
    if !fs::symlink_metadata(wav)?.is_file() {
        return Err(conflict(wav));
    }
    Ok(xyn_media::hash_file(wav)?.to_string())
}

/// Check a single-WAV destination. Besides an absent or complete owned
/// pair, accept the two states a run killed between its renames leaves:
/// the new report beside the WAV it replaces, or a first report alone.
pub(super) fn pair_exists(wav: &Path, report: &Path) -> Result<Existing> {
    match (present(wav)?, present(report)?) {
        (false, false) => Ok(Existing::default()),
        (true, true) => {
            let marked = marked(report, OUTPUT_KIND)?;
            let hash = wav_hash(wav)?;
            if hash != marked.wav_sha256 && marked.previous_wav_sha256.as_ref() != Some(&hash) {
                return Err(conflict(wav));
            }
            Ok(Existing {
                wav: Some(hash),
                report: true,
            })
        }
        (false, true) => {
            if marked(report, OUTPUT_KIND)?.previous_wav_sha256.is_some() {
                return Err(conflict(report));
            }
            Ok(Existing {
                wav: None,
                report: true,
            })
        }
        (true, false) => Err(conflict(wav)),
    }
}

fn stem_exists(wav: &Path, report: &Path) -> Result<()> {
    if !present(report)? {
        return Err(conflict(wav));
    }
    // Bundles from before stem markers used the single-export kind, which a
    // separate export saved in the bundle also carries, so neither can be
    // shown to belong to the bundle. Say so rather than a bare conflict.
    if marked(report, OUTPUT_KIND).is_ok() {
        return Err(format!(
            "render output path conflict: {} is marked as a single-WAV export, not a stem \
             (a bundle from an older xyn-render, or a separate export saved in it); \
             export the stems to a new directory",
            wav.display()
        )
        .into());
    }
    if wav_hash(wav)? != marked(report, STEM_KIND)?.wav_sha256 {
        return Err(conflict(wav));
    }
    Ok(())
}

pub(super) fn bundle_exists(path: &Path, inputs: &[PathBuf]) -> Result<bool> {
    if !present(path)? {
        return Ok(false);
    }
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(conflict(path));
    }
    let entries: BTreeSet<_> = fs::read_dir(path)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<_>>()?;
    if !entries.contains(std::ffi::OsStr::new("mix.wav")) {
        return Err(conflict(path));
    }
    for entry in &entries {
        let name = entry.to_str().ok_or_else(|| conflict(&path.join(entry)))?;
        if name.ends_with(".wav") {
            let wav = path.join(name);
            let report = append(&wav, ".json");
            check_inputs(path, &[&wav, &report], inputs)?;
            stem_exists(&wav, &report)?;
        } else {
            let paired = name
                .strip_suffix(".json")
                .filter(|wav| wav.ends_with(".wav"));
            if !paired.is_some_and(|name| entries.contains(std::ffi::OsStr::new(name))) {
                return Err(conflict(&path.join(entry)));
            }
        }
    }
    Ok(true)
}

fn replace(staged: &Path, destination: &Path, existed: bool) -> io::Result<()> {
    let flags = if existed {
        RenameFlags::EXCHANGE
    } else {
        RenameFlags::NOREPLACE
    };
    renameat_with(CWD, staged, CWD, destination, flags)?;
    Ok(())
}

pub(super) fn publish_bundle(
    staged: &Path,
    destination: &Path,
    directory: &File,
    existed: bool,
) -> Result<()> {
    let staged_parent = File::open(super::plan::directory(staged))?;
    File::open(staged)?.sync_all()?;
    replace(staged, destination, existed)?;
    staged_parent.sync_all()?;
    directory.sync_all()?;
    Ok(())
}

/// Publish report then WAV, and then the settled report when replacing a
/// WAV. Every file is staged before the first exchange, and a failed
/// step puts back what the earlier steps replaced, so a failed export
/// leaves the prior pair as it was.
pub(super) fn publish_pair(
    staged_wav: &Path,
    wav: &Path,
    staged_report: &Path,
    report: &Path,
    existing: &Existing,
    settled_report: Option<&Path>,
) -> Result<()> {
    replace(staged_report, report, existing.report)?;
    let wav_step = (wav, staged_wav, existing.wav.is_some());
    let report_step = (report, staged_report, existing.report);
    if let Err(error) = replace(staged_wav, wav, existing.wav.is_some()) {
        return Err(roll_back(error, &[report_step]));
    }
    // Exchange, so the in-flight report lands on the settled report's
    // temporary path and is removed with it.
    if let Some(settled) = settled_report
        && let Err(error) = replace(settled, report, true)
    {
        return Err(roll_back(error, &[wav_step, report_step]));
    }
    Ok(())
}

/// Undo publication steps, newest first. Each step is (destination,
/// staged path, whether the destination existed before).
fn roll_back(error: io::Error, steps: &[(&Path, &Path, bool)]) -> Box<dyn std::error::Error> {
    for &(destination, staged, existed) in steps {
        if let Err(rollback) = replace(destination, staged, existed) {
            return io::Error::other(format!(
                "publication failed ({error}) and rollback of {} failed ({rollback})",
                destination.display()
            ))
            .into();
        }
    }
    error.into()
}

fn owned_rejection(path: &Path) -> bool {
    marker::<RejectionMarker>(path).is_some_and(|marker| {
        marker.kind == REJECTED_REPORT_KIND
            && marker.schema_version == REPORT_SCHEMA_VERSION
            && marker.clipped
    })
}

pub(super) fn publish_rejection(staged: &Path, rejected: &Path) -> Result<()> {
    let existed = present(rejected)?;
    if existed && !owned_rejection(rejected) {
        return Err(conflict(rejected));
    }
    replace(staged, rejected, existed)?;
    Ok(())
}

pub(super) fn clear_rejection(rejected: &Path) -> io::Result<()> {
    if owned_rejection(rejected) {
        match fs::remove_file(rejected) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_settled_report_puts_the_prior_pair_back() {
        let directory = tempfile::tempdir().unwrap();
        let path = |name: &str| directory.path().join(name);
        for (name, bytes) in [
            ("out.wav", "old wav"),
            ("out.wav.json", "old report"),
            ("staged.wav", "new wav"),
            ("staged.json", "in-flight report"),
            ("settled.json", "settled report"),
        ] {
            fs::write(path(name), bytes).unwrap();
        }
        let existing = Existing {
            wav: Some("old".into()),
            report: true,
        };
        let publish = |settled: &Path| {
            publish_pair(
                &path("staged.wav"),
                &path("out.wav"),
                &path("staged.json"),
                &path("out.wav.json"),
                &existing,
                Some(settled),
            )
        };
        assert!(publish(&path("missing.json")).is_err());
        let read = |name: &str| fs::read_to_string(path(name)).unwrap();
        assert_eq!(read("out.wav"), "old wav");
        assert_eq!(read("out.wav.json"), "old report");
        assert_eq!(read("staged.wav"), "new wav");
        assert_eq!(read("staged.json"), "in-flight report");

        publish(&path("settled.json")).unwrap();
        assert_eq!(read("out.wav"), "new wav");
        assert_eq!(read("out.wav.json"), "settled report");
        assert_eq!(read("staged.wav"), "old wav");
        assert_eq!(read("settled.json"), "in-flight report");
    }
}
