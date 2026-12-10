use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Write},
    os::unix::fs::MetadataExt,
    path::Path,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

use rustix::fs::{AtFlags, Mode, OFlags, linkat, openat, renameat, unlinkat};
use serde_json::Value;
use xyn_script::{LowerError, MAX_SOURCE_BYTES};

use crate::keymap::valid_script_name;

pub const DEFAULT_SCRIPT_DIR: &str = "$XDG_CONFIG_HOME/xynos/scripts/";
const MAX_CACHE_ENTRIES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptContext {
    /// The host's applied project.get response.
    pub snapshot: Value,
    /// Serialized XynScript channel and plug-in bindings.
    pub bindings: Value,
}

pub trait ScriptHost {
    fn context(&mut self) -> Result<ScriptContext, ScriptError>;
    fn request_id(&mut self) -> String;
    fn fresh_id(&mut self) -> String;
    fn dispatch(&mut self, request: Value) -> Result<(), ScriptError>;
}

#[derive(Debug)]
pub enum ScriptError {
    InvalidName,
    InvalidFile,
    TooLarge,
    Context(serde_json::Error),
    Lower { name: String, error: LowerError },
    Io(io::Error),
    Host(String),
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidName => f.write_str("invalid script name"),
            Self::InvalidFile => f.write_str("script must be a regular file"),
            Self::TooLarge => write!(f, "file exceeds {MAX_SOURCE_BYTES} bytes"),
            Self::Context(error) => write!(f, "invalid script context: {error}"),
            Self::Lower { name, error } => write!(f, "{name}: {error}"),
            Self::Io(error) => error.fmt(f),
            Self::Host(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ScriptError {}
impl From<io::Error> for ScriptError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
impl From<rustix::io::Errno> for ScriptError {
    fn from(error: rustix::io::Errno) -> Self {
        io::Error::from(error).into()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    device: u64,
    inode: u64,
    length: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

fn stamp(file: &File) -> Result<Stamp, ScriptError> {
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(ScriptError::InvalidFile);
    }
    if meta.len() > MAX_SOURCE_BYTES as u64 {
        return Err(ScriptError::TooLarge);
    }
    Ok(Stamp {
        device: meta.dev(),
        inode: meta.ino(),
        length: meta.len(),
        mtime: (meta.mtime(), meta.mtime_nsec()),
        ctime: (meta.ctime(), meta.ctime_nsec()),
    })
}

#[derive(Debug)]
struct Cache {
    stamp: Stamp,
    source: String,
    plan: Option<(ScriptContext, Value)>,
}

#[derive(Debug)]
pub struct ScriptDirectory {
    root: File,
    cached: HashMap<String, Cache>,
}

impl ScriptDirectory {
    /// Pin the host-selected directory. All subsequent file operations
    /// use this descriptor and a single validated filename.
    pub fn open(root: &Path) -> Result<Self, ScriptError> {
        Ok(Self {
            root: directory(root)?,
            cached: HashMap::new(),
        })
    }

    /// Plan and dispatch on the control side. Unchanged files are not
    /// reread. Plans without generated IDs are reused for identical
    /// context; XynScript otherwise replans against the current snapshot.
    pub fn run(&mut self, name: &str, host: &mut impl ScriptHost) -> Result<(), ScriptError> {
        let filename = filename(name)?;
        let file = open_file(&self.root, &filename)?;
        let current = stamp(&file)?;
        if !self
            .cached
            .get(name)
            .is_some_and(|cache| cache.stamp == current)
        {
            let source = read_text(&file)?;
            if stamp(&file)? != current {
                return Err(io::Error::other("script changed while being read").into());
            }
            if self.cached.len() == MAX_CACHE_ENTRIES {
                self.cached.clear();
            }
            self.cached.insert(
                name.into(),
                Cache {
                    stamp: current,
                    source,
                    plan: None,
                },
            );
        }
        let cache = self.cached.get_mut(name).expect("loaded script is cached");
        let context = host.context()?;
        let request_id = host.request_id();
        let request = if let Some((previous, request)) = &cache.plan
            && *previous == context
        {
            let mut request = request.clone();
            request["requestId"] = Value::String(request_id.clone());
            if request.get("transactionId").is_some() {
                request["transactionId"] = Value::String(request_id);
            }
            request
        } else {
            let mut uses_ids = false;
            let request = lower(name, &cache.source, &context, request_id, || {
                uses_ids = true;
                host.fresh_id()
            })?;
            if !uses_ids {
                cache.plan = Some((context, request.clone()));
            }
            request
        };
        host.dispatch(request)
    }

    pub(crate) fn save(
        &self,
        name: &str,
        source: &str,
        overwrite: bool,
    ) -> Result<(), ScriptError> {
        publish(&self.root, &filename(name)?, overwrite, |file| {
            file.write_all(source.as_bytes())
        })
    }
}

pub(crate) fn lower(
    name: &str,
    source: &str,
    context: &ScriptContext,
    request_id: String,
    ids: impl FnMut() -> String,
) -> Result<Value, ScriptError> {
    let snapshot =
        serde_json::from_value(context.snapshot.clone()).map_err(ScriptError::Context)?;
    let bindings =
        serde_json::from_value(context.bindings.clone()).map_err(ScriptError::Context)?;
    let request =
        xyn_script::lower(source, &snapshot, &bindings, request_id, ids).map_err(|error| {
            ScriptError::Lower {
                name: name.into(),
                error,
            }
        })?;
    serde_json::to_value(request).map_err(ScriptError::Context)
}

fn filename(name: &str) -> Result<String, ScriptError> {
    if !valid_script_name(name) {
        return Err(ScriptError::InvalidName);
    }
    Ok(format!("{name}.xyn"))
}

pub(crate) fn directory(path: &Path) -> Result<File, ScriptError> {
    Ok(rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?
    .into())
}

pub(crate) fn open_file(root: &File, filename: &str) -> Result<File, ScriptError> {
    Ok(openat(
        root,
        filename,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?
    .into())
}

pub(crate) fn read_text(file: &File) -> Result<String, ScriptError> {
    stamp(file)?;
    let mut text = String::new();
    file.take(MAX_SOURCE_BYTES as u64 + 1)
        .read_to_string(&mut text)?;
    if text.len() > MAX_SOURCE_BYTES {
        return Err(ScriptError::TooLarge);
    }
    Ok(text)
}

pub(crate) fn publish(
    root: &File,
    filename: &str,
    overwrite: bool,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> Result<(), ScriptError> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let mut attempt = 0;
    let (temp, mut file) = loop {
        let temp = format!(
            ".xyn-input-{}-{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Relaxed)
        );
        match openat(
            root,
            temp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        ) {
            Ok(fd) => break (temp, File::from(fd)),
            Err(rustix::io::Errno::EXIST) if attempt < 32 => attempt += 1,
            Err(error) => return Err(error.into()),
        }
    };
    let staged = (|| -> Result<(), ScriptError> {
        write(&mut file)?;
        file.sync_all()?;
        if overwrite {
            renameat(root, temp.as_str(), root, filename)?;
        } else {
            linkat(root, temp.as_str(), root, filename, AtFlags::empty())?;
        }
        Ok(())
    })();
    let cleanup = unlinkat(root, temp.as_str(), AtFlags::empty());
    staged?;
    if !overwrite {
        cleanup?;
    }
    root.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_write_never_publishes_a_prefix_or_leaves_a_stage() {
        let temp = tempfile::tempdir().unwrap();
        let root = directory(temp.path()).unwrap();
        let result = publish(&root, "take.xyn", false, |output| {
            output.write_all(b"partial")?;
            Err(io::Error::other("injected write failure"))
        });
        assert!(result.is_err());
        assert_eq!(temp.path().read_dir().unwrap().count(), 0);
    }
}
