use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use symphonia::core::{
    codecs::audio::{
        AudioDecoderOptions,
        well_known::{
            CODEC_ID_PCM_ALAW, CODEC_ID_PCM_F32BE, CODEC_ID_PCM_F32LE, CODEC_ID_PCM_F64BE,
            CODEC_ID_PCM_F64LE, CODEC_ID_PCM_MULAW, CODEC_ID_VORBIS,
        },
    },
    common::Limit,
    errors::Error as DecoderError,
    formats::{FormatOptions, TrackType, probe::Hint},
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
};

use crate::Error;

pub const MAX_CHANNELS: usize = 8;
const MAX_PACKET_FRAMES: usize = 65_536;
const MAX_PACKET_BYTES: usize = 16 * 1024 * 1024;
const MAX_METADATA_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AudioFormat {
    Wav = 1,
    Aiff = 2,
    Flac = 3,
    Mp3 = 4,
    OggVorbis = 5,
}

impl AudioFormat {
    pub(super) fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            1 => Some(Self::Wav),
            2 => Some(Self::Aiff),
            3 => Some(Self::Flac),
            4 => Some(Self::Mp3),
            5 => Some(Self::OggVorbis),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioSpec {
    pub format: AudioFormat,
    pub channels: usize,
    pub sample_rate: u32,
    /// Source bit depth. Lossy codecs do not have a fixed PCM bit depth.
    pub bit_depth: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioInfo {
    pub spec: AudioSpec,
    /// Number of decoded frames per channel, excluding codec delay and padding.
    pub frames: u64,
}

impl AudioInfo {
    pub fn duration_seconds(self) -> f64 {
        self.frames as f64 / f64::from(self.spec.sample_rate)
    }
}

/// Decode the first audio track in O(encoded bytes + decoded samples) for
/// the supported codecs. A reusable packet-sized buffer holds interleaved f32
/// samples. If a later packet fails, the callback has already seen earlier blocks.
pub fn decode_file(
    path: impl AsRef<Path>,
    on_block: impl FnMut(AudioSpec, &[f32]) -> io::Result<()>,
) -> Result<AudioInfo, Error> {
    decode(File::open(path)?, on_block)
}

/// Decode from a caller-opened descriptor with the same streaming complexity
/// as `decode_file`. The descriptor is rewound before reading.
pub fn decode_file_from(
    mut file: File,
    on_block: impl FnMut(AudioSpec, &[f32]) -> io::Result<()>,
) -> Result<AudioInfo, Error> {
    file.rewind()?;
    let initial = file.metadata()?;
    let info = decode(file.try_clone()?, on_block)?;
    crate::ensure_unchanged(&file, &initial)?;
    Ok(info)
}

/// Verify the encoded bytes in O(file bytes), then decode from the same
/// open descriptor. The callback may receive blocks before a late error.
pub fn decode_verified_file(
    mut file: File,
    expected: crate::AssetHash,
    on_block: impl FnMut(AudioSpec, &[f32]) -> io::Result<()>,
) -> Result<AudioInfo, Error> {
    let original = file.metadata()?;
    file.rewind()?;
    if crate::hash_reader(&mut file)? != expected {
        return Err(Error::HashMismatch);
    }
    crate::ensure_unchanged(&file, &original)?;
    file.rewind()?;
    let info = decode(file.try_clone()?, on_block)?;
    crate::ensure_unchanged(&file, &original)?;
    Ok(info)
}

pub(super) fn decode(
    mut file: File,
    mut on_block: impl FnMut(AudioSpec, &[f32]) -> io::Result<()>,
) -> Result<AudioInfo, Error> {
    check_container_extent(&mut file)?;
    let probe = |source| {
        let input = MediaSourceStream::new(source, Default::default());
        let metadata = MetadataOptions::default()
            .limit_tag_bytes(Limit::Maximum(MAX_METADATA_BYTES))
            .limit_visual_bytes(Limit::Maximum(MAX_METADATA_BYTES));
        symphonia::default::get_probe()
            .probe(&Hint::new(), input, FormatOptions::default(), metadata)
            .map_err(decoder_error)
    };
    let mut reader = probe(Box::new(file.try_clone()?))?;
    let declared_mp3_count = if reader.format_info().short_name == "mp3" {
        let (end, count) = crate::mp3::check_extent(&file)?;
        if end < file.metadata()?.len() {
            file.rewind()?;
            reader = probe(Box::new(AudioExtent { file, end }))?;
        }
        count
    } else {
        None
    };
    let track = reader
        .default_track(TrackType::Audio)
        .ok_or(Error::Unsupported("no supported audio track"))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or(Error::Unsupported("audio codec parameters unavailable"))?;
    let format = match reader.format_info().short_name {
        "wave" => AudioFormat::Wav,
        "aiff" => AudioFormat::Aiff,
        "flac" => AudioFormat::Flac,
        "mp3" => AudioFormat::Mp3,
        "ogg" if params.codec == CODEC_ID_VORBIS => AudioFormat::OggVorbis,
        _ => return Err(Error::Unsupported("audio container or codec")),
    };
    let channels = params.channels.as_ref().map_or(0, |ch| ch.count());
    if !(1..=MAX_CHANNELS).contains(&channels) {
        return Err(Error::Unsupported("channel count outside 1–8"));
    }
    let sample_rate = params
        .sample_rate
        .filter(|&rate| rate > 0)
        .ok_or(Error::Corrupt("missing or invalid sample rate"))?;
    let spec = AudioSpec {
        format,
        channels,
        sample_rate,
        bit_depth: match format {
            AudioFormat::Mp3 | AudioFormat::OggVorbis => None,
            _ => params
                .bits_per_coded_sample
                .or(params.bits_per_sample)
                .or(match params.codec {
                    CODEC_ID_PCM_F32LE | CODEC_ID_PCM_F32BE => Some(32),
                    CODEC_ID_PCM_F64LE | CODEC_ID_PCM_F64BE => Some(64),
                    CODEC_ID_PCM_ALAW | CODEC_ID_PCM_MULAW => Some(8),
                    _ => None,
                }),
        },
    };
    let track_id = track.id;
    // Use the exact tagged count rather than a bitrate-derived duration.
    let expected = if format == AudioFormat::Mp3 {
        let trim = u64::from(track.delay.unwrap_or(0)) + u64::from(track.padding.unwrap_or(0));
        declared_mp3_count.map(|count| count.saturating_sub(trim))
    } else {
        track.num_frames
    };
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(
            params,
            &AudioDecoderOptions::default().verify(true).gapless(
                format != AudioFormat::Mp3
                    || declared_mp3_count.is_some()
                    || track.delay.is_some()
                    || track.padding.is_some(),
            ),
        )
        .map_err(decoder_error)?;
    let mut samples = Vec::<f32>::new();
    let mut frames = 0_u64;
    while let Some(packet) = reader.next_packet().map_err(decoder_error)? {
        if packet.track_id != track_id {
            continue;
        }
        if packet.data.len() > MAX_PACKET_BYTES {
            return Err(Error::ResourceLimit("encoded packet size"));
        }
        let pcm = decoder.decode(&packet).map_err(decoder_error)?;
        if pcm.spec().rate() != sample_rate || pcm.spec().channels().count() != channels {
            return Err(Error::Unsupported(
                "stream changes sample rate or channel count",
            ));
        }
        if pcm.frames() > MAX_PACKET_FRAMES {
            return Err(Error::ResourceLimit("decoded packet size"));
        }
        let count = pcm.frames();
        if count == 0 {
            continue;
        }
        frames = frames
            .checked_add(count as u64)
            .ok_or(Error::ResourceLimit("frame count"))?;
        samples.resize(count * channels, 0.0);
        pcm.copy_to_slice_interleaved(&mut samples);
        if samples.iter().any(|value| !value.is_finite()) {
            return Err(Error::Corrupt("decoded a nonfinite sample"));
        }
        on_block(spec, &samples)?;
    }
    if expected.is_some_and(|expected| frames < expected) {
        return Err(Error::Truncated("decoded fewer frames than declared"));
    }
    if decoder.finalize().verify_ok == Some(false) {
        return Err(Error::Corrupt("decoded audio checksum mismatch"));
    }
    if frames == 0 {
        return Err(Error::Empty);
    }
    Ok(AudioInfo { spec, frames })
}

/// RIFF and FORM declare their physical extent before the first chunk.
fn check_container_extent(file: &mut File) -> Result<(), Error> {
    let len = file.metadata()?.len();
    if len == 0 {
        return Err(Error::Empty);
    }
    if len >= 4 {
        let mut magic = [0; 4];
        file.read_exact(&mut magic)?;
        let byte_order = match &magic {
            b"RIFF" => Some(u32::from_le_bytes as fn(_) -> _),
            b"FORM" => Some(u32::from_be_bytes as fn(_) -> _),
            _ => None,
        };
        if let Some(decode_size) = byte_order {
            if len < 12 {
                return Err(Error::Truncated("incomplete RIFF or FORM header"));
            }
            let mut header = [0; 8];
            file.read_exact(&mut header)?;
            if matches!(&header[4..], b"WAVE" | b"AIFF" | b"AIFC") {
                let declared = decode_size([header[0], header[1], header[2], header[3]]);
                if u64::from(declared) + 8 > len {
                    return Err(Error::Truncated(
                        "file is shorter than its container header declares",
                    ));
                }
            }
        }
    }
    file.rewind()?;
    Ok(())
}

fn decoder_error(error: DecoderError) -> Error {
    match error {
        DecoderError::IoError(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
            Error::Truncated("unexpected end of stream")
        }
        DecoderError::IoError(err) => Error::Io(err),
        DecoderError::Unsupported(reason) => Error::Unsupported(reason),
        DecoderError::LimitError(reason) => Error::ResourceLimit(reason),
        DecoderError::DecodeError(reason) => Error::Corrupt(reason),
        DecoderError::ResetRequired => Error::Unsupported("stream changes audio tracks"),
        _ => Error::Corrupt("unreadable audio stream"),
    }
}

// Seekable view over the validated MP3 audio extent. Tags remain part of
// the source hash but cannot be mistaken for packets by the decoder.
struct AudioExtent {
    file: File,
    end: u64,
}

impl Read for AudioExtent {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let left = self.end.saturating_sub(self.file.stream_position()?);
        let count = left.min(out.len() as u64) as usize;
        self.file.read(&mut out[..count])
    }
}

impl Seek for AudioExtent {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let position = match from {
            SeekFrom::Start(position) => i128::from(position),
            SeekFrom::Current(offset) => {
                i128::from(self.file.stream_position()?) + i128::from(offset)
            }
            SeekFrom::End(offset) => i128::from(self.end) + i128::from(offset),
        };
        self.file.seek(SeekFrom::Start(
            position.clamp(0, i128::from(self.end)) as u64
        ))
    }
}

impl MediaSource for AudioExtent {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.end)
    }
}
