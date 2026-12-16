//! Control-thread audio import and content-addressed waveform caches.

mod audio;
mod mp3;
mod resample;
mod slices;
mod wav;
mod waveform;

use std::fmt::{self, Display, Formatter, Write as _};
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use sha2::{Digest, Sha256};

pub use audio::{
    AudioFormat, AudioInfo, AudioSpec, MAX_CHANNELS, decode_file, decode_file_from,
    decode_verified_file,
};
pub use resample::{resample_file, resample_pcm};
pub use slices::{Onset, OnsetSettings, detect_onsets, grid_starts, snap_slices};
pub use wav::{WavEncoding, WavOptions, WavReport, WavStream, export_wav};
pub use waveform::{
    LiveWaveform, LiveWaveformReader, LiveWaveformSnapshot, Peak, Waveform, Zoom, open_waveform,
    open_waveform_file,
};

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Empty,
    Truncated(&'static str),
    Corrupt(&'static str),
    Unsupported(&'static str),
    ResourceLimit(&'static str),
    SourceChanged,
    HashMismatch,
    InvalidCache(&'static str),
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => err.fmt(f),
            Self::Empty => f.write_str("file contains no audio frames"),
            Self::Truncated(reason) => write!(f, "truncated audio: {reason}"),
            Self::Corrupt(reason) => write!(f, "corrupt audio: {reason}"),
            Self::Unsupported(reason) => write!(f, "unsupported audio: {reason}"),
            Self::ResourceLimit(reason) => write!(f, "audio limit reached: {reason}"),
            Self::SourceChanged => f.write_str("audio source changed during import"),
            Self::HashMismatch => f.write_str("audio source hash mismatch"),
            Self::InvalidCache(reason) => write!(f, "invalid waveform cache: {reason}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// SHA-256 of the complete encoded file, including container metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AssetHash(pub [u8; 32]);

impl Display for AssetHash {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for byte in self.0 {
            f.write_char(char::from(HEX[usize::from(byte >> 4)]))?;
            f.write_char(char::from(HEX[usize::from(byte & 15)]))?;
        }
        Ok(())
    }
}

/// Hash a file in O(encoded bytes) time with a fixed 64 KiB buffer.
pub fn hash_file(path: impl AsRef<Path>) -> Result<AssetHash, Error> {
    hash_reader(File::open(path)?)
}

fn hash_reader(mut reader: impl Read) -> Result<AssetHash, Error> {
    let mut hasher = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(AssetHash(hasher.finalize().into())),
            Ok(count) => hasher.update(&buffer[..count]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err.into()),
        }
    }
}

fn ensure_unchanged(file: &File, before: &Metadata) -> Result<(), Error> {
    let after = file.metadata()?;
    if before.len() != after.len()
        || before.mtime() != after.mtime()
        || before.mtime_nsec() != after.mtime_nsec()
        || before.ctime() != after.ctime()
        || before.ctime_nsec() != after.ctime_nsec()
    {
        return Err(Error::SourceChanged);
    }
    Ok(())
}
