use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use sha2::{Digest, Sha256};
use tempfile::tempdir;
use xyn_take::{
    Discontinuity, DiscontinuityKind, EventStatus, PushStatus, SampleFormat, TakeOptions,
    TakeWriter, salvage,
};

fn wav_chunk<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let mut offset = 12;
    while offset + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let end = offset + 8 + size;
        if &bytes[offset..offset + 4] == tag {
            return Some(&bytes[offset + 8..end]);
        }
        offset = end + size % 2;
    }
    None
}

fn staged_audio(root: &Path) -> PathBuf {
    let stage = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_dir())
        .unwrap();
    stage.join("audio.wav.part")
}

fn read_pcm(path: &Path) -> Vec<f32> {
    let wav = fs::read(path).unwrap();
    let (samples, remainder) = wav_chunk(&wav, b"data").unwrap().as_chunks::<4>();
    assert!(remainder.is_empty());
    samples.iter().copied().map(f32::from_le_bytes).collect()
}

#[test]
fn rt_push_has_no_allocations_or_deallocations() {
    let root = tempdir().unwrap();
    let (mut input, writer) =
        TakeWriter::start(root.path(), "rt.wav", TakeOptions::default()).unwrap();
    let block = [0.25; 128];
    let oversized = vec![0.0; 32_770];
    let stats = allocation_counter::measure(|| {
        assert_eq!(input.push(&block), PushStatus::Accepted);
        assert_eq!(input.push(&oversized), PushStatus::Dropped);
        assert!(input.disconnect());
        assert_eq!(input.push(&block), PushStatus::Closed);
    });
    assert_eq!(stats.count_total, 0);
    assert_eq!(stats.bytes_current, 0);
    let record = writer.finish().unwrap();
    assert_eq!(record.frames, 64);
}

#[test]
fn drop_and_device_events_keep_their_timeline_positions() {
    let root = tempdir().unwrap();
    let options = TakeOptions {
        channels: 1,
        start_position: 100,
        ring_capacity: 16,
        ..TakeOptions::default()
    };
    let (mut input, writer) = TakeWriter::start(root.path(), "events.wav", options).unwrap();
    assert_eq!(input.push(&[0.25, 0.5]), PushStatus::Accepted);
    assert_eq!(input.push(&[0.0; 17]), PushStatus::Dropped);
    assert_eq!(input.xrun(3), EventStatus::Accepted);
    assert_eq!(input.rate_change(44_100), EventStatus::Accepted);
    assert_eq!(input.push(&[-0.125]), PushStatus::Accepted);
    assert!(input.disconnect());
    assert_eq!(input.push(&[1.0]), PushStatus::Closed);

    let take = writer.finish().unwrap();
    assert_eq!(take.start_position, 100);
    assert_eq!(take.sample_rate, 48_000);
    assert_eq!(take.channels, 1);
    assert!(!take.salvaged);
    assert_eq!(take.frames, 3);
    assert_eq!(read_pcm(&take.path), [0.25, 0.5, -0.125]);
    let reason = |position, missing_frames, kind| Discontinuity {
        position,
        missing_frames,
        kind,
    };
    use DiscontinuityKind::*;
    assert_eq!(
        take.discontinuities,
        [
            reason(102, 17, RingOverflow),
            reason(119, 3, Xrun),
            reason(122, 0, RateChange { new_rate: 44_100 }),
            reason(123, 0, DeviceDisconnect),
        ]
    );
    let bytes = fs::read(&take.path).unwrap();
    let hash: [u8; 32] = Sha256::digest(&bytes).into();
    assert_eq!(take.sha256, hash);
    let metadata: serde_json::Value =
        serde_json::from_slice(wav_chunk(&bytes, b"xYdi").unwrap()).unwrap();
    assert_eq!(metadata["schema_version"], 1);
    assert_eq!(metadata["start_position"], 100);
    assert_eq!(metadata["salvaged"], false);
    assert_eq!(
        metadata["discontinuities"],
        serde_json::to_value(&take.discontinuities).unwrap()
    );
}

#[test]
fn a_committed_take_is_recovered_bit_exact_after_abandonment_and_a_torn_frame() {
    let root = tempdir().unwrap();
    let options = TakeOptions {
        sample_rate: 1_000,
        channels: 1,
        start_position: 614,
        commit_interval: Duration::from_millis(4),
        ..TakeOptions::default()
    };
    let (mut input, writer) = TakeWriter::start(root.path(), "original.wav", options).unwrap();
    let audio = staged_audio(root.path());
    let samples = [
        0.0,
        -0.0,
        -0.25,
        f32::from_bits(0x3b9d_feb1),
        1.25,
        1.0,
        0.5,
        -0.5,
    ];
    assert_eq!(input.xrun(12), EventStatus::Accepted);
    assert_eq!(input.push(&samples), PushStatus::Accepted);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut header = [0; 132];
        fs::File::open(&audio)
            .unwrap()
            .read_exact(&mut header)
            .unwrap();
        if header[128..132] == 32_u32.to_le_bytes() {
            break;
        }
        assert!(Instant::now() < deadline, "take never checkpointed");
        thread::sleep(Duration::from_millis(1));
    }
    assert!(salvage(root.path()).unwrap().recovered.is_empty());
    drop(writer);
    assert_eq!(input.push(&[0.0]), PushStatus::Closed);
    assert!(!root.path().join("original.wav").exists());
    OpenOptions::new()
        .append(true)
        .open(&audio)
        .unwrap()
        .write_all(&[55, 33, 99])
        .unwrap();
    OpenOptions::new()
        .append(true)
        .open(audio.with_file_name("events.jsonl"))
        .unwrap()
        .write_all(b"{\"type\":\"event")
        .unwrap();

    let result = salvage(root.path()).unwrap();
    assert!(result.failed.is_empty());
    let [take] = result.recovered.as_slice() else {
        panic!("{result:?}")
    };
    assert!(take.salvaged);
    assert_eq!(take.start_position, 614);
    assert_eq!(take.frames, 8);
    assert_eq!(
        take.discontinuities,
        [Discontinuity {
            position: 614,
            missing_frames: 12,
            kind: DiscontinuityKind::Xrun,
        }]
    );
    assert_eq!(
        read_pcm(&take.path)
            .iter()
            .map(|s| s.to_bits())
            .collect::<Vec<_>>(),
        samples.map(f32::to_bits)
    );
    assert!(salvage(root.path()).unwrap().recovered.is_empty());
}

#[test]
fn publish_never_overwrites_and_recovery_ignores_partial_metadata_after_seal() {
    let root = tempdir().unwrap();
    let output = root.path().join("protected.wav");
    fs::write(&output, b"original approved take").unwrap();
    let (mut input, writer) =
        TakeWriter::start(root.path(), "protected.wav", TakeOptions::default()).unwrap();
    assert_eq!(input.push(&[1.0, -1.0, 0.25, -0.25]), PushStatus::Accepted);
    let staged = staged_audio(root.path());
    assert_eq!(
        writer.finish().unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&output).unwrap(), b"original approved take");
    let length = fs::metadata(&staged).unwrap().len();
    OpenOptions::new()
        .write(true)
        .open(&staged)
        .unwrap()
        .set_len(length - 3)
        .unwrap();

    let recovered = salvage(root.path()).unwrap();
    let [take] = recovered.recovered.as_slice() else {
        panic!("{recovered:?}")
    };
    assert_eq!(take.frames, 2);
    assert_eq!(read_pcm(&take.path), [1.0, -1.0, 0.25, -0.25]);
    assert_eq!(fs::read(&output).unwrap(), b"original approved take");
}

#[test]
fn publishes_pcm24_with_odd_data_padding_and_preserves_unknown_stage() {
    let root = tempdir().unwrap();
    let unknown = root.path().join(".xyn-take-unrecognized");
    fs::create_dir(&unknown).unwrap();
    let unknown_audio = unknown.join("audio.wav.part");
    fs::write(&unknown_audio, b"do not touch").unwrap();
    let options = TakeOptions {
        channels: 1,
        format: SampleFormat::Pcm24,
        ..TakeOptions::default()
    };
    let (mut input, writer) = TakeWriter::start(root.path(), "integer.wav", options).unwrap();
    assert_eq!(input.push(&[-1.0, 0.5, 1.0]), PushStatus::Accepted);
    let take = writer.finish().unwrap();
    assert_eq!(take.format, SampleFormat::Pcm24);
    let wav = fs::read(take.path).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(
        u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize + 8,
        wav.len()
    );
    assert_eq!(
        wav_chunk(&wav, b"data"),
        Some(&[0, 0, 128, 0, 0, 64, 255, 255, 127][..])
    );
    assert!(wav_chunk(&wav, b"xYdi").is_some());
    let report = salvage(root.path()).unwrap();
    assert!(report.recovered.is_empty());
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].path, unknown);
    assert_eq!(fs::read(&unknown_audio).unwrap(), b"do not touch");
}

#[test]
fn take_waveform_matches_a_fresh_decode_in_both_recording_formats() {
    for format in [SampleFormat::Float32, SampleFormat::Pcm24] {
        let root = tempdir().unwrap();
        let cache = root.path().join("cache");
        let (mut input, writer, reader) = TakeWriter::start_with_waveform(
            root.path(),
            "take.wav",
            TakeOptions {
                format,
                ..TakeOptions::default()
            },
            &cache,
        )
        .unwrap();
        let samples: Vec<_> = (0..9_370)
            .map(|i| ((i % 187) as f32 - 91.0) / 73.0)
            .collect();
        assert_eq!(input.push(&samples), PushStatus::Accepted);
        let take = writer.finish().unwrap();
        assert_eq!(reader.snapshot().info().frames, take.frames);
        let live = xyn_media::open_waveform(&take.path, &cache).unwrap();
        assert_eq!(live.hash().0, take.sha256);
        assert_eq!(take.waveform, Some(Ok(live.path().to_owned())));
        let decoded = xyn_media::open_waveform(&take.path, root.path().join("reference")).unwrap();
        assert_eq!(
            fs::read(live.path()).unwrap(),
            fs::read(decoded.path()).unwrap()
        );
    }
}

#[test]
fn invalid_take_inputs_fail_without_staging_or_advancing() {
    let root = tempdir().unwrap();
    let options = TakeOptions::default();
    assert_eq!(options.sample_rate, 48_000);
    assert_eq!(options.channels, 2);
    assert_eq!(options.format, SampleFormat::Float32);
    assert_eq!(options.start_position, 0);
    assert_eq!(options.ring_capacity, 16_384);
    assert_eq!(options.commit_interval, Duration::from_secs(2));
    for name in [
        "../take.wav",
        "/tmp/take.wav",
        "take.WAV",
        ".xyn-take-private.wav",
    ] {
        let error = TakeWriter::start(root.path(), name, options).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }
    let invalid_options = [
        TakeOptions {
            sample_rate: 0,
            ..options
        },
        TakeOptions {
            sample_rate: u32::MAX,
            ..options
        },
        TakeOptions {
            channels: 0,
            ..options
        },
        TakeOptions {
            channels: 9,
            ..options
        },
        TakeOptions {
            ring_capacity: 0,
            ..options
        },
        TakeOptions {
            ring_capacity: (1 << 20) + 1,
            ..options
        },
        TakeOptions {
            commit_interval: Duration::ZERO,
            ..options
        },
    ];
    for options in invalid_options {
        let error = TakeWriter::start(root.path(), "take.wav", options).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);

    let options = TakeOptions {
        start_position: u64::MAX - 1,
        ..options
    };
    let (mut input, writer) = TakeWriter::start(root.path(), "end.wav", options).unwrap();
    assert_eq!(input.push(&[0.25]), PushStatus::InvalidInput);
    assert_eq!(input.xrun(2), EventStatus::InvalidInput);
    assert_eq!(input.rate_change(0), EventStatus::InvalidInput);
    assert_eq!(input.push(&[0.25, -0.25]), PushStatus::Accepted);
    assert_eq!(input.push(&[0.0, 0.0]), PushStatus::InvalidInput);
    let take = writer.finish().unwrap();
    assert_eq!(take.start_position, u64::MAX - 1);
    assert_eq!(take.frames, 1);
    assert!(take.discontinuities.is_empty());
}

#[test]
fn a_waveform_cache_failure_keeps_the_published_take() {
    let root = tempdir().unwrap();
    let cache = root.path().join("occupied");
    fs::write(&cache, b"unrelated").unwrap();
    let (mut input, writer, reader) =
        TakeWriter::start_with_waveform(root.path(), "take.wav", TakeOptions::default(), &cache)
            .unwrap();
    assert_eq!(input.push(&[0.25; 512]), PushStatus::Accepted);
    let take = writer.finish().unwrap();
    assert!(matches!(take.waveform, Some(Err(_))));
    assert_eq!(read_pcm(&take.path), [0.25; 512]);
    assert_eq!(reader.snapshot().info().frames, 256);
    assert_eq!(fs::read(cache).unwrap(), b"unrelated");
}

/// Child half of the crash test below: record a gap, then enough audio for
/// the 64 KiB PCM buffer to flush on its own, and exit without running any
/// destructor or reaching the next checkpoint.
#[test]
fn crash_child_after_pcm_flush() {
    let Some(root) = std::env::var_os("XYN_TAKE_CRASH_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let options = TakeOptions {
        commit_interval: Duration::from_secs(3600),
        ..TakeOptions::default()
    };
    let (mut input, writer) = TakeWriter::start(&root, "crash.wav", options).unwrap();
    let audio = staged_audio(&root);
    let header = fs::metadata(&audio).unwrap().len();
    assert_eq!(input.xrun(480), EventStatus::Accepted);
    let block = [0.25_f32; 2 * 256];
    for _ in 0..33 {
        while input.push(&block) == PushStatus::Dropped {
            thread::sleep(Duration::from_millis(1));
        }
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while fs::metadata(&audio).unwrap().len() <= header {
        assert!(Instant::now() < deadline, "PCM buffer never flushed");
        thread::sleep(Duration::from_millis(1));
    }
    std::mem::forget((input, writer));
    std::process::abort();
}

#[test]
fn a_gap_survives_a_crash_after_later_pcm_reaches_disk() {
    let root = tempdir().unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child_after_pcm_flush", "--nocapture"])
        .env("XYN_TAKE_CRASH_ROOT", root.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success(), "child should abort, not exit cleanly");

    let report = salvage(root.path()).unwrap();
    assert!(report.failed.is_empty(), "{report:?}");
    let [take] = report.recovered.as_slice() else {
        panic!("{report:?}")
    };
    assert!(take.frames >= 8_192, "{} frames recovered", take.frames);
    assert_eq!(
        take.discontinuities,
        [Discontinuity {
            position: 0,
            missing_frames: 480,
            kind: DiscontinuityKind::Xrun,
        }]
    );
}
