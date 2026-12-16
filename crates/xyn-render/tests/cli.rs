use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use xyn_media::{WavEncoding, WavOptions, decode_file, export_wav, hash_file};
use xyn_meter::{Config, Meter};

const RATE: u32 = 48_000;

struct Fixture {
    temp: tempfile::TempDir,
    plan: PathBuf,
    source: PathBuf,
    output: PathBuf,
    pcm: Vec<f32>,
}

impl Fixture {
    fn new(frames: usize, amplitude: f32) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("plan");
        fs::create_dir(&root).unwrap();
        let plan = root.join("project.json");
        let source = root.join("source.wav");
        let output = temp.path().join("out.wav");
        let pcm: Vec<_> = (0..frames)
            .flat_map(|i| [amplitude * (i as f32 * std::f32::consts::TAU / 48.0).sin(); 2])
            .collect();
        export_wav(
            &source,
            WavOptions::new(RATE, 2, WavEncoding::Float32),
            |wav| wav.write(&pcm),
        )
        .unwrap();
        let fixture = Self {
            temp,
            plan,
            source,
            output,
            pcm,
        };
        fixture.set_document(fixture.document());
        fixture
    }

    fn document(&self) -> Value {
        json!({
            "schemaVersion":1, "sampleRate":RATE,"lengthFrames":self.pcm.len()/2,"blockSize":8192,
            "sources": {"tone":{"path":"source.wav","sha256":hash_file(&self.source).unwrap().to_string()}},
            "tracks":[{"id":"tracks","kind":"bus","clips":[{"source":"tone","timelineStart":0,"length":self.pcm.len()/2}]}]
        })
    }

    fn set_document(&self, document: Value) {
        fs::write(&self.plan, serde_json::to_vec(&document).unwrap()).unwrap();
    }

    fn command(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_xyn-render"))
            .arg(&self.plan)
            .arg(&self.output)
            .args(args)
            .output()
            .unwrap()
    }

    fn report_path(&self) -> PathBuf {
        self.output.with_extension("wav.json")
    }

    fn report(&self) -> Value {
        serde_json::from_slice(&fs::read(self.report_path()).unwrap()).unwrap()
    }
}

fn ok(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn fails(output: Output, message: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains(message),
        "expected {message:?}, got {stderr}"
    );
}

#[test]
fn integer_round_trip_and_report_match_direct_meter() {
    let fixture = Fixture::new(153_001, 0.125);
    ok(fixture.command(&["--format", "24"]));
    let mut samples = Vec::new();
    let info = decode_file(&fixture.output, |_, block| {
        samples.extend_from_slice(block);
        Ok(())
    })
    .unwrap();
    assert_eq!(info.spec.bit_depth, Some(24));
    assert_eq!(info.frames, 153_001);
    assert_eq!(samples.len(), fixture.pcm.len());
    assert!(
        samples
            .iter()
            .zip(&fixture.pcm)
            .all(|(actual, expected)| (actual - expected).abs() <= 2.0 / 8388608.0)
    );

    let (mut meter, reader) = Meter::new(Config {
        sample_rate: RATE,
        channels: 2,
        max_block_frames: 4800,
        rms_window_frames: 4800,
        peak_hold_frames: u32::MAX,
        peak_release_db_per_second: 20.0,
    })
    .unwrap();
    let mut max_short = f64::NEG_INFINITY;
    for block in fixture.pcm.chunks(9600) {
        meter.process(block).unwrap();
        max_short = max_short.max(reader.try_read().unwrap().short_term_lufs);
    }
    let readings = meter.finish();
    let max_short = max_short.max(readings.short_term_lufs);
    let sample_peak = readings
        .channels
        .iter()
        .map(|channel| channel.sample_peak)
        .fold(0.0, f64::max);
    let true_peak = readings
        .channels
        .iter()
        .map(|channel| channel.true_peak)
        .fold(0.0, f64::max);
    let report = fixture.report();
    assert_eq!(report["lengthFrames"], 153_001);
    assert_eq!(report["clippedSamples"], 0);
    for (key, expected) in [
        ("samplePeak", sample_peak),
        ("truePeak", true_peak),
        ("integratedLufs", readings.integrated_lufs),
        ("maxShortTermLufs", max_short),
    ] {
        assert!(
            (report[key].as_f64().unwrap() - expected).abs() < 1e-10,
            "{key}: {}",
            report[key]
        );
    }
}

#[test]
fn clipping_writes_report_and_requires_explicit_override() {
    let fixture = Fixture::new(480, 1.5);
    fails(fixture.command(&["--format", "16"]), "render clipped");
    assert!(!fixture.output.exists());
    let rejected = fixture.output.with_extension("wav.rejected.json");
    let report: Value = serde_json::from_slice(&fs::read(&rejected).unwrap()).unwrap();
    assert!(report["clippedSamples"].as_u64().unwrap() > 0);
    assert_eq!(report["clipped"], true);
    ok(fixture.command(&["--allow-clip"]));
    assert!(fixture.output.is_file());
    assert!(!rejected.exists());
}

#[test]
fn validates_source_containment_and_hash_on_the_opened_file() {
    let fixture = Fixture::new(480, 0.1);
    let outside = fixture.temp.path().join("outside.wav");
    fs::copy(&fixture.source, &outside).unwrap();
    let link = fixture.plan.parent().unwrap().join("outside-link.wav");
    symlink(&outside, link).unwrap();
    for (path, expected) in [
        (outside.to_str().unwrap(), "source path must be relative"),
        ("../outside.wav", "source path must be relative"),
        ("outside-link.wav", "source path leaves the plan directory"),
    ] {
        let mut doc = fixture.document();
        doc["sources"]["tone"]["path"] = json!(path);
        fixture.set_document(doc);
        fails(fixture.command(&[]), expected);
        assert!(!fixture.output.exists());
    }
    let mut doc = fixture.document();
    doc["sources"]["tone"]["sha256"] = json!("0".repeat(64));
    fixture.set_document(doc);
    fails(fixture.command(&[]), "hash mismatch");
    assert!(!fixture.output.exists());
    let local_link = fixture.plan.parent().unwrap().join("in-root.wav");
    symlink(Path::new("source.wav"), local_link).unwrap();
    let mut doc = fixture.document();
    doc["sources"]["tone"]["path"] = json!("in-root.wav");
    fixture.set_document(doc);
    ok(fixture.command(&[]));
}

#[test]
fn failure_publishing_report_disposes_of_staged_audio() {
    let fixture = Fixture::new(480, 0.1);
    fs::create_dir(fixture.report_path()).unwrap();
    let before = fs::read_dir(fixture.temp.path()).unwrap().count();
    let output = fixture.command(&[]);
    assert!(!output.status.success());
    assert!(!fixture.output.exists());
    assert_eq!(fs::read_dir(fixture.temp.path()).unwrap().count(), before);
}

#[test]
fn resampling_uses_output_rate_for_file_and_report_length() {
    let fixture = Fixture::new(4801, 0.125);
    ok(fixture.command(&["--format", "32", "--rate", "44100"]));
    let info = decode_file(&fixture.output, |_, _| Ok(())).unwrap();
    assert_eq!(info.spec.sample_rate, 44_100);
    assert_eq!(info.spec.bit_depth, Some(32));
    assert_eq!(info.frames, 4411);
    assert_eq!(fixture.report()["lengthFrames"], 4411);
    assert_eq!(fixture.report()["sampleRate"], 44_100);
}

#[test]
fn concurrent_publications_keep_wav_and_report_together() {
    let a = Fixture::new(48_001, 0.125);
    let b = Fixture::new(42_005, 0.25);
    let spawn = |fixture: &Fixture| {
        Command::new(env!("CARGO_BIN_EXE_xyn-render"))
            .arg(&fixture.plan)
            .arg(&a.output)
            .args(["--format", "32"])
            .spawn()
            .unwrap()
    };
    let mut first = spawn(&a);
    let mut second = spawn(&b);
    let first_status = first.wait().unwrap();
    let second_status = second.wait().unwrap();
    assert!(first_status.success() && second_status.success());
    let info = decode_file(&a.output, |_, _| Ok(())).unwrap();
    assert!(matches!(info.frames, 48_001 | 42_005));
    assert_eq!(a.report()["lengthFrames"].as_u64(), Some(info.frames));
}

#[test]
fn output_and_report_cannot_overwrite_inputs() {
    let mut fixture = Fixture::new(480, 0.125);
    fixture.output = fixture.source.clone();
    let source = fs::read(&fixture.source).unwrap();
    fails(fixture.command(&[]), "collides");
    assert_eq!(fs::read(&fixture.source).unwrap(), source);

    fixture.output = fixture.plan.parent().unwrap().join("out.wav");
    let plan = fixture.report_path();
    fs::rename(&fixture.plan, &plan).unwrap();
    fixture.plan = plan;
    let bytes = fs::read(&fixture.plan).unwrap();
    fails(fixture.command(&[]), "collides");
    assert_eq!(fs::read(&fixture.plan).unwrap(), bytes);
    assert_eq!(fs::read(&fixture.source).unwrap(), source);
}

#[test]
fn a_folder_output_leaves_the_report_and_plan_untouched() {
    let mut fixture = Fixture::new(480, 0.125);
    ok(fixture.command(&[]));
    let report = fs::read(fixture.report_path()).unwrap();
    fs::remove_file(&fixture.output).unwrap();
    fs::create_dir(&fixture.output).unwrap();
    fails(fixture.command(&[]), "path conflict");
    assert_eq!(fs::read(fixture.report_path()).unwrap(), report);

    // A directory-form output whose report path would be the plan.
    let folder = fixture.plan.parent().unwrap().to_owned();
    let plan = folder.join(".json");
    fs::rename(&fixture.plan, &plan).unwrap();
    fixture.plan = plan;
    let bytes = fs::read(&fixture.plan).unwrap();
    fixture.output = PathBuf::from(format!("{}/", folder.display()));
    fails(fixture.command(&[]), "collides");
    assert_eq!(fs::read(&fixture.plan).unwrap(), bytes);
}

#[test]
fn master_id_defaults_but_track_ids_are_required() {
    let fixture = Fixture::new(480, 0.125);
    let mut doc = fixture.document();
    doc["master"] = json!({"gain":0.5});
    fixture.set_document(doc.clone());
    ok(fixture.command(&["--format", "32"]));
    assert_eq!(fixture.report()["samplePeak"], 0.0625);
    doc["tracks"][0].as_object_mut().unwrap().remove("id");
    fixture.set_document(doc);
    fails(fixture.command(&[]), "track requires an id");
}

#[test]
fn rejected_render_keeps_the_last_good_pair() {
    let fixture = Fixture::new(480, 0.125);
    ok(fixture.command(&[]));
    let wav = fs::read(&fixture.output).unwrap();
    let report = fs::read(fixture.report_path()).unwrap();
    let mut clipped = fixture.document();
    clipped["tracks"][0]["gain"] = json!(16.0);
    fixture.set_document(clipped);
    let rejected = fixture.output.with_extension("wav.rejected.json");
    fails(fixture.command(&[]), "out.wav.rejected.json");
    assert_eq!(fs::read(&fixture.output).unwrap(), wav);
    assert_eq!(fs::read(fixture.report_path()).unwrap(), report);
    let rejected_report: Value = serde_json::from_slice(&fs::read(&rejected).unwrap()).unwrap();
    assert_eq!(rejected_report["clipped"], true);
    fixture.set_document(fixture.document());
    ok(fixture.command(&[]));
    assert!(!rejected.exists());
}

#[test]
fn rejected_report_destination_cannot_overwrite_plan() {
    let mut fixture = Fixture::new(480, 0.125);
    fixture.output = fixture.plan.parent().unwrap().join("out.wav");
    let plan = fixture.output.with_extension("wav.rejected.json");
    fs::rename(&fixture.plan, &plan).unwrap();
    fixture.plan = plan;
    let bytes = fs::read(&fixture.plan).unwrap();
    fails(fixture.command(&[]), "collides");
    assert_eq!(fs::read(&fixture.plan).unwrap(), bytes);
}

#[test]
fn rejection_preserves_unrelated_file_at_rejected_report_path() {
    let fixture = Fixture::new(480, 1.5);
    let rejected = fixture.output.with_extension("wav.rejected.json");
    let unrelated = br#"{"schemaVersion":1,"lengthFrames":3000}"#;
    fs::write(&rejected, unrelated).unwrap();

    let output = fixture.command(&[]);
    assert_eq!(fs::read(&rejected).unwrap(), unrelated);
    fails(output, "path conflict");
    assert!(!fixture.output.exists());
    assert!(!fixture.report_path().exists());
}

#[test]
fn clean_render_preserves_unrelated_large_file_at_rejected_report_path() {
    let fixture = Fixture::new(480, 0.125);
    let rejected = fixture.output.with_extension("wav.rejected.json");
    let mut unrelated =
        br#"{"kind":"xyn-render.rejected","schemaVersion":1,"clipped":true}"#.to_vec();
    // The prefix parses as a report. Ownership requires the whole file to
    // fit the read limit rather than a successful parse of a prefix.
    unrelated.resize(8192, b' ');
    fs::write(&rejected, &unrelated).unwrap();

    ok(fixture.command(&[]));
    assert!(fixture.output.is_file());
    assert_eq!(fs::read(&rejected).unwrap(), unrelated);
}

#[test]
fn an_owned_rejected_report_is_replaced_then_removed() {
    let fixture = Fixture::new(480, 1.5);
    let rejected = fixture.output.with_extension("wav.rejected.json");
    fails(fixture.command(&[]), "out.wav.rejected.json");
    let read = || serde_json::from_slice::<Value>(&fs::read(&rejected).unwrap()).unwrap();
    let first = read();
    assert_eq!(first["kind"], "xyn-render.rejected");
    assert_eq!(first["schemaVersion"], 1);

    let mut doc = fixture.document();
    doc["tracks"][0]["gain"] = json!(2.0);
    fixture.set_document(doc.clone());
    fails(fixture.command(&[]), "out.wav.rejected.json");
    let second = read();
    assert_eq!(second["kind"], "xyn-render.rejected");
    assert!(second["samplePeak"].as_f64().unwrap() > first["samplePeak"].as_f64().unwrap());

    doc["tracks"][0]["gain"] = json!(0.1);
    fixture.set_document(doc);
    ok(fixture.command(&[]));
    assert!(!rejected.exists());
    assert!(fixture.report().get("kind").is_none());
}

#[test]
fn a_symlink_to_an_owned_rejection_is_preserved() {
    let fixture = Fixture::new(480, 0.125);
    let target = fixture.temp.path().join("other.json");
    let bytes = br#"{"kind":"xyn-render.rejected","schemaVersion":1,"clipped":true}"#;
    fs::write(&target, bytes).unwrap();
    let rejected = fixture.output.with_extension("wav.rejected.json");
    symlink(&target, &rejected).unwrap();
    ok(fixture.command(&[]));
    assert_eq!(fs::read_link(rejected).unwrap(), target);
    assert_eq!(fs::read(target).unwrap(), bytes);
}

fn generate_kick(fixture: &Fixture, rate: u32) -> String {
    let kick: Vec<_> = (0..256)
        .map(|i| 0.25 * (-(i as f32) / 24.0).exp() * (i as f32 * 0.13).cos())
        .collect();
    export_wav(
        &fixture.source,
        WavOptions::new(rate, 1, WavEncoding::Float32),
        |writer| writer.write(&kick),
    )
    .unwrap();
    hash_file(&fixture.source).unwrap().to_string()
}

fn render_pcm(path: &Path) -> Vec<f32> {
    let mut samples = Vec::new();
    decode_file(path, |_, block| {
        samples.extend_from_slice(block);
        Ok(())
    })
    .unwrap();
    samples
}

#[test]
fn renders_four_sampler_steps_at_exact_tempo_mapped_frames_in_every_tested_block() {
    let fixture = Fixture::new(256, 0.1);
    let hash = generate_kick(&fixture, 24_000);
    let events: Vec<_> = [0, 240, 480, 960]
        .into_iter()
        .map(|tick| json!({"tick":tick, "kind":"noteOn", "channel":0, "key":60, "velocity":127}))
        .collect();
    let mut document = json!({
        "schemaVersion":1, "sampleRate":RATE, "lengthFrames":23_000, "blockSize":1,
        "tempoMap":[
            {"tick":0,"microsPerQuarter":500000,"numerator":4,"denominator":4},
            {"tick":480,"microsPerQuarter":400000,"numerator":4,"denominator":4}
        ],
        "sources":{"kick":{"path":"source.wav","sha256":hash}},
        "tracks":[{"id":"drum","kind":"instrument","instrument":{
            "zones":[{"source":"kick","rootKey":60,"keyRange":[60,60],"trim":[0,256]}],
            "events":events
        }}]
    });
    fixture.set_document(document.clone());
    ok(fixture.command(&["--format", "32"]));
    let frames = render_pcm(&fixture.output);
    let starts: Vec<_> = frames
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(i, frame)| {
            (frame[0] != 0.0 && (i == 0 || frames[2 * (i - 1)] == 0.0)).then_some(i)
        })
        .collect();
    assert_eq!(starts, [0, 6_000, 12_000, 21_600]);
    let expected = fs::read(&fixture.output).unwrap();
    for block in [2, 31, 128, 1024, 4093, 8192] {
        document["blockSize"] = json!(block);
        fixture.set_document(document.clone());
        ok(fixture.command(&["--format", "32"]));
        assert_eq!(
            fs::read(&fixture.output).unwrap(),
            expected,
            "block {block}"
        );
    }
}

#[test]
fn sampler_insert_latency_compensates_an_ordinary_audio_track() {
    let fixture = Fixture::new(256, 0.1);
    let hash = generate_kick(&fixture, RATE);
    fixture.set_document(json!({
        "schemaVersion":1, "sampleRate":RATE, "lengthFrames":384,
        "sources":{"kick":{"path":"source.wav","sha256":hash}},
        "tracks":[
            {"id":"audio","pan":-1,"clips":[{"source":"kick","timelineStart":0,"length":256}]},
            {"id":"instrument","kind":"instrument","pan":1,
             "inserts":[{"kind":"delay","samples":37}],
             "instrument":{
                "zones":[{"source":"kick"}],
                "events":[{"kind":"noteOn","tick":0,"channel":0,"key":60,"velocity":127}]
             }}
        ]
    }));
    ok(fixture.command(&["--format", "32"]));
    let output = render_pcm(&fixture.output);
    assert!(output[..74].iter().all(|&sample| sample == 0.0));
    assert!(output[74] > 0.0 && output[75] > 0.0);
}

#[test]
fn old_v1_plan_still_renders_the_same_float_samples() {
    let fixture = Fixture::new(593, 0.125);
    ok(fixture.command(&["--format", "32"]));
    assert_eq!(render_pcm(&fixture.output), fixture.pcm);
}

#[test]
fn loop_region_matches_full_float_render_and_reports_its_tail() {
    let fixture = Fixture::new(3100, 0.25);
    ok(fixture.command(&["--format", "32"]));
    let full = render_pcm(&fixture.output);
    ok(fixture.command(&["--format", "32", "--range", "312:2365"]));
    assert_eq!(render_pcm(&fixture.output), full[624..4730]);
    assert_eq!(fixture.report()["tailFrames"], 0);

    ok(fixture.command(&[
        "--format",
        "32",
        "--range",
        "312:2365",
        "--tail",
        "until-silent",
        "--tail-hold-frames",
        "7",
        "--tail-max-frames",
        "12",
    ]));
    let with_tail = render_pcm(&fixture.output);
    assert_eq!(&with_tail[..4106], &full[624..4730]);
    assert_eq!(&with_tail[4106..], &[0.0; 14]);
    assert_eq!(fixture.report()["tailFrames"], 7);
    assert_eq!(fixture.report()["lengthFrames"], 2060);
}

fn stem_fixture() -> Fixture {
    let fixture = Fixture::new(256, 0.1);
    let hash = generate_kick(&fixture, RATE);
    fixture.set_document(json!({
        "schemaVersion":1, "sampleRate":RATE, "lengthFrames":384, "blockSize":31,
        "sources":{"kick":{"path":"source.wav","sha256":hash}},
        "tracks":[
            {"id":"a","kind":"bus","pan":0.25,"gain":0.5,
             "clips":[{"source":"kick","timelineStart":0,"length":256}]},
            {"id":"bus/b","kind":"bus","gain":0.7,"inserts":[{"kind":"delay","samples":13}],
             "clips":[{"source":"kick","timelineStart":0,"length":256}]}
        ],
        "master":{"gain":0.75,"pan":-0.2,"inserts":[{"kind":"delay","samples":7},{"kind":"gain","gain":0.8}]}
    }));
    fixture
}

fn directory_bytes(path: &Path) -> std::collections::BTreeMap<std::ffi::OsString, Vec<u8>> {
    fs::read_dir(path)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (entry.file_name(), fs::read(entry.path()).unwrap())
        })
        .collect()
}

#[test]
fn aligned_post_fader_stems_sum_to_the_mix_with_master_processing() {
    let mut fixture = stem_fixture();
    ok(fixture.command(&["--format", "32"]));
    let standalone = fs::read(&fixture.output).unwrap();
    fixture.output = fixture.temp.path().join("bundle");
    ok(fixture.command(&["--format", "32", "--stems", "a,bus/b"]));

    let mix = fixture.output.join("mix.wav");
    assert_eq!(fs::read(&mix).unwrap(), standalone);
    let outputs = ["mix.wav", "a.wav", "bus%2Fb.wav"].map(|name| {
        let pcm = render_pcm(&fixture.output.join(name));
        assert_eq!(pcm.len(), 768);
        let first = pcm
            .as_chunks::<2>()
            .0
            .iter()
            .position(|frame| *frame != [0.0; 2]);
        assert_eq!(first, Some(20));
        let report: Value =
            serde_json::from_slice(&fs::read(fixture.output.join(format!("{name}.json"))).unwrap())
                .unwrap();
        assert_eq!(report["lengthFrames"], 384);
        assert_eq!(
            report["ownership"]["wavSha256"],
            hash_file(fixture.output.join(name)).unwrap().to_string()
        );
        pcm
    });
    assert!(
        outputs[0]
            .iter()
            .zip(&outputs[1])
            .zip(&outputs[2])
            .all(|((&mix, &a), &b)| (mix - (a + b)).abs() <= 1e-6)
    );
    let before = directory_bytes(&fixture.output);
    ok(fixture.command(&["--format", "32", "--stems", "a,bus/b"]));
    assert_eq!(directory_bytes(&fixture.output), before);

    let mut plan: Value = serde_json::from_slice(&fs::read(&fixture.plan).unwrap()).unwrap();
    plan["tracks"][1]["id"] = json!("bus/b,aux");
    fixture.set_document(plan);
    ok(fixture.command(&["--format", "32", "--stems", "a", "--stem", "bus/b,aux"]));
    assert_eq!(
        render_pcm(&fixture.output.join("bus%2Fb%2Caux.wav")),
        outputs[2]
    );
    assert!(!fixture.output.join("bus%2Fb.wav").exists());
}

#[test]
fn any_unrelated_bundle_file_or_tampered_wav_refuses_the_whole_export() {
    let mut fixture = stem_fixture();
    fixture.output = fixture.temp.path().join("bundle");
    ok(fixture.command(&["--format", "32", "--stems", "a,bus/b"]));
    let unrelated = fixture.output.join("notes.txt");
    fs::write(&unrelated, b"unrelated notes").unwrap();
    let before = directory_bytes(&fixture.output);
    fails(
        fixture.command(&["--format", "32", "--stems", "a,bus/b"]),
        "path conflict",
    );
    assert_eq!(directory_bytes(&fixture.output), before);
    fs::remove_file(unrelated).unwrap();

    fs::write(fixture.output.join("a.wav"), b"unrelated replacement").unwrap();
    let before = directory_bytes(&fixture.output);
    fails(
        fixture.command(&["--format", "32", "--stems", "a,bus/b"]),
        "path conflict",
    );
    assert_eq!(directory_bytes(&fixture.output), before);
}

#[test]
fn a_bundle_name_that_contains_an_input_or_collides_with_mix_is_refused() {
    let mut fixture = stem_fixture();
    fixture.output = fixture.plan.parent().unwrap().to_path_buf();
    let before = directory_bytes(&fixture.output);
    fails(
        fixture.command(&["--stems", "a"]),
        "collides with a render input",
    );
    assert_eq!(directory_bytes(&fixture.output), before);
    fixture.output = fixture.temp.path().join("bundle");
    let mut plan: Value = serde_json::from_slice(&fs::read(&fixture.plan).unwrap()).unwrap();
    plan["tracks"][0]["id"] = json!("mix");
    fixture.set_document(plan);
    fails(
        fixture.command(&["--stems", "mix"]),
        "stem filename path conflict",
    );
    assert!(!fixture.output.exists());
}

#[test]
fn clipping_a_stem_after_rendering_the_mix_preserves_the_prior_bundle() {
    let mut fixture = stem_fixture();
    fixture.output = fixture.temp.path().join("bundle");
    ok(fixture.command(&["--format", "32", "--stems", "a,bus/b"]));
    let before = directory_bytes(&fixture.output);
    let mut plan: Value = serde_json::from_slice(&fs::read(&fixture.plan).unwrap()).unwrap();
    plan["tracks"][0]["pan"] = Value::Null;
    plan["tracks"][0]["gain"] = json!(8.0);
    plan["tracks"][1]["gain"] = json!(8.0);
    plan["tracks"][0]["inserts"] = json!([{"kind":"polarity"}]);
    fixture.set_document(plan);
    fails(
        fixture.command(&["--format", "32", "--stems", "a,bus/b"]),
        "render clipped in a.wav",
    );
    assert_eq!(directory_bytes(&fixture.output), before);
}

#[test]
fn unrelated_single_output_is_preserved_without_creating_a_report() {
    let fixture = Fixture::new(1000, 0.125);
    fs::write(&fixture.output, b"earlier work from another application").unwrap();
    fails(fixture.command(&[]), "path conflict");
    assert_eq!(
        fs::read(&fixture.output).unwrap(),
        b"earlier work from another application"
    );
    assert!(!fixture.report_path().exists());
}

#[test]
fn instrument_fades_automation_and_pre_fader_sends_use_the_render_graph() {
    let fixture = Fixture::new(256, 0.125);
    export_wav(
        &fixture.source,
        WavOptions::new(RATE, 1, WavEncoding::Float32),
        |wav| wav.write(&[0.25; 256]),
    )
    .unwrap();
    let mut plan = json!({
        "schemaVersion":1, "sampleRate":RATE, "lengthFrames":128,
        "sources":{"sample":{"path":"source.wav","sha256":hash_file(&fixture.source).unwrap().to_string()}},
        "tracks":[
            {"id":"instrument","kind":"instrument","pan":-1,
             "gainAutomation":[{"frame":0,"value":0.25},{"frame":64,"value":0.5}],
             "sends":[{"target":"bus","tap":"preFader","gain":0.5}],
             "instrument":{
                "zones":[{"source":"sample"}],
                "events":[{"kind":"noteOn","tick":0,"channel":0,"key":60,"velocity":127}],
                "fadeIn":{"frames":3,"curve":"linear"},
                "fadeOut":{"frames":2,"curve":"linear"}
             }},
            {"id":"bus","kind":"bus","pan":1}
        ]
    });
    fixture.set_document(plan.clone());
    ok(fixture.command(&["--format", "32"]));
    let samples = render_pcm(&fixture.output);
    let (frames, _) = samples.as_chunks::<2>();
    assert_eq!(frames[0], [0.0; 2]);
    assert!((frames[1][1] - 0.25 * (2.0 / 48.0) * 0.5 * 0.5).abs() < 1e-7);
    assert!(frames[1][0] > 0.0 && frames[1][0] < frames[1][1]);
    assert_eq!(frames[64], [0.125; 2]);
    assert_eq!(frames[126], [0.125; 2]);
    assert_eq!(frames[127], [0.0; 2]);

    let original = fs::read(&fixture.output).unwrap();
    plan["tracks"][0]["instrument"]["events"][0]["channel"] = json!(16);
    fixture.set_document(plan);
    fails(fixture.command(&["--format", "32"]), "invalid MIDI channel");
    assert_eq!(fs::read(&fixture.output).unwrap(), original);
}

#[test]
fn a_sampler_fade_out_ends_on_the_last_frame_despite_compensated_latency() {
    let fixture = Fixture::new(256, 0.125);
    export_wav(
        &fixture.source,
        WavOptions::new(RATE, 1, WavEncoding::Float32),
        |wav| wav.write(&[0.25; 256]),
    )
    .unwrap();
    let mut plan = json!({
        "schemaVersion":1, "sampleRate":RATE, "lengthFrames":128,
        "sources":{"sample":{"path":"source.wav","sha256":hash_file(&fixture.source).unwrap().to_string()}},
        "tracks":[
            {"id":"instrument","kind":"instrument",
             "inserts":[{"kind":"delay","samples":32}],
             "instrument":{
                "zones":[{"source":"sample"}],
                "events":[{"kind":"noteOn","tick":0,"channel":0,"key":60,"velocity":127}],
                "fadeOut":{"frames":16,"curve":"linear"}
             }}
        ]
    });
    fixture.set_document(plan.clone());
    ok(fixture.command(&["--format", "32"]));
    let samples = render_pcm(&fixture.output);
    let (frames, _) = samples.as_chunks::<2>();
    assert_eq!(frames.len(), 128);
    assert_eq!(frames[31], [0.0; 2]);
    let sustained = frames[100];
    assert!(sustained[0] > 0.0);
    assert_eq!(frames[111], sustained);
    assert!(frames[120][0] > 0.0 && frames[120][0] < sustained[0]);
    assert_eq!(frames[127], [0.0; 2]);

    // A fade longer than the audible span is refused.
    plan["tracks"][0]["instrument"]["fadeOut"]["frames"] = json!(97);
    fixture.set_document(plan);
    fails(fixture.command(&["--format", "32"]), "fit the programme");
}

#[test]
fn stem_replacement_refuses_a_separate_export_saved_inside_the_bundle() {
    let mut fixture = stem_fixture();
    let bundle = fixture.temp.path().join("bundle");
    fixture.output = bundle.clone();
    ok(fixture.command(&["--format", "32", "--stems", "a,bus/b"]));
    fixture.output = bundle.join("reference.wav");
    ok(fixture.command(&["--format", "32"]));
    let before = directory_bytes(&bundle);
    assert!(before.contains_key(std::ffi::OsStr::new("reference.wav.json")));

    fixture.output = bundle.clone();
    fails(
        fixture.command(&["--format", "32", "--stems", "a,bus/b"]),
        "path conflict",
    );
    assert_eq!(directory_bytes(&bundle), before);
    let member: Value =
        serde_json::from_slice(&fs::read(bundle.join("a.wav.json")).unwrap()).unwrap();
    assert_eq!(member["ownership"]["kind"], "xyn-render.stem");
}

#[test]
fn a_bundle_from_before_stem_markers_is_kept_and_named() {
    let mut fixture = stem_fixture();
    fixture.output = fixture.temp.path().join("bundle");
    ok(fixture.command(&["--format", "32", "--stems", "a,bus/b"]));
    for entry in fs::read_dir(&fixture.output).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let mut report: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            report["ownership"]["kind"] = json!("xyn-render.output");
            fs::write(&path, serde_json::to_vec(&report).unwrap()).unwrap();
        }
    }
    let before = directory_bytes(&fixture.output);
    fails(
        fixture.command(&["--format", "32", "--stems", "a,bus/b"]),
        "export the stems to a new directory",
    );
    assert_eq!(directory_bytes(&fixture.output), before);
}

/// Rewrite the destination as a run killed between the report and WAV
/// renames leaves it: a new report beside the WAV it replaces.
fn interrupt_after_report_rename(fixture: &Fixture, previous: Option<String>) {
    let mut report = fixture.report();
    report["lengthFrames"] = json!(1);
    report["ownership"]["wavSha256"] = json!("0".repeat(64));
    match previous {
        Some(hash) => report["ownership"]["previousWavSha256"] = json!(hash),
        None => {
            report["ownership"]
                .as_object_mut()
                .unwrap()
                .remove("previousWavSha256");
            fs::remove_file(&fixture.output).unwrap();
        }
    }
    fs::write(fixture.report_path(), serde_json::to_vec(&report).unwrap()).unwrap();
}

#[test]
fn a_restored_earlier_wav_is_not_replaced_after_a_completed_export() {
    let fixture = Fixture::new(480, 0.125);
    ok(fixture.command(&[]));
    let first = fs::read(&fixture.output).unwrap();
    let mut quieter = fixture.document();
    quieter["tracks"][0]["gain"] = json!(0.5);
    fixture.set_document(quieter);
    ok(fixture.command(&[]));
    assert!(
        fixture.report()["ownership"]
            .get("previousWavSha256")
            .is_none()
    );
    fs::write(&fixture.output, &first).unwrap();
    fails(fixture.command(&[]), "path conflict");
    assert_eq!(fs::read(&fixture.output).unwrap(), first);
}

#[test]
fn a_rerun_finishes_a_publication_interrupted_between_renames() {
    let fixture = Fixture::new(480, 0.125);
    ok(fixture.command(&[]));
    let old = hash_file(&fixture.output).unwrap().to_string();
    interrupt_after_report_rename(&fixture, Some(old));
    ok(fixture.command(&[]));
    let report = fixture.report();
    assert_eq!(report["lengthFrames"], 480);
    assert_eq!(
        report["ownership"]["wavSha256"],
        hash_file(&fixture.output).unwrap().to_string()
    );

    // A first export interrupted the same way leaves only its report.
    interrupt_after_report_rename(&fixture, None);
    ok(fixture.command(&[]));
    assert_eq!(fixture.report()["lengthFrames"], 480);
    assert!(fixture.output.is_file());

    // A report that names neither the WAV nor what it replaced still guards it.
    let mut report = fixture.report();
    report["ownership"]["previousWavSha256"] = json!("1".repeat(64));
    fs::write(fixture.report_path(), serde_json::to_vec(&report).unwrap()).unwrap();
    fs::write(&fixture.output, b"edited elsewhere").unwrap();
    fails(fixture.command(&[]), "path conflict");
    assert_eq!(fs::read(&fixture.output).unwrap(), b"edited elsewhere");
}

#[test]
fn a_clipping_render_reports_beside_an_unmarked_legacy_pair() {
    let fixture = Fixture::new(480, 0.125);
    fs::write(&fixture.output, b"legacy wav").unwrap();
    fs::write(fixture.report_path(), b"{\"legacy\":true}").unwrap();
    let mut clipped = fixture.document();
    clipped["tracks"][0]["gain"] = json!(16.0);
    fixture.set_document(clipped);
    fails(fixture.command(&[]), "render clipped");
    let rejected = fixture.output.with_extension("wav.rejected.json");
    let report: Value = serde_json::from_slice(&fs::read(&rejected).unwrap()).unwrap();
    assert_eq!(report["clipped"], true);
    assert_eq!(fs::read(&fixture.output).unwrap(), b"legacy wav");
    assert_eq!(
        fs::read(fixture.report_path()).unwrap(),
        b"{\"legacy\":true}"
    );
}

#[test]
fn renders_a_plan_named_compare_and_keeps_compare_help() {
    let fixture = Fixture::new(128, 0.25);
    let root = fixture.plan.parent().unwrap();
    fs::copy(&fixture.plan, root.join("compare")).unwrap();
    let command = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_xyn-render"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap()
    };
    for args in [
        &["compare", "out.wav"][..],
        &["compare", "float.wav", "--format", "32"],
    ] {
        let output = command(args);
        assert!(output.status.success(), "{:?}", output);
        assert!(root.join(args[1]).is_file());
    }
    let help = command(&["compare", "--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("REFERENCE CANDIDATE"));
}
