use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use crate::{Error, MAX_CHANNELS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavEncoding {
    Int16,
    Int24,
    Float32,
}

impl WavEncoding {
    fn header_bytes(self) -> usize {
        match self {
            Self::Float32 => 58,
            _ => 44,
        }
    }

    fn bytes(self) -> u32 {
        match self {
            Self::Int16 => 2,
            Self::Int24 => 3,
            Self::Float32 => 4,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct WavOptions {
    pub sample_rate: u32,
    pub channels: usize,
    pub encoding: WavEncoding,
    pub dither: bool,
    /// Silent samples per channel appended after the programme.
    pub tail_frames: u64,
}

impl WavOptions {
    pub fn new(sample_rate: u32, channels: usize, encoding: WavEncoding) -> Self {
        Self {
            sample_rate,
            channels,
            encoding,
            dither: true,
            tail_frames: 0,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WavReport {
    pub frames: u64,
    /// Input samples outside [-1, 1]. Integer output saturates these samples.
    /// Floating-point output preserves their original amplitudes.
    pub clipped_samples: u64,
}

#[derive(Debug)]
pub struct WavStream<'a> {
    writer: BufWriter<&'a mut File>,
    options: WavOptions,
    report: WavReport,
    rng: u64,
    data_bytes: u32,
}

impl WavStream<'_> {
    fn reserve_frames(&mut self, frames: u64) -> Result<(), Error> {
        let riff_header = self.options.encoding.header_bytes() as u64 - 8;
        let align = u64::from(self.options.encoding.bytes()) * self.options.channels as u64;
        let bytes = frames
            .checked_mul(align)
            .and_then(|bytes| bytes.checked_add(u64::from(self.data_bytes)))
            .filter(|&bytes| bytes < u64::from(u32::MAX) - riff_header)
            .ok_or(Error::ResourceLimit("WAV RIFF size limit"))?;
        self.data_bytes = bytes as u32;
        self.report.frames += frames;
        Ok(())
    }

    /// Write a frame-aligned interleaved block in O(samples) time.
    pub fn write(&mut self, samples: &[f32]) -> Result<(), Error> {
        let channels = self.options.channels;
        if !samples.len().is_multiple_of(channels) {
            return Err(Error::Unsupported("unaligned WAV sample block"));
        }
        if samples.iter().any(|value| !value.is_finite()) {
            return Err(Error::Corrupt("nonfinite WAV sample"));
        }
        self.reserve_frames((samples.len() / channels) as u64)?;
        for &sample in samples {
            self.report.clipped_samples += u64::from(sample.abs() > 1.0);
            match self.options.encoding {
                WavEncoding::Float32 => self.writer.write_all(&sample.to_le_bytes())?,
                encoding => {
                    let bytes = encoding.bytes() as usize;
                    let scale = f64::from(1_u32 << (bytes * 8 - 1));
                    let pcm = if sample < -1.0 {
                        -scale
                    } else if sample > 1.0 {
                        scale - 1.0
                    } else {
                        let dither = if self.options.dither {
                            uniform(&mut self.rng) - uniform(&mut self.rng)
                        } else {
                            0.0
                        };
                        (f64::from(sample) * scale + dither)
                            .round()
                            .clamp(-scale, scale - 1.0)
                    } as i32;
                    self.writer.write_all(&pcm.to_le_bytes()[..bytes])?;
                }
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<WavReport, Error> {
        let previous = self.data_bytes;
        self.reserve_frames(self.options.tail_frames)?;
        let zeros = [0; 8192];
        let mut bytes = (self.data_bytes - previous) as usize + (self.data_bytes as usize & 1);
        while bytes > 0 {
            let count = bytes.min(zeros.len());
            self.writer.write_all(&zeros[..count])?;
            bytes -= count;
        }
        self.writer.seek(SeekFrom::Start(0))?;
        let align = self.options.channels as u16 * self.options.encoding.bytes() as u16;
        let float = self.options.encoding == WavEncoding::Float32;
        let riff_header = self.options.encoding.header_bytes() as u32 - 8;
        let tag = if float { 3_u16 } else { 1 };
        self.writer.write_all(b"RIFF")?;
        self.writer
            .write_all(&(riff_header + self.data_bytes + (self.data_bytes & 1)).to_le_bytes())?;
        self.writer.write_all(b"WAVEfmt ")?;
        self.writer
            .write_all(&(if float { 18_u32 } else { 16_u32 }).to_le_bytes())?;
        self.writer.write_all(&tag.to_le_bytes())?;
        self.writer
            .write_all(&(self.options.channels as u16).to_le_bytes())?;
        self.writer
            .write_all(&self.options.sample_rate.to_le_bytes())?;
        self.writer
            .write_all(&(self.options.sample_rate * u32::from(align)).to_le_bytes())?;
        self.writer.write_all(&align.to_le_bytes())?;
        self.writer
            .write_all(&(self.options.encoding.bytes() as u16 * 8).to_le_bytes())?;
        if float {
            self.writer.write_all(&0_u16.to_le_bytes())?;
            self.writer.write_all(b"fact")?;
            self.writer.write_all(&4_u32.to_le_bytes())?;
            self.writer
                .write_all(&(self.report.frames as u32).to_le_bytes())?;
        }
        self.writer.write_all(b"data")?;
        self.writer.write_all(&self.data_bytes.to_le_bytes())?;
        self.writer.flush()?;
        Ok(self.report)
    }
}

// SplitMix64. Subtracting two independent uniforms yields TPDF in LSB units.
fn uniform(state: &mut u64) -> f64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut bits = *state;
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((bits ^ (bits >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
}

/// Stream WAV blocks into a same-directory temporary file and atomically
/// publish after the callback and file sync succeed.
pub fn export_wav(
    path: impl AsRef<Path>,
    options: WavOptions,
    produce: impl FnOnce(&mut WavStream<'_>) -> Result<(), Error>,
) -> Result<WavReport, Error> {
    if !(1..=MAX_CHANNELS).contains(&options.channels)
        || options.sample_rate == 0
        || options
            .sample_rate
            .checked_mul(options.channels as u32 * options.encoding.bytes())
            .is_none()
    {
        return Err(Error::Unsupported("invalid WAV options"));
    }
    let path = path.as_ref();
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    let mut writer = WavStream {
        writer: BufWriter::new(temp.as_file_mut()),
        options,
        report: WavReport::default(),
        rng: 0,
        data_bytes: 0,
    };
    writer
        .writer
        .write_all(&[0; 58][..options.encoding.header_bytes()])?;
    produce(&mut writer)?;
    let report = writer.finish()?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|err| err.error)?;
    File::open(directory)?.sync_all()?;
    Ok(report)
}
