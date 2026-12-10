use std::fs::{self, File};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::Command;

use xyn_media::{AudioFormat, Error, Peak, Zoom, decode_file, hash_file, open_waveform};

const SAMPLE_RATE: u32 = 48_000;

fn fixture_sample(frame: usize, channel: usize) -> i16 {
    let phase = if channel == 0 { 0.0 } else { 1.0 };
    let frequency = if channel == 0 { 1000.0 } else { 666.0 };
    let gain = if channel == 0 { 12000.0 } else { 8000.0 };
    let radians = frame as f64 * frequency * std::f64::consts::TAU / f64::from(SAMPLE_RATE);
    ((radians + phase).sin() * gain).round() as i16
}

fn pcm_fixture(path: &Path, format: AudioFormat, frames: u32, channels: u16) {
    let mut out = BufWriter::new(File::create(path).unwrap());
    let bytes = frames * u32::from(channels) * 2;
    let big_endian = format == AudioFormat::Aiff;
    if big_endian {
        out.write_all(b"FORM").unwrap();
        out.write_all(&(bytes + 46).to_be_bytes()).unwrap();
        out.write_all(b"AIFFCOMM").unwrap();
        out.write_all(&18_u32.to_be_bytes()).unwrap();
        out.write_all(&channels.to_be_bytes()).unwrap();
        out.write_all(&frames.to_be_bytes()).unwrap();
        out.write_all(&16_u16.to_be_bytes()).unwrap();
        // AIFF 80-bit extended encoding of 48 kHz.
        out.write_all(&[0x40, 0x0e, 0xbb, 0x80, 0, 0, 0, 0, 0, 0])
            .unwrap();
        out.write_all(b"SSND").unwrap();
        out.write_all(&(bytes + 8).to_be_bytes()).unwrap();
        out.write_all(&[0; 8]).unwrap();
    } else {
        out.write_all(b"RIFF").unwrap();
        out.write_all(&(bytes + 36).to_le_bytes()).unwrap();
        out.write_all(b"WAVEfmt ").unwrap();
        out.write_all(&16_u32.to_le_bytes()).unwrap();
        out.write_all(&1_u16.to_le_bytes()).unwrap();
        out.write_all(&channels.to_le_bytes()).unwrap();
        out.write_all(&SAMPLE_RATE.to_le_bytes()).unwrap();
        out.write_all(&(SAMPLE_RATE * u32::from(channels) * 2).to_le_bytes())
            .unwrap();
        out.write_all(&(channels * 2).to_le_bytes()).unwrap();
        out.write_all(&16_u16.to_le_bytes()).unwrap();
        out.write_all(b"data").unwrap();
        out.write_all(&bytes.to_le_bytes()).unwrap();
    }
    for frame in 0..frames as usize {
        for channel in 0..usize::from(channels) {
            let sample = fixture_sample(frame, channel);
            let encoded = if big_endian {
                sample.to_be_bytes()
            } else {
                sample.to_le_bytes()
            };
            out.write_all(&encoded).unwrap();
        }
    }
    out.flush().unwrap();
}

fn replace_bytes(path: &Path, offset: u64, bytes: &[u8]) {
    let mut file = File::options().write(true).open(path).unwrap();
    file.seek(SeekFrom::Start(offset)).unwrap();
    file.write_all(bytes).unwrap();
}

#[test]
fn decodes_wav_and_aiff_using_the_content() {
    let temp = tempfile::tempdir().unwrap();
    for (format, channels) in [(AudioFormat::Wav, 1), (AudioFormat::Aiff, 2)] {
        let path = temp.path().join("tone.bin");
        pcm_fixture(&path, format, 5011, channels);
        let mut frame = 0;
        let info = decode_file(path, |spec, block| {
            assert_eq!(spec.format, format);
            assert_eq!(spec.channels, usize::from(channels));
            for samples in block.chunks_exact(spec.channels) {
                for (channel, &sample) in samples.iter().enumerate() {
                    assert_eq!(sample, f32::from(fixture_sample(frame, channel)) / 32768.0);
                }
                frame += 1;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(frame, 5011);
        assert_eq!(info.frames, 5011);
        assert_eq!(info.spec.sample_rate, SAMPLE_RATE);
        assert_eq!(info.spec.bit_depth, Some(16));
        assert_eq!(info.duration_seconds(), 5011.0 / 48_000.0);
    }
}

#[test]
fn floating_point_wav_reports_source_depth_and_rejects_nonfinite_pcm() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("float.wav");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&44_u32.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    bytes.extend_from_slice(&3_u16.to_le_bytes()); // WAVE_FORMAT_IEEE_FLOAT
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    bytes.extend_from_slice(&(SAMPLE_RATE * 4).to_le_bytes());
    bytes.extend_from_slice(&4_u16.to_le_bytes());
    bytes.extend_from_slice(&32_u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&8_u32.to_le_bytes());
    bytes.extend_from_slice(&0.25_f32.to_le_bytes());
    bytes.extend_from_slice(&(-0.5_f32).to_le_bytes());
    fs::write(&path, bytes).unwrap();
    let info = decode_file(&path, |_, samples| {
        assert_eq!(samples, [0.25, -0.5]);
        Ok(())
    })
    .unwrap();
    assert_eq!(info.spec.bit_depth, Some(32));
    assert_eq!(info.frames, 2);

    replace_bytes(&path, 44, &f32::NAN.to_le_bytes());
    assert!(matches!(
        decode_file(&path, |_, _| Ok(())),
        Err(Error::Corrupt(_))
    ));
}

#[test]
fn file_hash_uses_encoded_bytes_and_is_stable_across_paths() {
    let temp = tempfile::tempdir().unwrap();
    let known = temp.path().join("abc");
    fs::write(&known, b"abc").unwrap();
    assert_eq!(
        hash_file(known).unwrap().to_string(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let wav = temp.path().join("one.wav");
    let copy = temp.path().join("two.wav");
    pcm_fixture(&wav, AudioFormat::Wav, 1000, 1);
    fs::copy(&wav, &copy).unwrap();
    let hash = hash_file(&wav).unwrap();
    assert_eq!(hash_file(&copy).unwrap(), hash);
    replace_bytes(&copy, 44, &[0xAA, 0]);
    assert_ne!(hash_file(&copy).unwrap(), hash);
}

#[test]
fn empty_corrupt_unsupported_and_truncated_inputs_are_errors() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("bad.bin");
    let decode = || decode_file(&path, |_, _| Ok(()));
    fs::write(&path, []).unwrap();
    assert!(matches!(decode(), Err(Error::Empty)));
    pcm_fixture(&path, AudioFormat::Wav, 0, 1);
    assert!(matches!(decode(), Err(Error::Empty)));

    for format in [AudioFormat::Wav, AudioFormat::Aiff] {
        pcm_fixture(&path, format, 10_000, 1);
        let len = fs::metadata(&path).unwrap().len();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(len - 7)
            .unwrap();
        assert!(matches!(decode(), Err(Error::Truncated(_))), "{format:?}");
        let caches = temp.path().join("cache");
        assert!(open_waveform(&path, &caches).is_err());
        assert_eq!(fs::read_dir(caches).unwrap().count(), 0);
    }

    pcm_fixture(&path, AudioFormat::Wav, 32, 1);
    replace_bytes(&path, 12, b"BAD!");
    assert!(matches!(decode(), Err(Error::Corrupt(_))), "{:?}", decode());
    fs::write(&path, vec![b'x'; 2 * 1024 * 1024]).unwrap();
    assert!(
        matches!(decode(), Err(Error::Unsupported(_))),
        "{:?}",
        decode()
    );
}

#[test]
fn every_peak_and_partial_window_matches_a_brute_force_reference() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("tone.wav");
    // Exercises complete points, ties, and a partial at each of the zoom levels.
    let frames = 10_003;
    pcm_fixture(&source, AudioFormat::Wav, frames, 2);
    let mut wave = open_waveform(&source, temp.path().join("cache")).unwrap();
    let mut keys = [Peak::default(); 2];
    for zoom in Zoom::ALL {
        let width = zoom.frames() as usize;
        assert_eq!(
            wave.point_count(zoom) as usize,
            (frames as usize).div_ceil(width)
        );
        for point in (0..wave.point_count(zoom)).rev() {
            wave.read_point(zoom, point, &mut keys).unwrap();
            let start = point as usize * width;
            let end = (start + width).min(frames as usize);
            for (channel, peak) in keys.iter().enumerate() {
                let samples =
                    (start..end).map(|frame| f32::from(fixture_sample(frame, channel)) / 32768.0);
                let low = samples.clone().reduce(f32::min).unwrap();
                let high = samples.reduce(f32::max).unwrap();
                assert_eq!(
                    *peak,
                    Peak {
                        min: low,
                        max: high
                    },
                    "{zoom:?} #{point}"
                );
            }
        }
        assert!(
            wave.read_point(zoom, wave.point_count(zoom), &mut keys)
                .is_err()
        );
    }
}

#[test]
fn cache_reuses_identical_assets_and_rebuilds_after_version_or_hash_mismatch() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("tone.wav");
    let caches = temp.path().join("cache");
    pcm_fixture(&path, AudioFormat::Wav, 6145, 1);
    let first = open_waveform(&path, &caches).unwrap();
    let hash = first.hash();
    let cache = first.path();
    let expected = fs::read(cache).unwrap();
    let original_time = fs::metadata(cache).unwrap().modified().unwrap();
    let copy = temp.path().join("copy.wav");
    fs::copy(&path, &copy).unwrap();
    let hit = open_waveform(&copy, &caches).unwrap();
    assert_eq!(hit.path(), cache);
    assert_eq!(hit.info(), first.info());
    assert_eq!(
        fs::metadata(cache).unwrap().modified().unwrap(),
        original_time
    );

    for (offset, bytes) in [(4, [0xFF; 4]), (8, [0xAA; 4])] {
        replace_bytes(cache, offset, &bytes);
        let rebuilt = open_waveform(&path, &caches).unwrap();
        assert_eq!(rebuilt.hash(), hash);
        assert_eq!(fs::read(rebuilt.path()).unwrap(), expected);
    }

    replace_bytes(&path, 44, &[0xFF, 0x7F]);
    let changed = open_waveform(&path, &caches).unwrap();
    assert_ne!(changed.hash(), hash);
    assert_ne!(changed.path(), cache);
    assert_eq!(fs::read_dir(caches).unwrap().count(), 2);
}

#[test]
fn large_file_is_imported_with_bounded_peak_memory() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("long.wav");
    let frames = 8 * 1024 * 1024;
    pcm_fixture(&path, AudioFormat::Wav, frames, 2);
    let usage = allocation_counter::measure(|| {
        let wave = open_waveform(path, temp.path().join("cache")).unwrap();
        assert_eq!(wave.info().frames, u64::from(frames));
        assert_eq!(wave.point_count(Zoom::Frames256), u64::from(frames / 256));
        assert!(fs::metadata(wave.path()).unwrap().len() < 1024 * 1024);
    });
    println!("32 MiB WAV import peak heap use: {} bytes", usage.bytes_max);
    assert!(usage.bytes_max < 4 * 1024 * 1024, "{usage:?}");
}

#[test]
#[ignore = "fixture encoder requires ffmpeg with FLAC, libmp3lame and libvorbis"]
fn decodes_generated_flac_mp3_and_vorbis_and_rejects_truncation() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("generated.wav");
    let frames = 2 * SAMPLE_RATE;
    pcm_fixture(&input, AudioFormat::Wav, frames, 2);
    for (name, encoder, format, options) in [
        ("generated.flac", "flac", AudioFormat::Flac, [].as_slice()),
        (
            "generated.mp3",
            "libmp3lame",
            AudioFormat::Mp3,
            [].as_slice(),
        ),
        (
            "generated.ogg",
            "libvorbis",
            AudioFormat::OggVorbis,
            [].as_slice(),
        ),
        (
            "untagged.mp3",
            "libmp3lame",
            AudioFormat::Mp3,
            ["-write_xing", "0"].as_slice(),
        ),
    ] {
        let path = temp.path().join(name);
        let output = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-i"])
            .arg(&input)
            .args(["-c:a", encoder])
            .args(options)
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{encoder}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut peak = 0.0_f32;
        let info = decode_file(&path, |_, samples| {
            for &sample in samples {
                peak = peak.max(sample.abs());
            }
            Ok(())
        })
        .unwrap_or_else(|err| panic!("{format:?}: {err}"));
        assert_eq!(info.spec.format, format);
        assert_eq!(info.spec.channels, 2);
        assert_eq!(info.spec.sample_rate, SAMPLE_RATE);
        if options.is_empty() {
            assert_eq!(info.frames, u64::from(frames), "{format:?}");
        } else {
            // Without gapless metadata, raw MP3 frames include encoder padding.
            assert!(info.frames >= u64::from(frames));
        }
        assert_eq!(
            info.spec.bit_depth,
            (format == AudioFormat::Flac).then_some(16)
        );
        assert!((0.30..=0.45).contains(&peak), "{format:?}: {peak}");

        let len = fs::metadata(&path).unwrap().len();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(len - 17)
            .unwrap();
        let result = decode_file(&path, |_, _| Ok(()));
        assert!(
            matches!(result, Err(Error::Truncated(_))),
            "{format:?}: {result:?}"
        );
    }
}
