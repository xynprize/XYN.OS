//! Control-thread import and non-destructive salvage for engine-produced takes.

mod riff;

use std::{
    fs::{self, File},
    io::{self, Seek, SeekFrom, Write},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

use rustix::fs::{Mode, OFlags, open, openat};
use xyn_media::{AudioFormat, open_waveform_file};
use xyn_protocol::{AssetRegister, AudioClipPlace};

const MAX_BYTES: u64 = 1 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveEncoding {
    Pcm16,
    Pcm24,
    Pcm32,
    Float32,
}

/// Capture geometry and placement from the armed recording operation.
#[derive(Debug, Clone)]
pub struct ExpectedTake {
    pub project_root: PathBuf,
    pub cache_dir: PathBuf,
    pub encoding: WaveEncoding,
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: u64,
    pub track_id: String,
    pub clip_id: String,
    pub start_sample: u64,
    /// Signed correction in asset-rate frames. Defaults to zero.
    /// Positive moves a take that arrived early later in the arrangement.
    pub capture_offset_frames: Option<i64>,
}

#[derive(Debug)]
pub struct TakeImport {
    pub asset: AssetRegister,
    pub clip: AudioClipPlace,
    pub waveform_path: PathBuf,
}

impl TakeImport {
    /// O(argument bytes). The caller submits these commands in one transaction.
    pub fn commands(&self) -> [serde_json::Value; 2] {
        [
            serde_json::json!({"command":"asset.register","args":self.asset}),
            serde_json::json!({"command":"audioClip.place","args":self.clip}),
        ]
    }

    /// Build the transaction against the registry at the caller's expected
    /// revision. O(argument bytes) plus one registry lookup.
    pub fn commands_with_registry(
        &self,
        is_registered: impl FnOnce(&str) -> bool,
    ) -> Vec<serde_json::Value> {
        let [register, place] = self.commands();
        if is_registered(&self.asset.sha256) {
            vec![place]
        } else {
            vec![register, place]
        }
    }
}

#[derive(Debug)]
pub enum TakeImportError {
    Io(io::Error),
    Media(xyn_media::Error),
    InvalidPath,
    InvalidExpected,
    UnsupportedWave,
    MalformedWave(&'static str),
    TruncatedWave,
    AmbiguousRecovery,
    GeometryMismatch {
        encoding: WaveEncoding,
        sample_rate: u32,
        channels: u16,
        frames: u64,
    },
    PlacementOverflow,
    SourceChanged,
}

impl std::fmt::Display for TakeImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Media(e) => e.fmt(f),
            Self::InvalidPath => f.write_str("expected a regular take under the project root"),
            Self::InvalidExpected => f.write_str("invalid armed take geometry"),
            Self::UnsupportedWave => f.write_str("unsupported recording WAVE format"),
            Self::MalformedWave(reason) => write!(f, "malformed WAVE: {reason}"),
            Self::TruncatedWave => f.write_str("WAVE ends before the declared data"),
            Self::AmbiguousRecovery => f.write_str("cannot distinguish PCM from trailing chunks"),
            Self::GeometryMismatch {
                encoding,
                sample_rate,
                channels,
                frames,
            } => write!(
                f,
                "unexpected take geometry: {encoding:?}, {sample_rate} Hz, {channels} channels, {frames} frames"
            ),
            Self::PlacementOverflow => f.write_str("corrected placement is out of range"),
            Self::SourceChanged => f.write_str("take changed while it was being read"),
        }
    }
}

impl std::error::Error for TakeImportError {}

impl From<io::Error> for TakeImportError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
impl From<rustix::io::Errno> for TakeImportError {
    fn from(value: rustix::io::Errno) -> Self {
        Self::Io(value.into())
    }
}
impl From<xyn_media::Error> for TakeImportError {
    fn from(value: xyn_media::Error) -> Self {
        Self::Media(value)
    }
}

type Result<T> = std::result::Result<T, TakeImportError>;
const READ: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);

fn regular(file: File) -> Result<File> {
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(TakeImportError::InvalidPath);
    }
    Ok(file)
}

fn open_relative(root: &Path, relative: &Path) -> Result<File> {
    let mut dir = open(root, READ | OFlags::DIRECTORY, Mode::empty())?;
    let mut parts = relative.components().peekable();
    while let Some(Component::Normal(part)) = parts.next() {
        if parts.peek().is_none() {
            return regular(File::from(openat(&dir, part, READ, Mode::empty())?));
        }
        dir = openat(&dir, part, READ | OFlags::DIRECTORY, Mode::empty())?;
    }
    Err(TakeImportError::InvalidPath)
}

fn unchanged(file: &File, old: &fs::Metadata) -> Result<()> {
    let now = file.metadata()?;
    if (
        old.len(),
        old.mtime(),
        old.mtime_nsec(),
        old.ctime(),
        old.ctime_nsec(),
    ) != (
        now.len(),
        now.mtime(),
        now.mtime_nsec(),
        now.ctime(),
        now.ctime_nsec(),
    ) {
        return Err(TakeImportError::SourceChanged);
    }
    Ok(())
}

/// Validate, hash and index a closed RIFF PCM/Float32 recording.
/// O(file bytes + decoded samples), with the media crate's streaming buffers.
/// Path may be absolute under the project root or relative to that root.
pub fn import_take(path: impl AsRef<Path>, expected: &ExpectedTake) -> Result<TakeImport> {
    let path = path.as_ref();
    let relative = if path.is_absolute() {
        path.strip_prefix(&expected.project_root)
            .map_err(|_| TakeImportError::InvalidPath)?
    } else {
        path
    };
    let name = relative
        .to_str()
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 4096
                && name
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != "..")
        })
        .ok_or(TakeImportError::InvalidPath)?;
    if !(xyn_protocol::MIN_SAMPLE_RATE..=xyn_protocol::MAX_SAMPLE_RATE)
        .contains(&expected.sample_rate)
        || !(1..=crate::MAX_CHANNELS as u16).contains(&expected.channels)
        || expected.frames == 0
    {
        return Err(TakeImportError::InvalidExpected);
    }
    let start = expected
        .start_sample
        .checked_add_signed(expected.capture_offset_frames.unwrap_or_default())
        .filter(|start| start.checked_add(expected.frames).is_some())
        .ok_or(TakeImportError::PlacementOverflow)?;
    let mut file = open_relative(&expected.project_root, relative)?;
    let meta = file.metadata()?;
    let wave = riff::Wave::read(&mut file, meta.len())?;
    let frames = wave.finalized_frames(&mut file)?;
    if (wave.encoding, wave.rate, wave.channels, frames)
        != (
            expected.encoding,
            expected.sample_rate,
            expected.channels,
            expected.frames,
        )
    {
        return Err(TakeImportError::GeometryMismatch {
            encoding: wave.encoding,
            sample_rate: wave.rate,
            channels: wave.channels,
            frames,
        });
    }
    let waveform = open_waveform_file(file.try_clone()?, &expected.cache_dir)?;
    unchanged(&file, &meta)?;
    let info = waveform.info();
    if (
        info.spec.format,
        info.spec.sample_rate,
        info.spec.channels,
        info.frames,
    ) != (
        AudioFormat::Wav,
        expected.sample_rate,
        usize::from(expected.channels),
        expected.frames,
    ) {
        return Err(TakeImportError::MalformedWave(
            "decoded geometry differs from the header",
        ));
    }
    let sha256 = waveform.hash().to_string();
    Ok(TakeImport {
        asset: AssetRegister {
            sha256: sha256.clone(),
            path: name.to_owned(),
            sample_rate: expected.sample_rate,
            frames,
        },
        clip: AudioClipPlace {
            track_id: expected.track_id.clone(),
            clip_id: expected.clip_id.clone(),
            asset_sha256: sha256,
            start_sample: start,
            offset_samples: 0,
            length_samples: frames,
            fades: None,
        },
        waveform_path: waveform.path().to_owned(),
    })
}

#[derive(Debug)]
pub enum Salvaged {
    Recovered {
        original: PathBuf,
        copy: PathBuf,
        frames: u64,
    },
    Unrecoverable {
        path: PathBuf,
        error: TakeImportError,
    },
}

/// Scan a quiescent take directory (no active writer), without following links.
/// O(directory entries + bytes read or copied), fixed-size I/O buffers.
/// Finalized files are ignored. Originals are never written, renamed or removed.
pub fn salvage(directory: impl AsRef<Path>) -> Vec<Salvaged> {
    let directory = directory.as_ref();
    let mut reports = Vec::new();
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            return vec![Salvaged::Unrecoverable {
                path: directory.to_owned(),
                error: error.into(),
            }];
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                reports.push(Salvaged::Unrecoverable {
                    path: directory.to_owned(),
                    error: error.into(),
                });
                continue;
            }
        };
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
            || path
                .file_name()
                .is_some_and(|name| name.as_encoded_bytes().ends_with(b".recovered.wav"))
        {
            continue;
        }
        match recover(&path, directory) {
            Ok(Some(report)) => reports.push(report),
            Ok(None) => {}
            Err(error) => reports.push(Salvaged::Unrecoverable { path, error }),
        }
    }
    reports
}

fn recover(path: &Path, directory: &Path) -> Result<Option<Salvaged>> {
    let mut source = regular(File::from(open(path, READ, Mode::empty())?))?;
    let meta = source.metadata()?;
    let wave = riff::Wave::read(&mut source, meta.len())?;
    if wave.finalized_frames(&mut source).is_ok() {
        return Ok(None);
    }
    let bytes = wave.recoverable_bytes(&mut source)?;
    let frames = bytes / u64::from(wave.block);
    let mut stage = tempfile::NamedTempFile::new_in(directory)?;
    source.rewind()?;
    let prefix_and_data = wave.data_offset + bytes;
    let written = io::copy(
        &mut std::io::Read::take(&mut source, prefix_and_data),
        stage.as_file_mut(),
    )?;
    if written != prefix_and_data {
        return Err(TakeImportError::TruncatedWave);
    }
    unchanged(&source, &meta)?;
    if bytes % 2 != 0 {
        stage.write_all(&[0])?;
    }
    wave.patch(stage.as_file_mut(), bytes)?;
    stage.as_file_mut().rewind()?;
    // Reject invalid (including non-finite) recovered PCM before publication.
    riff::validate_samples(stage.as_file_mut(), wave, bytes)?;
    stage.as_file().sync_all()?;
    let mut name = path
        .file_stem()
        .ok_or(TakeImportError::InvalidPath)?
        .to_os_string();
    name.push(".recovered.wav");
    let copy = directory.join(name);
    match stage.persist_noclobber(&copy) {
        Ok(_) => {}
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            if existing_copy_matches(error.file.as_file(), &copy)? {
                return Ok(None);
            }
            return Err(error.error.into());
        }
        Err(error) => return Err(error.error.into()),
    }
    File::open(directory)?.sync_all()?;
    Ok(Some(Salvaged::Recovered {
        original: path.to_owned(),
        copy,
        frames,
    }))
}

fn existing_copy_matches(mut staged: &File, path: &Path) -> Result<bool> {
    use std::io::{BufRead, BufReader};
    let copy = regular(File::from(open(path, READ, Mode::empty())?))?;
    let initial = copy.metadata()?;
    if initial.len() != staged.metadata()?.len() {
        return Ok(false);
    }
    let mut reader = BufReader::new(&copy);
    staged.seek(SeekFrom::Start(0))?;
    let mut expected = BufReader::new(staged);
    loop {
        let a = reader.fill_buf()?;
        let b = expected.fill_buf()?;
        let n = a.len().min(b.len());
        if a[..n] != b[..n] {
            return Ok(false);
        }
        if n == 0 {
            unchanged(&copy, &initial)?;
            return Ok(a.is_empty() && b.is_empty());
        }
        reader.consume(n);
        expected.consume(n);
    }
}
