use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
};

use crate::{SampleFormat, TakeOptions};

pub(crate) const HEADER_BYTES: u64 = 132;
const DS64_AT: u64 = 12;
const FACT_FRAMES_AT: u64 = 104;
const DATA_SIZE_AT: u64 = 128;
const SUBFORMAT_SUFFIX: [u8; 14] = [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub(crate) sample_rate: u32,
    pub(crate) channels: u16,
    pub(crate) format: SampleFormat,
    pub(crate) start_position: u64,
}

impl From<TakeOptions> for Layout {
    fn from(options: TakeOptions) -> Self {
        Self {
            sample_rate: options.sample_rate,
            channels: options.channels,
            format: options.format,
            start_position: options.start_position,
        }
    }
}

impl Layout {
    pub(crate) fn frame_bytes(self) -> u16 {
        self.channels * self.format.bytes()
    }

    fn header(self) -> [u8; HEADER_BYTES as usize] {
        let mut h = [0; HEADER_BYTES as usize];
        let frame_bytes = self.frame_bytes();
        let bits = self.format.bytes() * 8;
        let subtype: u16 = match self.format {
            SampleFormat::Float32 => 3,
            SampleFormat::Pcm24 => 1,
        };

        h[..4].copy_from_slice(b"RIFF");
        h[4..8].copy_from_slice(&((HEADER_BYTES - 8) as u32).to_le_bytes());
        h[8..16].copy_from_slice(b"WAVEJUNK");
        h[16..20].copy_from_slice(&28_u32.to_le_bytes());
        h[48..52].copy_from_slice(b"fmt ");
        h[52..56].copy_from_slice(&40_u32.to_le_bytes());
        h[56..58].copy_from_slice(&0xfffe_u16.to_le_bytes());
        h[58..60].copy_from_slice(&self.channels.to_le_bytes());
        h[60..64].copy_from_slice(&self.sample_rate.to_le_bytes());
        h[64..68].copy_from_slice(&(self.sample_rate * u32::from(frame_bytes)).to_le_bytes());
        h[68..70].copy_from_slice(&frame_bytes.to_le_bytes());
        h[70..72].copy_from_slice(&bits.to_le_bytes());
        h[72..74].copy_from_slice(&22_u16.to_le_bytes());
        h[74..76].copy_from_slice(&bits.to_le_bytes());
        // A mask of zero leaves multichannel order to the caller.
        h[80..82].copy_from_slice(&subtype.to_le_bytes());
        h[82..96].copy_from_slice(&SUBFORMAT_SUFFIX);
        h[96..100].copy_from_slice(b"fact");
        h[100..104].copy_from_slice(&4_u32.to_le_bytes());
        h[108..112].copy_from_slice(b"xYst");
        h[112..116].copy_from_slice(&8_u32.to_le_bytes());
        h[116..124].copy_from_slice(&self.start_position.to_le_bytes());
        h[124..128].copy_from_slice(b"data");
        h
    }

    pub(crate) fn initialize(self, file: &mut File) -> io::Result<()> {
        file.write_all(&self.header())
    }

    pub(crate) fn recover(file: &mut File) -> io::Result<Self> {
        let mut h = [0; HEADER_BYTES as usize];
        file.read_exact(&mut h)?;
        let format = match h[80] {
            1 => SampleFormat::Pcm24,
            3 => SampleFormat::Float32,
            _ => return Err(corrupt("unknown take WAV format")),
        };
        let options = TakeOptions {
            channels: u16::from_le_bytes(h[58..60].try_into().unwrap()),
            sample_rate: u32::from_le_bytes(h[60..64].try_into().unwrap()),
            start_position: u64::from_le_bytes(h[116..124].try_into().unwrap()),
            format,
            ..TakeOptions::default()
        };
        options.validate()?;
        let layout = Self::from(options);
        let expected = layout.header();
        // Only check bytes untouched by checkpointing. The sizes and container
        // tag may have torn during a RIFF to RF64 update.
        for range in [8..12, 16..20, 44..104, 108..128] {
            if h[range.clone()] != expected[range] {
                return Err(corrupt("unrecognized take WAV header"));
            }
        }
        Ok(layout)
    }

    pub(crate) fn write_frame(self, file: &mut impl Write, samples: &mut [f32]) -> io::Result<()> {
        let mut encoded = [0; 4 * crate::MAX_CHANNELS];
        let sample_bytes = usize::from(self.format.bytes());
        for (out, sample) in encoded.chunks_exact_mut(sample_bytes).zip(samples) {
            match self.format {
                SampleFormat::Float32 => out.copy_from_slice(&sample.to_le_bytes()),
                SampleFormat::Pcm24 => {
                    let value = (sample.clamp(-1.0, 1.0) * 8_388_608.0).round() as i32;
                    let value = value.min(8_388_607);
                    out.copy_from_slice(&value.to_le_bytes()[..3]);
                    *sample = value as f32 / 8_388_608.0;
                }
            }
        }
        file.write_all(&encoded[..usize::from(self.frame_bytes())])
    }

    /// Backpatch file and data extents. RF64 is selected before either 32-bit
    /// field would need the reserved 0xffff_ffff sentinel.
    pub(crate) fn update_sizes(
        self,
        file: &mut File,
        data_bytes: u64,
        file_bytes: u64,
    ) -> io::Result<()> {
        let riff = file_bytes - 8;
        let frames = data_bytes / u64::from(self.frame_bytes());
        let large = riff >= u64::from(u32::MAX);
        let tag = if large { b"RF64" } else { b"RIFF" };
        let (riff32, data32) = if large {
            (u32::MAX, u32::MAX)
        } else {
            (riff as u32, data_bytes as u32)
        };
        file.seek(SeekFrom::Start(0))?;
        file.write_all(tag)?;
        file.write_all(&riff32.to_le_bytes())?;
        let mut ds64 = [0; 32];
        ds64[..4].copy_from_slice(if large { b"ds64" } else { b"JUNK" });
        ds64[4..8].copy_from_slice(&28_u32.to_le_bytes());
        ds64[8..16].copy_from_slice(&riff.to_le_bytes());
        ds64[16..24].copy_from_slice(&data_bytes.to_le_bytes());
        ds64[24..32].copy_from_slice(&frames.to_le_bytes());
        file.seek(SeekFrom::Start(DS64_AT))?;
        file.write_all(&ds64)?;
        file.seek(SeekFrom::Start(FACT_FRAMES_AT))?;
        file.write_all(&u32::try_from(frames).unwrap_or(u32::MAX).to_le_bytes())?;
        file.seek(SeekFrom::Start(DATA_SIZE_AT))?;
        file.write_all(&data32.to_le_bytes())?;
        file.seek(SeekFrom::Start(file_bytes))?;
        Ok(())
    }
}

pub(crate) fn corrupt(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_take_crossing_four_gib_uses_rf64_extents() {
        let mut file = tempfile::tempfile().unwrap();
        let layout = Layout::from(TakeOptions::default());
        layout.initialize(&mut file).unwrap();
        let data = (1_u64 << 32) + 16;
        let size = HEADER_BYTES + data;
        file.set_len(size).unwrap();
        layout.update_sizes(&mut file, data, size).unwrap();

        let mut header = [0; HEADER_BYTES as usize];
        file.rewind().unwrap();
        file.read_exact(&mut header).unwrap();
        assert_eq!(&header[..4], b"RF64");
        assert_eq!(&header[4..8], &[255; 4]);
        assert_eq!(&header[12..16], b"ds64");
        assert_eq!(&header[20..28], &(size - 8).to_le_bytes());
        assert_eq!(&header[28..36], &data.to_le_bytes());
        assert_eq!(&header[36..44], &(data / 8).to_le_bytes());
        assert_eq!(&header[128..], &[255; 4]);
        assert_eq!(file.metadata().unwrap().len(), size);
        file.rewind().unwrap();
        assert_eq!(Layout::recover(&mut file).unwrap().channels, 2);
    }
}
