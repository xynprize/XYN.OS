use std::f64::consts::TAU;
use std::fs;
use std::io;

use xyn_media::{
    Error, WavEncoding, WavOptions, decode_file, export_wav, hash_file, resample_file,
};

#[test]
fn round_trips_each_encoding_with_tail_and_clip_count() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("take.wav");
    for (encoding, depth) in [
        (WavEncoding::Int16, 16),
        (WavEncoding::Int24, 24),
        (WavEncoding::Float32, 32),
    ] {
        let mut options = WavOptions::new(48_000, 1, encoding);
        options.dither = false;
        options.tail_frames = 2;
        let report = export_wav(&path, options, |writer| writer.write(&[-1.2, 0.25, 1.2])).unwrap();
        assert_eq!(report.frames, 5);
        assert_eq!(report.clipped_samples, 2);
        let mut pcm = Vec::new();
        let info = decode_file(&path, |_, samples| {
            pcm.extend_from_slice(samples);
            Ok(())
        })
        .unwrap();
        assert_eq!(info.spec.bit_depth, Some(depth));
        assert_eq!(info.frames, 5);
        assert_eq!(&pcm[3..], &[0.0, 0.0]);
        assert_eq!(pcm[1], 0.25);
        if encoding == WavEncoding::Float32 {
            assert_eq!(pcm[0], -1.2);
            assert_eq!(pcm[2], 1.2);
        } else {
            assert_eq!(pcm[0], -1.0);
            assert_eq!(pcm[2], 1.0 - 2_f32.powi(1 - depth as i32));
        }
    }
}

#[test]
fn resamples_tone_to_project_rate_without_changing_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.wav");
    export_wav(
        &path,
        WavOptions::new(44_100, 1, WavEncoding::Float32),
        |writer| {
            let tone: Vec<_> = (0..44_100)
                .map(|i| (0.5 * (TAU * 1000.0 * f64::from(i) / 44_100.0).sin()) as f32)
                .collect();
            for block in tone.chunks(987) {
                writer.write(block)?;
            }
            Ok(())
        },
    )
    .unwrap();
    let hash = hash_file(&path).unwrap();
    let mut signal = Vec::new();
    let info = resample_file(&path, 48_000, |spec, samples| {
        assert_eq!(spec.sample_rate, 48_000);
        signal.extend_from_slice(samples);
        Ok(())
    })
    .unwrap();
    assert_eq!(info.frames, 48_000);
    assert_eq!(signal.len(), 48_000);
    let centre = &signal[4800..43_200];
    let crossings = centre
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count();
    assert!((799..=801).contains(&crossings), "{crossings}");
    let rms =
        (centre.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / centre.len() as f64).sqrt();
    assert!((rms - 0.5 / 2_f64.sqrt()).abs() < 0.001, "{rms}");
    assert_eq!(hash_file(&path).unwrap(), hash);
}

#[test]
fn default_tpdf_has_expected_quantized_silence_statistics() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dither.wav");
    export_wav(
        &path,
        WavOptions::new(48_000, 1, WavEncoding::Int16),
        |writer| {
            for _ in 0..100 {
                writer.write(&[0.0; 1000])?;
            }
            Ok(())
        },
    )
    .unwrap();
    let mut histogram = [0; 3];
    decode_file(&path, |_, block| {
        for &sample in block {
            histogram[((sample * 32768.0) as i32 + 1) as usize] += 1;
        }
        Ok(())
    })
    .unwrap();
    assert!((12_000..=13_000).contains(&histogram[0]), "{histogram:?}");
    assert!((12_000..=13_000).contains(&histogram[2]), "{histogram:?}");
}

#[test]
fn simulated_failure_never_publishes_a_partial_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("failed.wav");
    let options = WavOptions::new(48_000, 1, WavEncoding::Int16);
    let fail = |writer: &mut xyn_media::WavStream<'_>| {
        writer.write(&[0.5; 8192])?;
        Err(Error::Io(io::Error::other("simulated write failure")))
    };
    assert!(export_wav(&path, options, fail).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    fs::write(&path, b"existing").unwrap();
    assert!(export_wav(&path, options, fail).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"existing");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn float_header_contains_extension_and_total_frame_fact() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("float.wav");
    let mut opts = WavOptions::new(48_000, 2, WavEncoding::Float32);
    opts.tail_frames = 5;
    export_wav(&path, opts, |writer| writer.write(&[0.5; 6])).unwrap();
    let bytes = fs::read(path).unwrap();
    let u32_at = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    assert_eq!(u32_at(4) as usize, bytes.len() - 8);
    assert_eq!(u32_at(16), 18);
    assert_eq!(&bytes[36..42], b"\x00\x00fact");
    assert_eq!(u32_at(42), 4);
    assert_eq!(u32_at(46), 8);
    assert_eq!(&bytes[50..54], b"data");
    assert_eq!(u32_at(54), 64);
}

#[test]
fn default_dither_preserves_saturation_for_both_signs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clips.wav");
    for (encoding, step) in [
        (WavEncoding::Int16, 1.0 / 32768.0),
        (WavEncoding::Int24, 1.0 / 8388608.0),
    ] {
        let report = export_wav(&path, WavOptions::new(48_000, 2, encoding), |writer| {
            writer.write(&[-1.5, 1.5].repeat(256))
        })
        .unwrap();
        assert_eq!(report.clipped_samples, 512);
        decode_file(&path, |_, samples| {
            assert!(
                samples
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|pair| *pair == [-1.0, 1.0 - step])
            );
            Ok(())
        })
        .unwrap();
    }
}
