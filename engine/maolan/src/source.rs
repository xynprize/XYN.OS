//! Source files the engine is about to play: are they the registered bytes, and can Maolan play
//! them the way the model means?
//!
//! The model names an asset by its SHA-256 and places clips in source samples. Maolan 0.4.29
//! reads the file at the asset's path while it plays, so the adapter checks, before a clip
//! reaches the engine:
//!
//! - the bytes still hash to the registered SHA-256 (a file replaced at the same path, or a
//!   project reopened after its source changed, is refused instead of played under the old
//!   identity);
//! - it is an uncompressed PCM or 32-bit float WAV with a readable header, at the engine rate.
//!   That is the only kind of file Maolan streams with exact seeks (`SeekableStreamingClipBuffer`);
//!   its other decoder starts at the top of the file whatever the clip's offset, and a file it
//!   cannot decode is accepted and then stays silent.
//!
//! Hashing reads the whole file, so results are cached per path and reused while the file's
//! identity (device, inode, size, change time) stays the same. Undo, redo and reopening a
//! project therefore cost one `stat` per source after the first check.

use std::{
    cell::RefCell,
    collections::HashMap,
    fs::{File, Metadata, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

/// What Maolan's exact-seek WAV path needs to know about a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WavLayout {
    pub(crate) channels: u16,
    pub(crate) sample_rate: u32,
    pub(crate) frames: u64,
}

/// Why a file is not a WAV the adapter can play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WavProblem {
    /// Not a readable RIFF/WAVE file: damaged, truncated, or another format.
    Unreadable(String),
    /// A valid WAV in an encoding Maolan would not stream with exact seeks.
    Encoding(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Inspected {
    pub(crate) sha256: String,
    pub(crate) layout: Result<WavLayout, WavProblem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    ctime: (i64, i64),
    mtime: (i64, i64),
}

impl Stamp {
    fn of(meta: &Metadata) -> Self {
        Self {
            dev: meta.dev(),
            ino: meta.ino(),
            len: meta.len(),
            ctime: (meta.ctime(), meta.ctime_nsec()),
            mtime: (meta.mtime(), meta.mtime_nsec()),
        }
    }
}

/// Cache of inspected source files, keyed by absolute path.
#[derive(Debug, Default)]
pub(crate) struct Sources {
    seen: RefCell<HashMap<PathBuf, (Stamp, Inspected)>>,
}

impl Sources {
    /// Hash and parse `path`, or reuse the last result if the file is unchanged. O(1) for an
    /// unchanged file, otherwise O(file size).
    /// Only regular files are read: a FIFO or a device at a source path is refused without
    /// blocking the control thread.
    pub(crate) fn inspect(&self, path: &Path) -> io::Result<Inspected> {
        let mut file = open_regular(path)?;
        let before = Stamp::of(&file.metadata()?);
        if let Some((stamp, inspected)) = self.seen.borrow().get(path)
            && *stamp == before
        {
            return Ok(inspected.clone());
        }
        let sha256 = sha256(&mut file)?;
        file.seek(SeekFrom::Start(0))?;
        let layout = wav_layout(&mut file, before.len)?;
        // Written to meanwhile, or the path now names another file.
        if Stamp::of(&file.metadata()?) != before || Stamp::of(&std::fs::metadata(path)?) != before
        {
            return Err(io::Error::other(format!(
                "{} changed while it was being read",
                path.display()
            )));
        }
        let inspected = Inspected { sha256, layout };
        self.seen
            .borrow_mut()
            .insert(path.to_path_buf(), (before, inspected.clone()));
        Ok(inspected)
    }
}

/// Open without blocking (a FIFO with no writer would block a plain open) and keep only a
/// regular file, judged on the opened handle.
fn open_regular(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a regular file", path.display()),
        ));
    }
    Ok(file)
}

fn sha256(file: &mut File) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        match file.read(&mut buffer)? {
            0 => break,
            read => hasher.update(&buffer[..read]),
        }
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Parse the RIFF/WAVE header the way Maolan 0.4.29's `parse_wav_pcm_layout` does, and accept
/// only what its exact-seek path decodes: integer PCM at 8, 16, 24 or 32 bits, or 32-bit float.
/// The outer `io::Result` is for I/O failures; a file that is not a usable WAV is a
/// [`WavProblem`].
/// Larger than any fmt chunk a WAV writer produces (WAVE_FORMAT_EXTENSIBLE is 40 bytes).
const MAX_FMT_CHUNK: u64 = 1024;

fn wav_layout(file: &mut File, len: u64) -> io::Result<Result<WavLayout, WavProblem>> {
    let unreadable = |why: &str| Ok(Err(WavProblem::Unreadable(why.into())));
    let mut riff = [0u8; 12];
    if file.read_exact(&mut riff).is_err() || &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        return unreadable("not a RIFF/WAVE file");
    }
    let mut format = None;
    let mut data = None;
    while data.is_none() {
        let mut header = [0u8; 8];
        if file.read_exact(&mut header).is_err() {
            break;
        }
        let size = u64::from(u32::from_le_bytes([
            header[4], header[5], header[6], header[7],
        ]));
        let start = file.stream_position()?;
        if &header[0..4] == b"fmt " {
            // A real fmt chunk is 16 to 40 bytes; the cap keeps a crafted size from
            // allocating up to the file's length.
            if !(16..=MAX_FMT_CHUNK).contains(&size) || start + size > len {
                return unreadable("damaged fmt chunk");
            }
            let mut fmt = vec![0u8; size as usize];
            file.read_exact(&mut fmt)?;
            let mut tag = u16::from_le_bytes([fmt[0], fmt[1]]);
            // WAVE_FORMAT_EXTENSIBLE carries the real tag at the start of its SubFormat GUID.
            if tag == 0xFFFE && fmt.len() >= 26 {
                tag = u16::from_le_bytes([fmt[24], fmt[25]]);
            }
            let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            let sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            format = Some((tag, channels, sample_rate, bits));
        } else if &header[0..4] == b"data" {
            data = Some((start, size));
        }
        file.seek(SeekFrom::Start(start + size + (size & 1)))?;
    }
    let Some((tag, channels, sample_rate, bits)) = format else {
        return unreadable("no fmt chunk");
    };
    let Some((data_start, data_len)) = data else {
        return unreadable("no data chunk");
    };
    if data_start + data_len > len {
        return unreadable("truncated: the data chunk runs past the end of the file");
    }
    let encoding = |why: String| Ok(Err(WavProblem::Encoding(why)));
    match (tag, bits) {
        (1, 8 | 16 | 24 | 32) | (3, 32) => {}
        (1, _) => return encoding(format!("{bits}-bit PCM")),
        (3, _) => return encoding(format!("{bits}-bit float")),
        _ => return encoding(format!("WAV codec {tag:#06x}")),
    }
    if channels == 0 || sample_rate == 0 {
        return unreadable("no channels or no sample rate");
    }
    let block = u64::from(channels) * u64::from(bits / 8);
    Ok(Ok(WavLayout {
        channels,
        sample_rate,
        frames: data_len / block,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(path: &Path) -> Result<WavLayout, WavProblem> {
        let mut file = File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        wav_layout(&mut file, len).unwrap()
    }

    fn wav(dir: &Path, name: &str, spec: hound::WavSpec, frames: u32) -> PathBuf {
        let path = dir.join(name);
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..frames * u32::from(spec.channels) {
            match spec.sample_format {
                hound::SampleFormat::Float => writer.write_sample(0.25f32).unwrap(),
                hound::SampleFormat::Int => writer.write_sample(1i32).unwrap(),
            }
        }
        writer.finalize().unwrap();
        path
    }

    fn spec(channels: u16, bits: u16, float: bool) -> hound::WavSpec {
        hound::WavSpec {
            channels,
            sample_rate: 48_000,
            bits_per_sample: bits,
            sample_format: if float {
                hound::SampleFormat::Float
            } else {
                hound::SampleFormat::Int
            },
        }
    }

    #[test]
    fn layouts_match_what_maolan_streams() {
        let dir = crate::tests::scratch();
        for (bits, float) in [(16, false), (24, false), (32, false), (32, true)] {
            let path = wav(
                &dir,
                &format!("{bits}{float}.wav"),
                spec(2, bits, float),
                100,
            );
            assert_eq!(
                layout(&path),
                Ok(WavLayout {
                    channels: 2,
                    sample_rate: 48_000,
                    frames: 100
                }),
                "{bits} bits, float {float}"
            );
        }
        let flac = dir.join("song.flac");
        std::fs::write(&flac, b"fLaC\0\0\0\x22 not really").unwrap();
        assert!(matches!(layout(&flac), Err(WavProblem::Unreadable(_))));
        let good = wav(&dir, "cut.wav", spec(1, 16, false), 1000);
        let bytes = std::fs::read(&good).unwrap();
        let cut = dir.join("cut-short.wav");
        std::fs::write(&cut, &bytes[..bytes.len() / 2]).unwrap();
        assert_eq!(
            layout(&cut),
            Err(WavProblem::Unreadable(
                "truncated: the data chunk runs past the end of the file".into()
            ))
        );
        let mut alaw = bytes.clone();
        alaw[20] = 6; // format tag at offset 20: A-law
        let alaw_path = dir.join("alaw.wav");
        std::fs::write(&alaw_path, alaw).unwrap();
        assert_eq!(
            layout(&alaw_path),
            Err(WavProblem::Encoding("WAV codec 0x0006".into()))
        );
    }

    #[test]
    fn an_oversized_fmt_chunk_is_refused_without_reading_it() {
        let dir = crate::tests::scratch();
        // A fmt chunk claiming 1 MiB, inside a file that really is that long.
        let mut bytes = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        bytes.extend_from_slice(&(1u32 << 20).to_le_bytes());
        bytes.resize(bytes.len() + (1 << 20), 0);
        let path = dir.join("huge-fmt.wav");
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(
            layout(&path),
            Err(WavProblem::Unreadable("damaged fmt chunk".into()))
        );
    }

    #[test]
    fn a_changed_file_is_inspected_again() {
        let dir = crate::tests::scratch();
        let sources = Sources::default();
        let path = wav(&dir, "a.wav", spec(1, 16, false), 10);
        let first = sources.inspect(&path).unwrap();
        assert_eq!(sources.inspect(&path).unwrap(), first);
        let other = wav(&dir, "b.wav", spec(1, 16, false), 20);
        std::fs::rename(&other, &path).unwrap();
        let second = sources.inspect(&path).unwrap();
        assert_ne!(second.sha256, first.sha256);
        assert_eq!(second.layout.unwrap().frames, 20);
    }

    #[test]
    fn a_pipe_or_device_is_refused_without_blocking() {
        let dir = crate::tests::scratch();
        let fifo = dir.join("take.wav");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let sources = Sources::default();
        for path in [fifo.as_path(), Path::new("/dev/null")] {
            let err = sources.inspect(path).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{path:?}: {err}");
        }
    }
}
