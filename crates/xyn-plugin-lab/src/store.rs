//! Descriptor-relative publication of the small build registry.

use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use rustix::fs::{Mode, OFlags, RenameFlags, openat, renameat, renameat_with, unlinkat};
use serde::{Deserialize, Serialize};
use xyn_plugin_scan::discovery::open_directory;

use crate::{BuildRecord, Format, Limits, Registry, label, uid, valid_commit};

const NAME: &str = "lab-builds.json";
const VERSION: u32 = 1;
pub(super) const MAX_BYTES: usize = 1024 * 1024;
pub(super) const EMPTY_BYTES: usize = b"{\"version\":1,\"builds\":[]}".len();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarningReason {
    TooLarge,
    Malformed,
    Version(u32),
}

#[derive(Debug, PartialEq, Eq)]
pub struct StoreWarning {
    pub reason: WarningReason,
    pub preserved_name: String,
}

#[derive(Debug)]
pub enum StoreError {
    RecordCapacity { records: usize, limit: usize },
    Io(io::Error),
    TooLarge,
    Encode(serde_json::Error),
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<rustix::io::Errno> for StoreError {
    fn from(error: rustix::io::Errno) -> Self {
        Self::Io(error.into())
    }
}

#[derive(Debug)]
pub struct Load {
    pub registry: Registry,
    pub warning: Option<StoreWarning>,
}

#[derive(Deserialize)]
struct Header {
    version: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    builds: Vec<BuildRecord>,
}

#[derive(Serialize)]
struct DocumentRef<'a> {
    version: u32,
    builds: Vec<&'a BuildRecord>,
}

impl Registry {
    /// Load a bounded registry. O(bytes + build/class index insertions).
    pub fn load(directory: &Path, limits: Limits) -> Result<Load, StoreError> {
        let dir = open_directory(directory)?;
        let mut registry = Self::new(limits);
        let fd = match openat(
            &dir,
            NAME,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => {
                return Ok(Load {
                    registry,
                    warning: None,
                });
            }
            Err(error) => return Err(error.into()),
        };
        let file = File::from(fd);
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "expected regular registry file",
            )
            .into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        let warning = match decode(&bytes) {
            Ok(records) => {
                if records.len() > limits.max_records {
                    return Err(StoreError::RecordCapacity {
                        records: records.len(),
                        limit: limits.max_records,
                    });
                }
                // Continue the persisted clock epoch so newest-first ordering is stable.
                for record in records {
                    registry.tick = registry.tick.max(record.registered_at);
                    let encoded_bytes = record_bytes(&record);
                    registry.insert(record, encoded_bytes);
                }
                None
            }
            Err(reason) => {
                let preserved_name = preserve(&dir)?;
                File::from(dir).sync_all()?;
                Some(StoreWarning {
                    reason,
                    preserved_name,
                })
            }
        };
        Ok(Load { registry, warning })
    }

    /// Save immutable records only, using a synced same-directory replacement. O(bytes).
    pub fn save(&self, directory: &Path) -> Result<(), StoreError> {
        let dir = open_directory(directory)?;
        match rustix::fs::statat(&dir, NAME, rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat)
                if rustix::fs::FileType::from_raw_mode(stat.st_mode)
                    == rustix::fs::FileType::RegularFile => {}
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "expected regular registry file",
                )
                .into());
            }
            Err(rustix::io::Errno::NOENT) => {}
            Err(error) => return Err(error.into()),
        }
        let mut bytes = Capped(Vec::new());
        let document = DocumentRef {
            version: VERSION,
            builds: self.builds.values().map(AsRef::as_ref).collect(),
        };
        serde_json::to_writer(&mut bytes, &document).map_err(|error| {
            if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
                StoreError::TooLarge
            } else {
                StoreError::Encode(error)
            }
        })?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (name, mut file) = loop {
            let name = format!(
                ".lab-{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            match openat(
                &dir,
                &name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            ) {
                Ok(fd) => break (name, File::from(fd)),
                Err(rustix::io::Errno::EXIST) => continue,
                Err(error) => return Err(error.into()),
            }
        };
        let result = (|| -> Result<(), StoreError> {
            file.write_all(&bytes.0)?;
            file.sync_all()?;
            renameat(&dir, &name, &dir, NAME)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = unlinkat(&dir, &name, rustix::fs::AtFlags::empty());
        }
        result?;
        File::from(dir).sync_all()?;
        Ok(())
    }
}

pub(super) fn record_bytes(record: &BuildRecord) -> usize {
    #[derive(Default)]
    struct Count(usize);

    impl Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut count = Count::default();
    serde_json::to_writer(&mut count, record).expect("serializable build record");
    count.0
}

struct Capped(Vec<u8>);

impl Write for Capped {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_BYTES - self.0.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn preserve(dir: &impl std::os::fd::AsFd) -> Result<String, StoreError> {
    for suffix in 0.. {
        let backup = if suffix == 0 {
            format!("{NAME}.corrupt")
        } else {
            format!("{NAME}.{suffix}.corrupt")
        };
        match renameat_with(dir, NAME, dir, &backup, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(backup),
            Err(rustix::io::Errno::EXIST) => (),
            Err(error) => return Err(error.into()),
        }
    }
    unreachable!("unbounded suffix range")
}

fn decode(bytes: &[u8]) -> Result<Vec<BuildRecord>, WarningReason> {
    use std::collections::BTreeSet;
    if bytes.len() > MAX_BYTES {
        return Err(WarningReason::TooLarge);
    }
    if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(WarningReason::Malformed);
    }
    let header: Header = serde_json::from_slice(bytes).map_err(|_| WarningReason::Malformed)?;
    if header.version != VERSION {
        return Err(WarningReason::Version(header.version));
    }
    let document: Document = serde_json::from_slice(bytes).map_err(|_| WarningReason::Malformed)?;
    if document.version != VERSION {
        return Err(WarningReason::Malformed);
    }
    let mut hashes = BTreeSet::new();
    for record in &document.builds {
        let valid = hashes.insert(record.hash)
            && record.format == Format::Vst3
            && label(&record.vendor_version)
            && !record.class_uids.is_empty()
            && record.class_uids.len() <= 512
            && record
                .class_uids
                .iter()
                .all(|value| uid(value).as_deref() == Some(value))
            && record.class_uids.windows(2).all(|pair| pair[0] < pair[1])
            && record.dependencies.len() <= 512
            && record.dependencies.iter().all(|value| label(value))
            && record.dependencies.windows(2).all(|pair| pair[0] < pair[1])
            && record.source_commit.as_deref().is_none_or(valid_commit);
        if !valid {
            return Err(WarningReason::Malformed);
        }
    }
    Ok(document.builds)
}
