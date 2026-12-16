use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
};

use super::{Result, TakeImportError as Error, WaveEncoding};

const MAX_CHUNKS: usize = 4096;
const GUID_SUFFIX: [u8; 14] = [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];

#[derive(Debug, Clone, Copy)]
pub(super) struct Wave {
    pub(super) encoding: WaveEncoding,
    pub(super) rate: u32,
    pub(super) channels: u16,
    pub(super) block: u16,
    pub(super) data_offset: u64,
    riff_bytes: u64,
    data_bytes: u64,
    physical_bytes: u64,
    fact: Option<(u64, u32)>,
}

fn le16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().expect("field fits"))
}

fn le32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("field fits"))
}

fn at<const N: usize>(file: &mut File, offset: u64, end: u64) -> Result<[u8; N]> {
    if offset.checked_add(N as u64).is_none_or(|next| next > end) {
        return Err(Error::TruncatedWave);
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = [0; N];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn padded(bytes: u64) -> u64 {
    bytes + bytes % 2
}

impl Wave {
    /// O(number of chunks), using fixed-size header reads.
    pub(super) fn read(file: &mut File, physical_bytes: u64) -> Result<Self> {
        let header = at::<12>(file, 0, physical_bytes)?;
        if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" {
            return Err(Error::UnsupportedWave);
        }
        let riff_bytes = u64::from(le32(&header, 4)) + 8;
        let mut pos = 12;
        let mut format = None;
        let mut fact = None;
        for _ in 0..MAX_CHUNKS {
            let chunk = at::<8>(file, pos, physical_bytes)?;
            let payload = pos + 8;
            let bytes = u64::from(le32(&chunk, 4));
            match &chunk[..4] {
                b"fmt " if format.is_none() && bytes >= 16 => {
                    let fields = at::<16>(file, payload, physical_bytes)?;
                    let mut tag = le16(&fields, 0);
                    let bits = le16(&fields, 14);
                    if tag == 0xfffe {
                        if bytes < 40 {
                            return Err(Error::MalformedWave("short extensible format"));
                        }
                        let ext = at::<24>(file, payload + 16, physical_bytes)?;
                        if le16(&ext, 0) < 22 || le16(&ext, 2) != bits || ext[10..] != GUID_SUFFIX {
                            return Err(Error::UnsupportedWave);
                        }
                        tag = le16(&ext, 8);
                    }
                    let encoding = match (tag, bits) {
                        (1, 16) => WaveEncoding::Pcm16,
                        (1, 24) => WaveEncoding::Pcm24,
                        (1, 32) => WaveEncoding::Pcm32,
                        (3, 32) => WaveEncoding::Float32,
                        _ => return Err(Error::UnsupportedWave),
                    };
                    let channels = le16(&fields, 2);
                    let rate = le32(&fields, 4);
                    let block = le16(&fields, 12);
                    if !(1..=crate::MAX_CHANNELS as u16).contains(&channels)
                        || !(xyn_protocol::MIN_SAMPLE_RATE..=xyn_protocol::MAX_SAMPLE_RATE)
                            .contains(&rate)
                        || block != channels * (bits / 8)
                        || rate.checked_mul(u32::from(block)) != Some(le32(&fields, 8))
                    {
                        return Err(Error::MalformedWave("invalid PCM geometry"));
                    }
                    format = Some((encoding, rate, channels, block));
                }
                b"fmt " => return Err(Error::MalformedWave("duplicate or short format")),
                b"fact" if fact.is_none() && bytes >= 4 => {
                    fact = Some((
                        payload,
                        u32::from_le_bytes(at(file, payload, physical_bytes)?),
                    ));
                }
                b"fact" => return Err(Error::MalformedWave("duplicate or short fact chunk")),
                b"data" => {
                    let (encoding, rate, channels, block) =
                        format.ok_or(Error::MalformedWave("data appears before format"))?;
                    return Ok(Self {
                        encoding,
                        rate,
                        channels,
                        block,
                        data_offset: payload,
                        riff_bytes,
                        data_bytes: bytes,
                        physical_bytes,
                        fact,
                    });
                }
                _ => {}
            }
            pos = payload + padded(bytes);
        }
        Err(Error::MalformedWave("too many header chunks"))
    }

    pub(super) fn finalized_frames(self, file: &mut File) -> Result<u64> {
        let block = u64::from(self.block);
        let tail = self.data_offset + padded(self.data_bytes);
        if tail > self.physical_bytes || self.riff_bytes > self.physical_bytes {
            return Err(Error::TruncatedWave);
        }
        if self.riff_bytes != self.physical_bytes
            || self.data_bytes == 0
            || !self.data_bytes.is_multiple_of(block)
        {
            return Err(Error::MalformedWave("inconsistent RIFF or data length"));
        }
        let frames = self.data_bytes / block;
        if self
            .fact
            .is_some_and(|(_, count)| count != 0 && u64::from(count) != frames)
        {
            return Err(Error::MalformedWave("inconsistent fact length"));
        }
        self.validate_tail(file, tail)?;
        Ok(frames)
    }

    fn validate_tail(self, file: &mut File, tail: u64) -> Result<()> {
        let mut pos = tail;
        for _ in 0..MAX_CHUNKS {
            if pos == self.physical_bytes {
                return Ok(());
            }
            let header = at::<8>(file, pos, self.physical_bytes)?;
            if matches!(&header[..4], b"data" | b"fmt ")
                || !header[..4]
                    .iter()
                    .all(|b| b.is_ascii_graphic() || *b == b' ')
            {
                return Err(Error::MalformedWave("invalid trailing RIFF chunk"));
            }
            pos += 8 + padded(u64::from(le32(&header, 4)));
        }
        Err(Error::MalformedWave("too many trailing RIFF chunks"))
    }

    pub(super) fn recoverable_bytes(self, file: &mut File) -> Result<u64> {
        let available = self.physical_bytes - self.data_offset;
        if self.data_bytes != 0 && padded(self.data_bytes) < available {
            // A previously finalized or checkpointed extent can be followed by
            // real metadata, so the appended bytes cannot safely be guessed.
            return Err(Error::AmbiguousRecovery);
        }
        if self.data_bytes == 0 && available >= 8 {
            let header = at::<8>(file, self.data_offset, self.physical_bytes)?;
            if matches!(
                &header[..4],
                b"LIST" | b"JUNK" | b"fact" | b"bext" | b"cue " | b"data" | b"smpl" | b"iXML"
            ) && 8 + padded(u64::from(le32(&header, 4))) <= available
            {
                return Err(Error::AmbiguousRecovery);
            }
        }
        if self.data_bytes == 0
            && let Some((_, count)) = self.fact
            && count > 0
        {
            let bytes = u64::from(count) * u64::from(self.block);
            if bytes <= available {
                let tail = self.data_offset + padded(bytes);
                self.validate_tail(file, tail).map_err(|err| match err {
                    Error::Io(_) => err,
                    _ => Error::AmbiguousRecovery,
                })?;
                return Ok(bytes);
            }
        }
        let known = if padded(self.data_bytes) == available && self.data_bytes != 0 {
            self.data_bytes
        } else {
            available
        };
        let bytes = known / u64::from(self.block) * u64::from(self.block);
        if bytes == 0 {
            return Err(Error::TruncatedWave);
        }
        Ok(bytes)
    }

    pub(super) fn patch(self, file: &mut File, data: u64) -> Result<()> {
        let total = u32::try_from(self.data_offset + padded(data) - 8)
            .map_err(|_| Error::UnsupportedWave)?;
        let size = u32::try_from(data).map_err(|_| Error::UnsupportedWave)?;
        file.seek(SeekFrom::Start(4))?;
        file.write_all(&total.to_le_bytes())?;
        file.seek(SeekFrom::Start(self.data_offset - 4))?;
        file.write_all(&size.to_le_bytes())?;
        if let Some((offset, _)) = self.fact {
            file.seek(SeekFrom::Start(offset))?;
            file.write_all(&(size / u32::from(self.block)).to_le_bytes())?;
        }
        Ok(())
    }
}

pub(super) fn validate_samples(file: &mut File, wave: Wave, bytes: u64) -> Result<()> {
    if wave.encoding != WaveEncoding::Float32 {
        return Ok(());
    }
    file.seek(SeekFrom::Start(wave.data_offset))?;
    let mut buffer = [0; 64 * 1024];
    let mut left = bytes;
    while left != 0 {
        let n = left.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..n])?;
        if buffer[..n]
            .as_chunks::<4>()
            .0
            .iter()
            .any(|chunk| !f32::from_le_bytes(*chunk).is_finite())
        {
            return Err(Error::MalformedWave("nonfinite recovered PCM"));
        }
        left -= n as u64;
    }
    Ok(())
}
