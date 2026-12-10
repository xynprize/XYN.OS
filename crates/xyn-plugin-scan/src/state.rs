//! Versioned scanner state. Storage is explicit and owned by the calling user.

use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};

use crate::{Failure, Manifest, discovery::ContentHash};

pub const FILE_NAME: &str = "scanner-state.json";
pub const MAX_STATE_BYTES: usize = 1024 * 1024;
const VERSION: u32 = 1;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub entries: Vec<Entry>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    #[serde(with = "path_bytes")]
    pub path: PathBuf,
    pub hash: ContentHash,
    pub state: SavedStatus,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum SavedStatus {
    Waiting { attempts: u32, remaining_ms: u64 },
    KnownGood(Manifest),
    Quarantined { attempts: u32, reason: Failure },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
    TooLarge,
    Malformed,
    Version(u32),
    InvalidEntry,
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Invalid(Invalid),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Warning {
    pub reason: Invalid,
    pub preserved_path: PathBuf,
}

#[derive(Debug)]
pub struct Loaded {
    pub snapshot: Snapshot,
    pub warning: Option<Warning>,
}

#[derive(Deserialize)]
struct Header {
    version: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    entries: Vec<Entry>,
}

impl Snapshot {
    /// O(input bytes + entries log entries), bounded by MAX_STATE_BYTES.
    pub fn decode(bytes: &[u8]) -> Result<Self, Invalid> {
        if bytes.len() > MAX_STATE_BYTES {
            return Err(Invalid::TooLarge);
        }
        if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
            return Err(Invalid::Malformed);
        }
        let header: Header = serde_json::from_slice(bytes).map_err(|_| Invalid::Malformed)?;
        if header.version != VERSION {
            return Err(Invalid::Version(header.version));
        }
        let document: Document = serde_json::from_slice(bytes).map_err(|_| Invalid::Malformed)?;
        if document.version != VERSION {
            return Err(Invalid::Version(document.version));
        }
        let snapshot = Self {
            entries: document.entries,
        };
        snapshot.validate()?;
        Ok(snapshot)
    }

    pub(crate) fn validate(&self) -> Result<(), Invalid> {
        let mut seen = BTreeSet::new();
        for entry in &self.entries {
            if !crate::valid_path(&entry.path)
                || !seen.insert(&entry.path)
                || matches!(&entry.state, SavedStatus::KnownGood(manifest) if !crate::valid_manifest(manifest))
            {
                return Err(Invalid::InvalidEntry);
            }
        }
        Ok(())
    }

    /// Load bounded state. Preserve corrupt and unsupported files with a .corrupt suffix.
    pub fn load(directory: &Path) -> Result<Loaded, Error> {
        let path = directory.join(FILE_NAME);
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(
                rustix::fs::OFlags::NOFOLLOW.bits() as i32
                    | rustix::fs::OFlags::NONBLOCK.bits() as i32,
            )
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Loaded {
                    snapshot: Self::default(),
                    warning: None,
                });
            }
            Err(error) => return Err(error.into()),
        };
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "scanner state must be a regular file",
            )
            .into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_STATE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        match Self::decode(&bytes) {
            Ok(snapshot) => Ok(Loaded {
                snapshot,
                warning: None,
            }),
            Err(reason) => {
                let preserved_path = preserve(directory, &path)?;
                Ok(Loaded {
                    snapshot: Self::default(),
                    warning: Some(Warning {
                        reason,
                        preserved_path,
                    }),
                })
            }
        }
    }

    /// O(serialized bytes + entries log entries), including file and directory sync.
    pub fn save(&self, directory: &Path) -> Result<(), Error> {
        self.save_inner(directory, || Ok(()))
    }

    fn save_inner(
        &self,
        directory: &Path,
        before_rename: impl FnOnce() -> io::Result<()>,
    ) -> Result<(), Error> {
        self.validate().map_err(Error::Invalid)?;
        let mut bytes = Bounded(format!("{{\"version\":{VERSION},\"entries\":[").into_bytes());
        let mut sep = false;
        for optional in [false, true] {
            for entry in self
                .entries
                .iter()
                .filter(|entry| matches!(entry.state, SavedStatus::KnownGood(_)) == optional)
            {
                let remaining =
                    MAX_STATE_BYTES.saturating_sub(bytes.0.len() + usize::from(sep) + 2);
                let mut candidate = Bounded(Vec::new());
                match serde_json::to_writer(&mut candidate, entry) {
                    Ok(()) if candidate.0.len() <= remaining => {
                        if sep {
                            bytes.0.push(b',');
                        }
                        sep = true;
                        bytes.0.extend_from_slice(&candidate.0);
                    }
                    Ok(()) => {
                        if !optional {
                            return Err(Error::Invalid(Invalid::TooLarge));
                        }
                    }
                    Err(error) if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) => {
                        if !optional {
                            return Err(Error::Invalid(Invalid::TooLarge));
                        }
                    }
                    Err(error) => return Err(Error::Io(io::Error::other(error))),
                }
            }
        }
        bytes.0.extend_from_slice(b"]}");
        atomic_replace(directory, FILE_NAME.as_ref(), &bytes.0, before_rename).map_err(Error::Io)
    }
}

pub(crate) fn atomic_replace(
    directory: &Path,
    name: &std::ffi::OsStr,
    bytes: &[u8],
    before_rename: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    use rustix::fs::{AtFlags, Mode, OFlags, fsync, open, openat, renameat, unlinkat};

    let directory = open(
        directory,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let (temp, mut file) = loop {
        let temp = format!(
            ".xyn-scan-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        match openat(
            &directory,
            temp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        ) {
            Ok(file) => break (temp, File::from(file)),
            Err(rustix::io::Errno::EXIST) => continue,
            Err(error) => return Err(error.into()),
        }
    };
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        before_rename()?;
        renameat(&directory, temp.as_str(), &directory, name)?;
        fsync(&directory)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = unlinkat(&directory, temp.as_str(), AtFlags::empty());
    }
    result
}

pub(crate) struct Bounded(pub(crate) Vec<u8>);
impl Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_STATE_BYTES - self.0.len() {
            return Err(io::Error::from(io::ErrorKind::FileTooLarge));
        }
        self.0.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn preserve(directory: &Path, path: &Path) -> io::Result<PathBuf> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    for index in 0.. {
        let name = if index == 0 {
            format!("{FILE_NAME}.corrupt")
        } else {
            format!("{FILE_NAME}.{index}.corrupt")
        };
        let target = directory.join(name);
        match renameat_with(CWD, path, CWD, &target, RenameFlags::NOREPLACE) {
            Ok(()) => {
                File::open(directory)?.sync_all()?;
                return Ok(target);
            }
            Err(rustix::io::Errno::EXIST) => continue,
            Err(error) => return Err(error.into()),
        }
    }
    unreachable!("unbounded iterator")
}

pub(crate) mod path_bytes {
    use super::*;
    use std::ffi::OsString;

    pub fn serialize<S: serde::Serializer>(value: &Path, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(value.as_os_str().as_bytes())
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<PathBuf, D::Error> {
        Vec::<u8>::deserialize(deserializer).map(|bytes| PathBuf::from(OsString::from_vec(bytes)))
    }
}

pub(crate) mod error_kind {
    use super::*;

    pub fn serialize<S: serde::Serializer>(
        value: &io::ErrorKind,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match value {
            io::ErrorKind::NotFound => "not_found",
            io::ErrorKind::PermissionDenied => "permission_denied",
            io::ErrorKind::InvalidInput => "invalid_input",
            io::ErrorKind::InvalidData => "invalid_data",
            io::ErrorKind::Interrupted => "interrupted",
            io::ErrorKind::TimedOut => "timed_out",
            _ => "other",
        })
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<io::ErrorKind, D::Error> {
        match String::deserialize(deserializer)?.as_str() {
            "not_found" => Ok(io::ErrorKind::NotFound),
            "permission_denied" => Ok(io::ErrorKind::PermissionDenied),
            "invalid_input" => Ok(io::ErrorKind::InvalidInput),
            "invalid_data" => Ok(io::ErrorKind::InvalidData),
            "interrupted" => Ok(io::ErrorKind::Interrupted),
            "timed_out" => Ok(io::ErrorKind::TimedOut),
            "other" => Ok(io::ErrorKind::Other),
            _ => Err(serde::de::Error::custom("unknown I/O error category")),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn invalid_versions_are_preserved_and_failed_save_keeps_previous_state() {
        let dir = std::env::temp_dir().join(format!("xyn-scan-state-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        for (bytes, reason) in [
            (b"{".as_slice(), Invalid::Malformed),
            (
                br#"{"version":2,"entries":[]}"#.as_slice(),
                Invalid::Version(2),
            ),
        ] {
            fs::write(&path, bytes).unwrap();
            let got = Snapshot::load(&dir).unwrap();
            assert!(got.snapshot.entries.is_empty());
            let warning = got.warning.unwrap();
            assert_eq!(warning.reason, reason);
            assert_eq!(fs::read(warning.preserved_path).unwrap(), bytes);
            assert!(!path.exists());
        }
        let old = Snapshot {
            entries: vec![Entry {
                path: "/fixture/plugin.clap".into(),
                hash: [3; 32],
                state: SavedStatus::Quarantined {
                    attempts: 3,
                    reason: Failure::Timeout,
                },
            }],
        };
        old.save(&dir).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(Snapshot::load(&dir).unwrap().snapshot, old);
        assert!(
            Snapshot::default()
                .save_inner(&dir, || Err(io::Error::other("before rename")))
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        fs::remove_dir_all(&dir).unwrap();
    }
}
