use std::fs::File;
use std::os::unix::fs::FileExt;

use crate::Error;

// Symphonia's MP3 reader treats EOF inside a final frame as clean EOF.
// Check frame extents independently without buffering audio or changing the
// decoder file position. Complete untagged frames have no declared total.
pub(super) fn check_extent(file: &File) -> Result<(u64, Option<u64>), Error> {
    let mut end = file.metadata()?.len();
    let mut tag = [0; 3];
    if end >= 128 {
        file.read_exact_at(&mut tag, end - 128)?;
        if &tag == b"TAG" {
            end -= 128;
        }
    }
    if end >= 32 {
        let mut footer = [0; 32];
        file.read_exact_at(&mut footer, end - 32)?;
        if &footer[..8] == b"APETAGEX" {
            let size = u32::from_le_bytes([footer[12], footer[13], footer[14], footer[15]]);
            let header_bytes = if footer[23] & 0x80 != 0 { 32 } else { 0 };
            end = end
                .checked_sub(u64::from(size) + header_bytes)
                .filter(|_| size >= 32)
                .ok_or(Error::Corrupt("invalid APE tag size"))?;
        }
    }

    // An appended v2.4 tag must have matching header and footer.
    if end >= 10 {
        let mut footer = [0; 10];
        file.read_exact_at(&mut footer, end - 10)?;
        if &footer[..3] == b"3DI" {
            if footer[3] != 4 || footer[5] & 0x10 == 0 {
                return Err(Error::Corrupt("invalid ID3v2.4 footer"));
            }
            let body = id3_body_size(&footer[6..])?;
            let start = end
                .checked_sub(body + 20)
                .ok_or(Error::Truncated("incomplete appended ID3 tag"))?;
            let mut header = [0; 10];
            file.read_exact_at(&mut header, start)?;
            if &header[..3] != b"ID3" || header[3..] != footer[3..] {
                return Err(Error::Corrupt("ID3v2.4 header and footer differ"));
            }
            end = start;
        }
    }

    let mut position = 0;
    while end.saturating_sub(position) >= 3 {
        file.read_exact_at(&mut tag, position)?;
        if &tag != b"ID3" {
            break;
        }
        if end - position < 10 {
            return Err(Error::Truncated("incomplete ID3 header"));
        }
        let mut header = [0; 7];
        file.read_exact_at(&mut header, position + 3)?;
        let size = id3_body_size(&header[3..])?;
        let footer_bytes = if header[0] == 4 && header[2] & 0x10 != 0 {
            10
        } else {
            0
        };
        position += 10 + size + footer_bytes;
        if position > end {
            return Err(Error::Truncated("incomplete ID3 tag"));
        }
    }

    let mut declared_count = None;
    let first = position;
    while position < end {
        if end - position < 4 {
            return Err(Error::Truncated("incomplete MP3 frame header"));
        }
        let mut header = [0; 4];
        file.read_exact_at(&mut header, position)?;
        let frame_start = position;
        position += frame_bytes(u32::from_be_bytes(header))?;
        if position > end {
            return Err(Error::Truncated("incomplete MP3 frame"));
        }
        if frame_start == first {
            // The signature and version agree with the demuxer's first-frame
            // metadata recognizers. Bound reads to the validated frame.
            let mut prefix = [0; 62];
            let len = (position - frame_start).min(prefix.len() as u64) as usize;
            file.read_exact_at(&mut prefix[..len], frame_start)?;
            declared_count = tagged_sample_count(&prefix[..len], header, position - frame_start);
        }
    }
    Ok((end, declared_count))
}

// MPEG audio Layer III frames use 144 × bitrate / sample_rate for MPEG-1
// and 72 × bitrate / sample_rate for MPEG-2/2.5, plus the padding byte.
fn frame_bytes(header: u32) -> Result<u64, Error> {
    const MPEG1: [u64; 15] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ];
    const LOW_RATE: [u64; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    const RATES: [u64; 3] = [44_100, 48_000, 32_000];

    let version = (header >> 19) & 3;
    let layer = (header >> 17) & 3;
    if (header >> 21) != 0x7ff || layer != 1 || version == 1 {
        return Err(Error::Corrupt("invalid MP3 frame sync, layer or version"));
    }
    let index = ((header >> 12) & 15) as usize;
    if index == 0 {
        return Err(Error::Unsupported("free-format MP3 frames"));
    }
    let (bitrates, factor, divider) = match version {
        3 => (&MPEG1, 144_000, 1),
        2 => (&LOW_RATE, 72_000, 2),
        _ => (&LOW_RATE, 72_000, 4),
    };
    let bitrate = bitrates
        .get(index)
        .ok_or(Error::Corrupt("invalid MP3 bitrate"))?;
    let rate_index = ((header >> 10) & 3) as usize;
    let rate = RATES
        .get(rate_index)
        .ok_or(Error::Corrupt("invalid MP3 sample rate"))?
        / divider;
    let padding = u64::from((header >> 9) & 1);
    Ok(factor * bitrate / rate + padding)
}

// Return the declared PCM frame count before encoder delay/padding.
fn tagged_sample_count(frame: &[u8], header: [u8; 4], frame_len: u64) -> Option<u64> {
    let mono = header[3] >> 6 == 3;
    let mpeg1 = (header[1] >> 3) & 3 == 3;
    let side_info = match (mpeg1, mono) {
        (true, false) => 32,
        (true, true) | (false, false) => 17,
        (false, true) => 9,
    };
    let side_start = if header[1] & 1 == 0 { 6 } else { 4 };
    let xing = 4 + side_info;
    let zero_side = |end| {
        frame
            .get(side_start..end)
            .is_some_and(|side| side.iter().all(|&byte| byte == 0))
    };
    let count = if let Some(tag) = frame.get(xing..xing + 12)
        && matches!(&tag[..4], b"Xing" | b"Info")
        && zero_side(xing)
    {
        let flags = tag[7];
        let needed = xing as u64
            + 12
            + 4 * u64::from((flags & 10).count_ones())
            + if flags & 4 != 0 { 100 } else { 0 };
        if flags & 1 == 0 || needed > frame_len {
            return None;
        }
        u32::from_be_bytes(tag[8..12].try_into().expect("four count bytes"))
    } else if frame.len() >= 62 && &frame[36..42] == b"VBRI\x00\x01" && zero_side(36) {
        u32::from_be_bytes(frame[50..54].try_into().expect("four count bytes"))
    } else {
        return None;
    };
    (count != 0).then_some(u64::from(count) * if mpeg1 { 1152 } else { 576 })
}

fn id3_body_size(bytes: &[u8]) -> Result<u64, Error> {
    let mut size = 0;
    for &byte in bytes {
        if byte & 0x80 != 0 {
            return Err(Error::Corrupt("invalid ID3 tag size"));
        }
        size = (size << 7) | u64::from(byte);
    }
    Ok(size)
}
