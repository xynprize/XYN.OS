use std::{path::Path, process::Command};

use serde_json::Value;
use xyn_media::{WavEncoding, WavOptions, export_wav, resample_pcm};
use xyn_render::compare::{Options, Profile, compare_files};

fn wav(path: &Path, rate: u32, channels: usize, samples: &[f32]) {
    export_wav(
        path,
        WavOptions::new(rate, channels, WavEncoding::Float32),
        |writer| writer.write(samples),
    )
    .unwrap();
}

fn fixture(frames: usize) -> Vec<f32> {
    // Integer arithmetic keeps this aperiodic fixture stable between targets.
    let mut seed = 0x9e37_79b9_u32;
    (0..frames * 2)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            ((seed >> 16) as i32 - 32768) as f32 / 65536.0
        })
        .collect()
}

#[test]
fn identical_decodes_are_bit_exact() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    let samples = fixture(2048);
    wav(&a, 48_000, 2, &samples);
    wav(&b, 48_000, 2, &samples);
    let report = compare_files(
        &a,
        &b,
        Options {
            profile: Profile::BitExact,
            ..Options::default()
        },
    )
    .unwrap();
    assert!(report.bit_exact && report.aligned_bit_exact && report.within_tolerance);
    assert_eq!(report.offset_frames, 0);
    assert_eq!(report.peak_difference, 0.0);
    assert_eq!(report.rms_difference, 0.0);
    assert_eq!(report.null_depth_db, None);
    assert!(report.first_frame_over_tolerance.is_none());
}

#[test]
fn finds_delay_in_both_directions_and_rejects_unaligned_residual_outside_window() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("late.wav");
    let samples = fixture(4097);
    let delay = 37;
    let late: Vec<_> = [0.0; 74]
        .into_iter()
        .chain(samples.iter().copied())
        .collect();
    wav(&a, 48_000, 2, &samples);
    wav(&b, 48_000, 2, &late);

    for (reference, candidate, offset) in [(&a, &b, delay), (&b, &a, -delay)] {
        let report = compare_files(reference, candidate, Options::default()).unwrap();
        assert_eq!(report.offset_frames, offset);
        assert!(!report.bit_exact);
        assert!(report.aligned_bit_exact && report.within_tolerance);
        assert_eq!(report.peak_difference, 0.0);
    }
    let narrow = compare_files(
        &a,
        &b,
        Options {
            max_offset_frames: 0,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(narrow.offset_frames, 0);
    assert!(!narrow.within_tolerance);
    assert_eq!(
        narrow.first_frame_over_tolerance.unwrap().reference_frame,
        0
    );
}

#[test]
fn preserves_gain_and_polarity_differences_and_locates_one_sample_glitch() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    let samples = fixture(2048);
    wav(&a, 48_000, 2, &samples);

    for gain in [0.5, -1.0] {
        let changed: Vec<_> = samples.iter().map(|x| x * gain).collect();
        wav(&b, 48_000, 2, &changed);
        let report = compare_files(&a, &b, Options::default()).unwrap();
        assert!(!report.within_tolerance);
        assert_eq!(report.offset_frames, 0);
        let first = report.first_frame_over_tolerance.unwrap();
        assert_eq!(first.reference_frame, 0);
        assert_eq!(first.channel, 0);
        assert_eq!(first.candidate, first.reference * gain);
        let expected = 20.0 * (1.0_f64 - f64::from(gain)).abs().log10();
        assert!((report.null_depth_db.unwrap() - expected).abs() < 1e-10);
    }

    let mut late: Vec<_> = [0.0; 22]
        .into_iter()
        .chain(samples.iter().copied())
        .collect();
    late[(777 + 11) * 2 + 1] += 0.125;
    wav(&b, 48_000, 2, &late);
    let report = compare_files(&a, &b, Options::default()).unwrap();
    assert!(!report.within_tolerance);
    assert_eq!(report.offset_frames, 11);
    let glitch = report.first_frame_over_tolerance.unwrap();
    assert_eq!((glitch.reference_frame, glitch.channel), (777, 1));
    assert!((report.peak_difference - 0.125).abs() < 3e-8);
    assert!(report.rms_difference > 0.0);

    let mut tail = samples.clone();
    tail.extend([0.0, 0.25]);
    wav(&b, 48_000, 2, &tail);
    let report = compare_files(&a, &b, Options::default()).unwrap();
    assert_eq!(report.offset_frames, 0);
    assert_eq!(
        report.first_frame_over_tolerance.unwrap().reference_frame,
        2048
    );
}

#[test]
fn resampled_compares_at_the_reference_rate_and_cli_reports_ci_status() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("reference.wav");
    let b = dir.path().join("candidate.wav");
    let samples = fixture(2048);
    let mut converted = Vec::new();
    resample_pcm(
        2,
        48_000,
        44_100,
        |push| push(&samples),
        |chunk| {
            converted.extend_from_slice(chunk);
            Ok(())
        },
    )
    .unwrap();
    wav(&a, 44_100, 2, &converted);
    wav(&b, 48_000, 2, &samples);
    assert!(compare_files(&a, &b, Options::default()).is_err());
    let run = |profile| {
        Command::new(env!("CARGO_BIN_EXE_xyn-render"))
            .arg("compare")
            .arg(&a)
            .arg(&b)
            .args(["--profile", profile, "--max-offset-frames", "80"])
            .output()
            .unwrap()
    };
    let output = run("resampled");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["schemaVersion"], 1);
    assert_eq!(json["profile"], "resampled");
    assert_eq!(json["sampleRate"], 44_100);
    assert_eq!(json["candidateSampleRate"], 48_000);
    assert_eq!(json["bitExact"], false);
    assert_eq!(json["withinTolerance"], true);
    assert!(json["firstFrameOverTolerance"].is_null());

    assert_eq!(run("float").status.code(), Some(2));
    let length = converted.len();
    wav(&b, 44_100, 2, &vec![0.0; length]);
    let output = run("float");
    assert_eq!(output.status.code(), Some(1));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["withinTolerance"], false);
    assert_eq!(json["offsetFrames"], 0);
}
