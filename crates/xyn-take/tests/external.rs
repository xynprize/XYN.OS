use std::{fs, path::Path};

use serde_json::json;
use xyn_control::{EngineControl, Session, storage::RootedProjectStore};
use xyn_protocol::{Command, Error, Status, tool_request};
use xyn_take::{
    ExpectedTake, TakeImportError, WaveEncoding,
    external::{Salvaged, salvage},
    import_take,
};

const TRACK: &str = "00000000-0000-4000-8000-000000000012";
const CLIP: &str = "00000000-0000-4000-8000-000000000013";

fn wave(frames: u32) -> Vec<u8> {
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + frames * 8).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16_u32.to_le_bytes());
    bytes.extend([3, 0, 2, 0]);
    bytes.extend(48_000_u32.to_le_bytes());
    bytes.extend(384_000_u32.to_le_bytes());
    bytes.extend([8, 0, 32, 0]);
    bytes.extend(b"data");
    bytes.extend((frames * 8).to_le_bytes());
    for i in 0..frames {
        let sample = (i as f32 * 0.13).sin() * 0.5;
        bytes.extend(sample.to_le_bytes());
        bytes.extend((-sample).to_le_bytes());
    }
    bytes
}

fn expected(root: &Path, frames: u64) -> ExpectedTake {
    ExpectedTake {
        project_root: root.to_owned(),
        cache_dir: root.join("cache"),
        encoding: WaveEncoding::Float32,
        sample_rate: 48_000,
        channels: 2,
        frames,
        track_id: TRACK.into(),
        clip_id: CLIP.into(),
        start_sample: 1024,
        capture_offset_frames: None,
    }
}

#[derive(Default)]
struct Engine {
    submitted: Vec<Command>,
}

impl EngineControl for Engine {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }

    fn apply_transaction(&mut self, commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        assert!(matches!(
            commands,
            [Command::AssetRegister(_), Command::AudioClipPlace(_)] | [Command::AudioClipPlace(_)]
        ));
        self.submitted.extend_from_slice(commands);
        Ok(())
    }
}

#[test]
fn imports_peaks_and_applies_asset_and_clip_in_one_mock_transaction() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("takes")).unwrap();
    let path = dir.path().join("takes/recording.wav");
    fs::write(&path, wave(128)).unwrap();
    let mut spec = expected(dir.path(), 128);
    let default = import_take(&path, &spec).unwrap();
    assert_eq!(default.clip.start_sample, 1024);
    spec.capture_offset_frames = Some(128);
    let take = import_take("takes/recording.wav", &spec).unwrap();
    assert_eq!(take.clip.start_sample, 1152);
    assert_eq!(take.clip.length_samples, 128);
    assert_eq!(take.asset.path, "takes/recording.wav");
    assert_eq!(
        take.asset.sha256,
        xyn_media::hash_file(&path).unwrap().to_string()
    );
    let mut peaks = xyn_media::open_waveform(&path, &spec.cache_dir).unwrap();
    assert_eq!(peaks.path(), take.waveform_path);
    let mut pair = [xyn_media::Peak { min: 0.0, max: 0.0 }; 2];
    peaks
        .read_point(xyn_media::Zoom::Frames256, 0, &mut pair)
        .unwrap();
    assert!(pair[0].min < -0.48 && pair[0].max > 0.48);

    let mut session = Session::new(Engine::default())
        .with_project_store(RootedProjectStore::new(dir.path()).unwrap());
    let track = session.dispatch(tool_request(
        "track".into(),
        "track.create".into(),
        json!({"trackId":TRACK,"name":"Recorded"}),
        None,
    ));
    assert_eq!(track.status, Status::Applied);
    let mut request = tool_request(
        "take".into(),
        "project.transaction".into(),
        json!({"commands":take.commands_with_registry(|_| false)}),
        None,
    );
    request.transaction_id = Some("record-take".into());
    let response = session.dispatch(request);
    assert_eq!(response.status, Status::Applied, "{response:?}");
    assert_eq!(response.revision, track.revision + 1);
    spec.clip_id = "00000000-0000-4000-8000-000000000014".into();
    spec.start_sample += 128;
    let second = import_take(&path, &spec).unwrap();
    let commands = second.commands_with_registry(|hash| hash == take.asset.sha256);
    assert_eq!(commands.len(), 1);
    let mut request = tool_request(
        "second".into(),
        "project.transaction".into(),
        json!({"commands":commands}),
        None,
    );
    request.expected_revision = Some(response.revision);
    request.transaction_id = Some("record-second".into());
    let result = session.dispatch(request);
    assert_eq!(result.status, Status::Applied, "{result:?}");
    assert_eq!(result.revision, response.revision + 1);
}

#[test]
fn detects_truncation_wrong_encoding_geometry_and_invalid_placement() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("take.wav");
    let good = wave(8);
    fs::write(&path, &good[..good.len() - 3]).unwrap();
    let mut spec = expected(dir.path(), 8);
    assert!(matches!(
        import_take(&path, &spec),
        Err(TakeImportError::TruncatedWave)
    ));

    fs::write(&path, &good).unwrap();
    spec.encoding = WaveEncoding::Pcm32;
    assert!(matches!(
        import_take(&path, &spec),
        Err(TakeImportError::GeometryMismatch {
            encoding: WaveEncoding::Float32,
            ..
        })
    ));
    spec.encoding = WaveEncoding::Float32;
    spec.frames = 7;
    assert!(matches!(
        import_take(&path, &spec),
        Err(TakeImportError::GeometryMismatch { frames: 8, .. })
    ));
    spec.frames = 8;
    spec.capture_offset_frames = Some(-1025);
    assert!(matches!(
        import_take(&path, &spec),
        Err(TakeImportError::PlacementOverflow)
    ));
    assert!(!spec.cache_dir.exists());
}

#[test]
fn salvage_keeps_originals_and_recovers_only_complete_unambiguous_frames() {
    let dir = tempfile::tempdir().unwrap();
    let good = wave(12);
    let mut zero = good.clone();
    zero[4..8].fill(0);
    zero[40..44].fill(0);
    let truncated = &good[..good.len() - 3];
    let mut wrong_length = good.clone();
    wrong_length[4..8].copy_from_slice(&36_u32.to_le_bytes());
    let mut ambiguous = good.clone();
    ambiguous[40..44].copy_from_slice(&8_u32.to_le_bytes());
    let fixtures = [
        ("valid.wav", good.as_slice()),
        ("missing.wav", &zero),
        ("torn.wav", truncated),
        ("wrong-length.wav", &wrong_length),
        ("ambiguous.wav", &ambiguous),
        ("no-header.wav", &good[..20]),
    ];
    for (name, contents) in fixtures {
        fs::write(dir.path().join(name), contents).unwrap();
    }
    let reports = salvage(dir.path());
    assert_eq!(reports.len(), 5, "{reports:?}");
    for (name, frames) in [("missing", 12), ("torn", 11), ("wrong-length", 12)] {
        let copy = dir.path().join(format!("{name}.recovered.wav"));
        assert!(reports.iter().any(|report| matches!(report,
            Salvaged::Recovered { copy: path, frames: n, .. } if *path == copy && *n == frames
        )));
        let result = import_take(&copy, &expected(dir.path(), frames)).unwrap();
        assert_eq!(result.asset.frames, frames);
        assert_eq!(fs::read(&copy).unwrap(), wave(frames as u32));
    }
    assert!(reports.iter().any(|report| matches!(report,
        Salvaged::Unrecoverable { path, error:TakeImportError::AmbiguousRecovery }
            if path.ends_with("ambiguous.wav")
    )));
    for (name, contents) in fixtures {
        assert_eq!(fs::read(dir.path().join(name)).unwrap(), contents);
    }
    let again = salvage(dir.path());
    assert_eq!(again.len(), 2, "{again:?}");
    assert!(
        again
            .iter()
            .all(|report| matches!(report, Salvaged::Unrecoverable { .. }))
    );
}

#[test]
fn missing_data_size_uses_fact_and_excludes_empty_junk() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("take.wav");
    let mut data = wave(12);
    data[40..44].fill(0);
    data.splice(36..36, *b"fact\x04\x00\x00\x00\x0c\x00\x00\x00");
    data.extend_from_slice(b"JUNK\0\0\0\0");
    fs::write(&original, &data).unwrap();
    let bad = dir.path().join("ambiguous.wav");
    data.push(0xaa);
    fs::write(&bad, &data).unwrap();
    data.pop();
    let reports = salvage(dir.path());
    assert!(
        reports
            .iter()
            .any(|r| matches!(r, Salvaged::Recovered { frames: 12, .. }))
    );
    assert!(reports.iter().any(|r| matches!(r, Salvaged::Unrecoverable {path,error:TakeImportError::AmbiguousRecovery} if path == &bad)));
    assert_eq!(fs::read(&original).unwrap(), data);
    let copy = dir.path().join("take.recovered.wav");
    assert_eq!(fs::read(&copy).unwrap().len(), 56 + 12 * 8);
    import_take(copy, &expected(dir.path(), 12)).unwrap();
}

#[test]
fn salvage_stops_at_the_fact_boundary_before_valid_trailing_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("take.wav");
    let mut bytes = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    bytes.extend(16_u32.to_le_bytes());
    bytes.extend([3, 0, 1, 0]);
    bytes.extend(48_000_u32.to_le_bytes());
    bytes.extend(192_000_u32.to_le_bytes());
    bytes.extend([4, 0, 32, 0]);
    bytes.extend(b"fact");
    bytes.extend(4_u32.to_le_bytes());
    bytes.extend(480_u32.to_le_bytes());
    bytes.extend(b"data\0\0\0\0");
    let data_offset = bytes.len();
    for sample in 0..480 {
        bytes.extend((sample as f32 / 480.0).to_le_bytes());
    }
    let data_end = bytes.len();
    bytes.extend(b"JUNK\0\0\0\0");
    fs::write(&path, &bytes).unwrap();

    let reports = salvage(dir.path());
    let [
        Salvaged::Recovered {
            copy, frames: 480, ..
        },
    ] = reports.as_slice()
    else {
        panic!("expected only the 480 capture frames: {reports:?}");
    };
    let repaired = fs::read(copy).unwrap();
    assert_eq!(repaired.len(), data_end);
    assert_eq!(&repaired[data_offset..], &bytes[data_offset..data_end]);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn missing_data_size_rejects_leading_metadata_even_when_fact_fits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("take.wav");
    let mut data = wave(1);
    data[40..44].fill(0);
    data[44..].copy_from_slice(b"JUNK\0\0\0\0");
    data.splice(36..36, *b"fact\x04\0\0\0\x01\0\0\0");
    fs::write(&path, &data).unwrap();

    assert!(matches!(
        salvage(dir.path()).as_slice(),
        [Salvaged::Unrecoverable {
            error: TakeImportError::AmbiguousRecovery,
            ..
        }]
    ));
    assert!(!dir.path().join("take.recovered.wav").exists());
    assert_eq!(fs::read(path).unwrap(), data);
}
