use std::{fs, path::Path, process::Command};
use xyn_media::{decode_file, open_waveform};

fn ffmpeg(args: &[&str], output: &Path) {
    let result = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error"])
        .args(args)
        .arg(output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn untagged_variable_bitrate_import_and_cache_preserve_the_tail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("untagged.mp3");
    let frames = vbr_fixture(&path);
    let audio = decode_file(&path, |_, _| Ok(())).unwrap();
    let waveform = open_waveform(&path, dir.path().join("cache")).unwrap();
    assert_eq!((audio.frames, waveform.info().frames), (frames, frames));
}

fn vbr_fixture(path: &Path) -> u64 {
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "anoisesrc=r=48000:a=0.9:d=1:s=42",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=mono:d=9",
            "-filter_complex",
            "[0:a][1:a]concat=n=2:v=0:a=1",
            "-c:a",
            "libmp3lame",
            "-q:a",
            "0",
            "-write_xing",
            "0",
        ],
        path,
    );
    let result = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-count_packets",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=nb_read_packets",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout)
        .unwrap()
        .trim()
        .parse::<u64>()
        .unwrap()
        * 1152
}

fn cbr_fixture(path: &Path) -> Vec<u8> {
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=1000:sample_rate=48000:duration=1",
            "-c:a",
            "libmp3lame",
            "-b:a",
            "128k",
            "-write_xing",
            "0",
            "-id3v2_version",
            "0",
        ],
        path,
    );
    fs::read(path).unwrap()
}

#[test]
#[ignore = "requires FFmpeg"]
fn vbri_frame_count_detects_a_missing_final_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.mp3");
    let audio = cbr_fixture(&path);
    const SIZE: usize = 384; // MPEG-1, 128 kbps, 48 kHz.
    assert!(audio.len().is_multiple_of(SIZE));
    let count = (audio.len() / SIZE) as u32;
    let mut frame = vec![0; SIZE];
    frame[..4].copy_from_slice(&audio[..4]);
    frame[36..42].copy_from_slice(b"VBRI\x00\x01");
    frame[46..50].copy_from_slice(&((audio.len() + SIZE) as u32).to_be_bytes());
    frame[50..54].copy_from_slice(&count.to_be_bytes());
    frame.extend(&audio);
    fs::write(&path, &frame).unwrap();
    assert_eq!(
        decode_file(&path, |_, _| Ok(())).unwrap().frames,
        u64::from(count) * 1152
    );
    fs::write(&path, &frame[..frame.len() - SIZE]).unwrap();
    assert!(matches!(
        decode_file(&path, |_, _| Ok(())),
        Err(xyn_media::Error::Truncated(_))
    ));
}

#[test]
#[ignore = "requires FFmpeg"]
fn trailing_id3_footer_is_accepted_without_hiding_truncation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tail.mp3");
    let mut audio = cbr_fixture(&path);
    let frames = decode_file(&path, |_, _| Ok(())).unwrap().frames;
    let tag = b"ID3\x04\x00\x10\x00\x00\x00\x003DI\x04\x00\x10\x00\x00\x00\x00";
    audio.extend_from_slice(tag);
    fs::write(&path, &audio).unwrap();
    assert_eq!(decode_file(&path, |_, _| Ok(())).unwrap().frames, frames);
    audio.remove(audio.len() - tag.len() - 1);
    fs::write(&path, &audio).unwrap();
    assert!(matches!(
        decode_file(&path, |_, _| Ok(())),
        Err(xyn_media::Error::Truncated(_))
    ));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn legacy_short_waveform_is_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.mp3");
    let expected = vbr_fixture(&path);
    let hash = xyn_media::hash_file(&path).unwrap();
    let cache = dir.path().join(format!("{hash}.xynwave"));
    let mut bytes = [0_u8; 64 + 3 * 8];
    bytes[..4].copy_from_slice(b"XYNW");
    bytes[4..8].copy_from_slice(&1_u32.to_le_bytes());
    bytes[8..40].copy_from_slice(&hash.0);
    bytes[40] = 4; // MP3
    bytes[41] = 1;
    bytes[44..48].copy_from_slice(&48000_u32.to_le_bytes());
    bytes[48..56].copy_from_slice(&1_u64.to_le_bytes());
    fs::write(&cache, bytes).unwrap();
    assert_eq!(
        open_waveform(&path, dir.path()).unwrap().info().frames,
        expected
    );
    assert_eq!(&fs::read(cache).unwrap()[4..8], &2_u32.to_le_bytes());
}

#[test]
#[ignore = "requires FFmpeg"]
fn appended_id3_frame_like_bytes_are_invisible_to_decoder() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("art.mp3");
    let mut audio = cbr_fixture(&path);
    let frames = decode_file(&path, |_, _| Ok(())).unwrap().frames;
    let mut body = vec![0; 384];
    body[..4].copy_from_slice(&[0xff, 0xfe, 0x84, 0xc0]); // MPEG-1 Layer I
    audio.extend(b"ID3\x04\x00\x10\x00\x00\x03\x00");
    audio.extend(body);
    audio.extend(b"3DI\x04\x00\x10\x00\x00\x03\x00");
    fs::write(&path, audio).unwrap();
    assert_eq!(decode_file(&path, |_, _| Ok(())).unwrap().frames, frames);
}
