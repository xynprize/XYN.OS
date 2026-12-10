//! Durable, daemon-readable index of verified scanner results.
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

use rustix::fs::{Mode, OFlags, openat};
use serde::{Deserialize, Serialize};

use crate::{
    Manifest,
    discovery::{ContentHash, open_directory},
    state::{Bounded, MAX_STATE_BYTES, atomic_replace, path_bytes},
};

pub const VERSION: u32 = 1;
pub const MAX_REGISTRY_BYTES: usize = MAX_STATE_BYTES;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    #[serde(with = "path_bytes")]
    pub path: PathBuf,
    pub hash: ContentHash,
    pub manifest: Manifest,
}

#[derive(Debug, Default, PartialEq)]
pub struct Registry {
    pub entries: Vec<Entry>,
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    TooLarge,
    InvalidDocument,
    InvalidEntry,
    Version(u32),
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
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

#[derive(Serialize)]
struct Output<'a> {
    version: u32,
    entries: &'a [Entry],
}

fn parent(path: &Path) -> Result<&Path, Error> {
    if !crate::valid_path(path) {
        return Err(Error::InvalidEntry);
    }
    path.parent().ok_or(Error::InvalidEntry)
}

impl Registry {
    fn validate(&self) -> Result<(), Error> {
        let mut paths = BTreeSet::new();
        if self.entries.iter().any(|entry| {
            !crate::valid_path(&entry.path)
                || !paths.insert(&entry.path)
                || !crate::valid_manifest(&entry.manifest)
        }) {
            return Err(Error::InvalidEntry);
        }
        Ok(())
    }

    /// O(bytes + entries log entries). Parsing is bounded by MAX_REGISTRY_BYTES.
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_REGISTRY_BYTES {
            return Err(Error::TooLarge);
        }
        let header: Header = serde_json::from_slice(bytes).map_err(|_| Error::InvalidDocument)?;
        if header.version != VERSION {
            return Err(Error::Version(header.version));
        }
        let document: Document =
            serde_json::from_slice(bytes).map_err(|_| Error::InvalidDocument)?;
        if document.version != VERSION {
            return Err(Error::Version(document.version));
        }
        let registry = Self {
            entries: document.entries,
        };
        registry.validate()?;
        Ok(registry)
    }

    /// O(path components + registry bytes + entries log entries). This only
    /// reads metadata, with no plugin loads or availability checks.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let directory = open_directory(&fs::canonicalize(parent(path)?)?)?;
        let fd = openat(
            &directory,
            path.file_name().expect("validated path"),
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(io::Error::from)?;
        let file = File::from(fd);
        if !file.metadata()?.is_file() {
            return Err(Error::InvalidDocument);
        }
        let mut bytes = Vec::new();
        file.take(MAX_REGISTRY_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        Self::decode(&bytes)
    }

    /// O(path components + registry bytes + entries log entries). Sync a
    /// private adjacent temporary file, atomically replace, then sync the parent.
    pub fn save(&self, path: &Path) -> Result<(), Error> {
        self.save_before(path, || Ok(()))
    }

    fn save_before(
        &self,
        path: &Path,
        before_publish: impl FnOnce() -> io::Result<()>,
    ) -> Result<(), Error> {
        let directory = fs::canonicalize(parent(path)?)?;
        open_directory(&directory)?;
        self.validate()?;
        let mut bytes = Bounded(Vec::new());
        serde_json::to_writer(
            &mut bytes,
            &Output {
                version: VERSION,
                entries: &self.entries,
            },
        )
        .map_err(|error| {
            if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
                Error::TooLarge
            } else {
                Error::Io(io::Error::other(error))
            }
        })?;
        atomic_replace(
            &directory,
            path.file_name().expect("validated path"),
            &bytes.0,
            before_publish,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_replace_keeps_complete_previous_registry() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("plugins.json");
        let mut registry = Registry {
            entries: vec![Entry {
                path: "/nix/store/test-plugin/lib/clap/a.clap".into(),
                hash: [1; 32],
                manifest: Manifest {
                    vendor: "Fixture".into(),
                    name: "A".into(),
                    format: crate::Format::Clap,
                    uid: "org.xyn.fixture".into(),
                    version: "1".into(),
                    parameters: Vec::new(),
                    ports: Vec::new(),
                },
            }],
        };
        registry.save(&path).unwrap();
        let previous = fs::read(&path).unwrap();
        registry.entries[0].hash = [2; 32];
        assert!(matches!(
            registry.save_before(&path, || Err(io::ErrorKind::Interrupted.into())),
            Err(Error::Io(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), previous);
        assert_eq!(Registry::load(&path).unwrap().entries[0].hash, [1; 32]);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        registry.save(&path).unwrap();
        assert_eq!(Registry::load(&path).unwrap(), registry);
        assert!(matches!(
            Registry::decode(br#"{"version":2,"entries":[]}"#),
            Err(Error::Version(2))
        ));
    }
}
