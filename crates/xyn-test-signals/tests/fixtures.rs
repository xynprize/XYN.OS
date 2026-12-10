use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

use xyn_test_signals::{
    Audio, Error, LICENSE, Manifest, Midi, Spec, generate, manifest_path, regenerate,
};

fn wav(generator: Audio, frames: u64) -> Spec {
    Spec::Wav {
        sample_rate: 48_000,
        channels: 1,
        frames,
        level_dbfs: -18.0,
        seed: 42,
        generator,
    }
}

fn midi(generator: Midi) -> Spec {
    Spec::Midi {
        ticks: 961,
        micros_per_quarter: 500_000,
        channel: 2,
        velocity: 100,
        seed: 0,
        generator,
    }
}

fn samples(root: &Path, spec: &Spec) -> Vec<f32> {
    let path = root.join("audio.wav");
    generate(&path, spec).unwrap();
    let mut output = Vec::new();
    xyn_media::decode_file(path, |_, samples| {
        output.extend(samples);
        Ok(())
    })
    .unwrap();
    output
}

#[test]
fn golden_hashes_cover_all_generators() {
    let root = tempfile::tempdir().unwrap();
    let signals = [
        wav(Audio::Sine { hz: 1000.0 }, 1200),
        wav(
            Audio::LogSweep {
                start_hz: 20.0,
                end_hz: 10_000.0,
            },
            1200,
        ),
        wav(Audio::Impulse { at_frame: 27 }, 1200),
        wav(
            Audio::ClickTrain {
                micros_per_quarter: 25_000,
            },
            2401,
        ),
        wav(Audio::WhiteNoise, 1200),
        wav(Audio::PinkNoise, 1200),
        wav(Audio::Silence, 1200),
        midi(Midi::Chord {
            pitches: vec![60, 64, 67],
        }),
        midi(Midi::NoteSweep {
            first_pitch: 64,
            last_pitch: 60,
        }),
    ];
    let mut hashes = Vec::new();
    for signal in signals {
        let a = generate(&root.path().join("a"), &signal).unwrap();
        let b = generate(&root.path().join("b"), &signal).unwrap();
        assert_eq!(a, b);
        hashes.push(a.sha256);
    }
    assert_eq!(
        hashes,
        [
            "546c9915c4dd9fed27d1c66e0ec2488270dce5e861897b5576870ee94afcb5ac",
            "187d11a339b6baefc3f906cd0eb3514bbc33ddc5798dcb221f0854f25a0a3f58",
            "f9f835dd6b9b7d55fe54ab56c4fa15450cef7028745345ff104812b3e8c57bde",
            "e4624d5dec93e075940082dbe3f914f6f6a127e76ffd5ca6305b6fdd46da4a6b",
            "685e11fe6f0af9b30065f44dcf9bb647a4772d6f942ed52851947ea24589f5f6",
            "7a17a1e24403099293ee6b69e7ec764d5154c4eafb700b76bf584006a93c3836",
            "00ed505ccd8eec6d92335ea2807f0a4aae3781ef7b7b29cb7de020db035f63f7",
            "28cd2fdddef6d553441b650859d2a2b1ce5d2fab8731fe0d71bbc33ee9b2d035",
            "c7ee370ca10526c942796bdb0b7c34cf5ae71d4f95213411d128ee2a69d1d94e",
        ]
    );
}

#[test]
fn tone_sweep_and_impulse_have_the_expected_level_and_timing() {
    let dir = tempfile::tempdir().unwrap();
    let amplitude = 10_f64.powf(-18.0 / 20.0);
    let tone = samples(dir.path(), &wav(Audio::Sine { hz: 1000.0 }, 48000));
    let rms = (tone.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / tone.len() as f64).sqrt();
    assert!((rms - amplitude / 2_f64.sqrt()).abs() < 1e-7, "{rms}");
    let crossings = |block: &[f32]| {
        let positions: Vec<_> = block
            .windows(2)
            .enumerate()
            .filter_map(|(i, pair)| {
                (pair[0] <= 0.0 && pair[1] > 0.0)
                    .then_some(i as f64 - f64::from(pair[0]) / f64::from(pair[1] - pair[0]))
            })
            .collect();
        (positions.len() - 1) as f64 * 48000.0 / (positions.last().unwrap() - positions[0])
    };
    assert!((crossings(&tone) - 1000.0).abs() < 0.01);
    let sweep = samples(
        dir.path(),
        &wav(
            Audio::LogSweep {
                start_hz: 200.0,
                end_hz: 2_000.0,
            },
            96000,
        ),
    );
    assert!((crossings(&sweep[..2400]) - 200.0).abs() < 8.0);
    assert!((crossings(&sweep[93600..]) - 2000.0).abs() < 70.0);
    let impulse = samples(dir.path(), &wav(Audio::Impulse { at_frame: 27 }, 100));
    assert_eq!(impulse[27], amplitude as f32);
    assert_eq!(impulse.iter().filter(|&&sample| sample != 0.0).count(), 1);
    let train = samples(
        dir.path(),
        &wav(
            Audio::ClickTrain {
                micros_per_quarter: 25_001,
            },
            3601,
        ),
    );
    assert_eq!(
        train
            .iter()
            .enumerate()
            .filter_map(|(frame, &sample)| (sample != 0.0).then_some(frame))
            .collect::<Vec<_>>(),
        [0, 1200, 2400, 3600]
    );
}

#[test]
fn pink_power_spectral_density_falls_three_db_per_octave() {
    let dir = tempfile::tempdir().unwrap();
    const SIZE: usize = 4096;
    let data = samples(dir.path(), &wav(Audio::PinkNoise, (SIZE * 16) as u64));
    let window: Vec<_> = (0..SIZE)
        .map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / SIZE as f64).cos())
        .collect();
    let bands: Vec<f64> = (0..6)
        .map(|octave| {
            let base = 8 << octave;
            let mut total = 0.0;
            for index in 0..8 {
                let bin = base + index * base / 8;
                let coefficient = 2.0 * (std::f64::consts::TAU * bin as f64 / SIZE as f64).cos();
                for block in data.as_chunks::<SIZE>().0 {
                    let (mut a, mut b) = (0.0, 0.0);
                    for (&sample, &weight) in block.iter().zip(&window) {
                        (a, b) = (f64::from(sample) * weight + coefficient * a - b, a);
                    }
                    total += a * a + b * b - coefficient * a * b;
                }
            }
            10.0 * (total / 128.0).log10()
        })
        .collect();
    let slope = bands
        .iter()
        .enumerate()
        .map(|(i, &db)| (i as f64 - 2.5) * db)
        .sum::<f64>()
        / 17.5;
    assert!(
        (-3.9..=-2.1).contains(&slope),
        "slope {slope}, per-band power {bands:?}"
    );
}

#[test]
fn midi_length_pitch_velocity_and_channel_survive_writing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pitch.mid");
    for (generator, expected) in [
        (
            Midi::Chord {
                pitches: vec![60, 64, 67],
            },
            vec![60, 64, 67],
        ),
        (
            Midi::NoteSweep {
                first_pitch: 67,
                last_pitch: 63,
            },
            vec![67, 66, 65, 64, 63],
        ),
    ] {
        generate(&path, &midi(generator)).unwrap();
        let tracks = xyn_midi_file::read(&fs::read(&path).unwrap()).unwrap();
        let track = &tracks[0];
        assert_eq!(track.end_tick, Some(961));
        assert_eq!(track.tempos[0].micros_per_quarter, 500_000);
        assert!(
            track
                .notes
                .iter()
                .all(|note| note.channel == 2 && note.velocity == 100)
        );
        assert_eq!(
            track
                .notes
                .iter()
                .map(|note| note.pitch)
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            track
                .notes
                .iter()
                .map(|note| note.start + note.length)
                .max(),
            Some(961)
        );
    }
}

#[test]
fn cli_regenerates_manifest_and_refuses_a_bad_hash_before_replacement() {
    let root = tempfile::tempdir().unwrap();
    let fixture = root.path().join("noise.wav");
    let regenerated = root.path().join("repeat.wav");
    let manifest = generate(&fixture, &wav(Audio::PinkNoise, 4800)).unwrap();
    assert_eq!(manifest.license, LICENSE);
    let recipe = manifest_path(&fixture);
    let output = Command::new(env!("CARGO_BIN_EXE_xyn-signal"))
        .arg("--regenerate")
        .arg(recipe)
        .arg(&regenerated)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let restored: Manifest =
        serde_json::from_slice(&fs::read(manifest_path(&regenerated)).unwrap()).unwrap();
    assert_eq!(manifest, restored);
    assert_eq!(fs::read(fixture).unwrap(), fs::read(&regenerated).unwrap());
    let mut bad = restored;
    bad.sha256 = "0".repeat(64);
    assert!(matches!(
        regenerate(&regenerated, &bad),
        Err(Error::HashMismatch)
    ));
    assert_ne!(
        xyn_media::hash_file(regenerated).unwrap().to_string(),
        bad.sha256
    );
}

#[test]
fn a_folder_destination_leaves_the_existing_manifest_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = dir.path().join("tone.wav");
    let spec = wav(Audio::Silence, 480);
    generate(&fixture, &spec).unwrap();
    let manifest = fs::read(manifest_path(&fixture)).unwrap();
    fs::remove_file(&fixture).unwrap();
    fs::create_dir(&fixture).unwrap();
    let recipe = dir.path().join("recipe.json");
    fs::write(
        &recipe,
        serde_json::to_vec(&wav(Audio::PinkNoise, 480)).unwrap(),
    )
    .unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_xyn-signal"))
        .arg(&recipe)
        .arg(&fixture)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("is a directory"));
    assert_eq!(fs::read(manifest_path(&fixture)).unwrap(), manifest);

    // A directory-form path names no file either.
    let folder = dir.path().join("folder.wav/");
    assert!(matches!(
        generate(&folder, &spec),
        Err(Error::Invalid("fixture destination is a directory"))
    ));
    assert!(!dir.path().join("folder.wav").exists());
}

#[test]
fn cli_rejects_fixture_and_sidecar_recipe_collisions() {
    let dir = tempfile::tempdir().unwrap();
    let data = serde_json::to_vec(&wav(Audio::Silence, 480)).unwrap();
    for (input, output) in [("tone.wav", "tone.wav"), ("tone.wav.json", "tone.wav")] {
        let input = dir.path().join(input);
        fs::write(&input, &data).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_xyn-signal"))
            .arg(&input)
            .arg(dir.path().join(output))
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("collides"));
        assert_eq!(fs::read(input).unwrap(), data);
    }
}

#[test]
fn cli_regeneration_accepts_its_own_sidecar_but_not_the_fixture_itself() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("tone.wav");
    let manifest = generate(&output, &wav(Audio::Silence, 480)).unwrap();
    let sidecar = manifest_path(&output);
    let run = |input: &Path| {
        Command::new(env!("CARGO_BIN_EXE_xyn-signal"))
            .arg("--regenerate")
            .arg(input)
            .arg(&output)
            .output()
            .unwrap()
    };
    assert!(run(&sidecar).status.success());
    let restored: Manifest = serde_json::from_slice(&fs::read(&sidecar).unwrap()).unwrap();
    assert_eq!(restored, manifest);
    let data = fs::read(sidecar).unwrap();
    fs::write(&output, &data).unwrap();
    let result = run(&output);
    assert!(!result.status.success());
    assert_eq!(fs::read(output).unwrap(), data);
}

#[test]
fn cli_replays_unedited_high_precision_sine_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let recipe = dir.path().join("recipe.json");
    let output = dir.path().join("tone.wav");
    let copy = dir.path().join("copy.wav");
    fs::write(&recipe, br#"{"format":"wav","sampleRate":48000,"channels":1,"frames":48000,"levelDbfs":-18,"generator":{"kind":"sine","hz":999.99999999999529}}"#).unwrap();
    let tool = env!("CARGO_BIN_EXE_xyn-signal");
    assert!(
        Command::new(tool)
            .arg(recipe)
            .arg(&output)
            .status()
            .unwrap()
            .success()
    );
    let replay = Command::new(tool)
        .arg("--regenerate")
        .arg(manifest_path(&output))
        .arg(&copy)
        .output()
        .unwrap();
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stderr)
    );
    assert_eq!(fs::read(output).unwrap(), fs::read(copy).unwrap());
}

#[test]
fn cli_reads_a_recipe_from_stdin_pipe() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("tone.wav");
    let spec = wav(Audio::Sine { hz: 1000.0 }, 480);
    let run = |args: &[&str], path: &Path, input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_xyn-signal"))
            .args(args)
            .arg("/dev/stdin")
            .arg(path)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    run(&[], &output, &serde_json::to_vec(&spec).unwrap());
    let manifest = fs::read(manifest_path(&output)).unwrap();
    let decoded: Manifest = serde_json::from_slice(&manifest).unwrap();
    assert_eq!(decoded.spec, spec);
    let copy = dir.path().join("copy.wav");
    run(&["--regenerate"], &copy, &manifest);
    assert_eq!(fs::read(copy).unwrap(), fs::read(output).unwrap());
}
