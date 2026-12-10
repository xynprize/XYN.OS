use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use xyn_plugin_lab::{
    BuildRecord, Error, Format, Limits, Metadata, Registration, Registry, WarningReason,
};

const INFO: &[u8] = include_bytes!("fixtures/moduleinfo.json");
const UID: &str = "00112233445566778899AABBCCDDEEFF";

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "xyn-lab-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn bundle(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        let contents = path.join("Contents");
        let architecture = contents.join("x86_64-linux");
        fs::create_dir_all(&architecture).unwrap();
        fs::write(contents.join("moduleinfo.json"), INFO).unwrap();
        fs::write(architecture.join("module.so"), "fake module").unwrap();
        path
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn new_registry() -> Registry {
    Registry::new(Limits {
        settle_ticks: 10,
        ..Limits::default()
    })
}

fn register(registry: &mut Registry, path: &Path, tick: u64) -> Arc<BuildRecord> {
    let metadata = Metadata {
        source_commit: Some("b4f95bf".into()),
        dependencies: vec!["a-test-dependency".into()],
    };
    assert!(matches!(
        registry.register(path, Format::Vst3, &metadata, tick),
        Ok(Registration::Pending)
    ));
    let Registration::Registered(record) = registry
        .register(path, Format::Vst3, &metadata, tick + 10)
        .unwrap()
    else {
        panic!("not registered");
    };
    record
}

#[test]
fn builds_are_immutable_and_resources_distinguish_duplicate_vendor_claims() {
    let dir = Dir::new();
    let path = dir.bundle("First.vst3");
    let twin = dir.bundle("Second.vst3");
    let mut registry = new_registry();
    let first = register(&mut registry, &path, 1);
    assert_eq!(first.class_uids, [UID]);
    assert_eq!(first.vendor_version, "1.2.3");
    assert_eq!(first.registered_at, 11);
    assert_eq!(first.dependencies, ["a-test-dependency", "fixture-runtime"]);
    let Registration::Existing(existing) = registry
        .register(&twin, Format::Vst3, &Metadata::default(), 12)
        .unwrap()
    else {
        panic!("duplicate content registered twice");
    };
    assert!(Arc::ptr_eq(&first, &existing));
    fs::create_dir(twin.join("Contents/Resources")).unwrap();
    fs::write(
        twin.join("Contents/Resources/resource.txt"),
        "different resource only",
    )
    .unwrap();
    let second = register(&mut registry, &twin, 20);
    assert_ne!(first.hash, second.hash);
    assert_eq!(registry.by_hash(&first.hash), Some(&first));
    assert_eq!(registry.previous_build(UID, &second.hash), Some(&first));
    assert_eq!(
        registry
            .by_uid(UID)
            .map(|build| build.hash)
            .collect::<Vec<_>>(),
        [second.hash, first.hash]
    );
    let groups: Vec<_> = registry.duplicate_groups().collect();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].class_uid, UID);
    assert_eq!(groups[0].vendor_version, "1.2.3");
    assert!(groups[0].builds.contains(&first.hash) && groups[0].builds.contains(&second.hash));
    let scanner =
        xyn_plugin_scan::discovery::discover(&[twin], Limits::default().inspection).unwrap();
    assert_eq!(scanner[0].hash, second.hash);
}

#[test]
fn incomplete_bundle_and_changes_restart_settle_window() {
    let dir = Dir::new();
    let path = dir.bundle("Staged.vst3");
    let manifest = path.join("Contents/moduleinfo.json");
    let mut registry = new_registry();
    fs::write(&manifest, b"{").unwrap();
    let observation = |registry: &mut Registry, tick| {
        registry
            .register(&path, Format::Vst3, &Metadata::default(), tick)
            .unwrap()
    };
    assert!(matches!(
        observation(&mut registry, 0),
        Registration::Pending
    ));
    assert!(matches!(
        observation(&mut registry, 50),
        Registration::Pending
    ));
    fs::write(manifest, INFO).unwrap();
    assert!(matches!(
        observation(&mut registry, 51),
        Registration::Pending
    ));
    fs::write(
        path.join("Contents/x86_64-linux/module.so"),
        "updated module",
    )
    .unwrap();
    assert!(matches!(
        observation(&mut registry, 100),
        Registration::Pending
    ));
    assert!(matches!(
        observation(&mut registry, 109),
        Registration::Pending
    ));
    assert!(matches!(
        observation(&mut registry, 110),
        Registration::Registered(_)
    ));
}

#[test]
fn renamed_drop_is_seen_once_and_unsafe_paths_or_formats_are_refused() {
    let stage = Dir::new();
    let drop = Dir::new();
    let path = stage.bundle("Gain.vst3");
    let name = drop.0.join("Gain.vst3");
    let mut registry = new_registry();
    assert!(registry.poll_drop(&drop.0, 0).unwrap().is_empty());
    fs::rename(&path, &name).unwrap();
    assert!(matches!(
        registry.poll_drop(&drop.0, 1).unwrap()[0].1,
        Ok(Registration::Pending)
    ));
    assert!(matches!(
        registry.poll_drop(&drop.0, 11).unwrap()[0].1,
        Ok(Registration::Registered(_))
    ));
    assert!(matches!(
        registry.poll_drop(&drop.0, 12).unwrap()[0].1,
        Ok(Registration::Existing(_))
    ));

    let alias = stage.0.join("Alias.vst3");
    symlink(&name, &alias).unwrap();
    let start =
        |path: &Path, format| new_registry().register(path, format, &Metadata::default(), 12);
    assert!(matches!(
        start(&alias, Format::Vst3),
        Err(Error::Inspection(_))
    ));
    assert!(matches!(
        start(
            &drop
                .0
                .join("..")
                .join(drop.0.file_name().unwrap())
                .join("Gain.vst3"),
            Format::Vst3
        ),
        Err(Error::Inspection(_))
    ));
    symlink("/dev/null", name.join("Contents/escape")).unwrap();
    assert!(matches!(
        start(&name, Format::Vst3),
        Err(Error::Inspection(_))
    ));
    for format in [Format::Clap, Format::Lv2] {
        assert!(matches!(start(&name,format),Err(Error::UnsupportedFormat(f)) if f==format));
    }
}

#[test]
fn store_restores_records_and_preserves_bad_files_without_following_symlinks() {
    let bundle = Dir::new();
    let store = Dir::new();
    let mut registry = new_registry();
    let build = register(&mut registry, &bundle.bundle("Test.vst3"), 10);
    registry.save(&store.0).unwrap();
    let loaded = Registry::load(&store.0, Limits::default()).unwrap();
    assert!(loaded.warning.is_none());
    assert_eq!(loaded.registry.by_hash(&build.hash), Some(&build));
    let active = store.0.join("lab-builds.json");
    for (bad, reason) in [
        ("{", WarningReason::Malformed),
        (r#"{"version":5,"builds":[]}"#, WarningReason::Version(5)),
    ] {
        fs::write(&active, bad).unwrap();
        let loaded = Registry::load(&store.0, Limits::default()).unwrap();
        assert!(loaded.registry.by_hash(&build.hash).is_none());
        let warning = loaded.warning.unwrap();
        assert_eq!(warning.reason, reason);
        assert_eq!(
            fs::read_to_string(store.0.join(warning.preserved_name)).unwrap(),
            bad
        );
        assert!(!active.exists());
    }
    let outside = bundle.0.join("outside.json");
    fs::write(&outside, "protected").unwrap();
    symlink(&outside, &active).unwrap();
    assert!(Registry::load(&store.0, Limits::default()).is_err());
    assert!(registry.save(&store.0).is_err());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "protected");
}

mod comparisons {
    use super::*;
    use xyn_plugin_lab::session::{
        self, Boundary, Config, Decision, Deferral, Difference, Fixture, LevelMatch, Operation,
        ParameterSpec, ParameterValue, Schema, Session, Side, State, StateTransfer, SwapRequest,
        Transport,
    };

    fn comparison(dir: &Dir) -> (Registry, Config, PathBuf) {
        let first = dir.bundle("a.vst3");
        let next = dir.bundle("b.vst3");
        fs::write(
            next.join("Contents/x86_64-linux/module.so"),
            "another fake module",
        )
        .unwrap();
        let workspace = dir.0.join("test");
        let production = dir.0.join("production");
        fs::create_dir(&workspace).unwrap();
        fs::create_dir(&production).unwrap();
        let mut registry = new_registry();
        let a = register(&mut registry, &first, 0).hash;
        let b = register(&mut registry, &next, 11).hash;
        (
            registry,
            Config {
                session_id: "Compare gain".into(),
                workspace,
                fixtures: vec![Fixture {
                    id: "impulse".into(),
                    hash: [7; 32],
                }],
                a,
                b,
            },
            production,
        )
    }

    fn schema() -> Schema {
        Schema::from([(
            "gain".into(),
            ParameterSpec::Float {
                min: 0.0,
                max: 1.0,
                default: 0.5,
            },
        )])
    }

    #[test]
    fn stopped_and_bar_boundary_swaps_require_fresh_workers_and_recheck_transport() {
        let dir = Dir::new();
        let (registry, config, production) = comparison(&dir);
        let (a, b) = (config.a, config.b);
        let mut session = Session::new(config, &production, &registry, 40).unwrap();
        let schema = schema();
        let values = State::from([("gain".into(), ParameterValue::Float(0.8))]);
        let request = SwapRequest {
            from: Side::A,
            loaded: &schema,
            destination: &schema,
            values: &values,
            confirm_carry: true,
            level_match: LevelMatch::default(),
        };
        assert_eq!(
            session.request(Transport::Recording, &request, 41).unwrap(),
            Decision::Deferred(Deferral::Recording)
        );
        assert_eq!(
            session
                .request(
                    Transport::Playing {
                        bar: 6,
                        at_boundary: false
                    },
                    &request,
                    42
                )
                .unwrap(),
            Decision::Deferred(Deferral::NextBar(7))
        );
        let boundary = Transport::Playing {
            bar: 7,
            at_boundary: true,
        };
        let Decision::Ready(at_bar) = session.request(boundary, &request, 43).unwrap() else {
            panic!("bar must be safe");
        };
        assert_eq!(at_bar.boundary, Boundary::Bar(7));
        assert!(at_bar.valid_at(boundary));
        assert!(!at_bar.valid_at(Transport::Recording));
        assert!(!at_bar.valid_at(Transport::Playing {
            bar: 8,
            at_boundary: true
        }));
        let Decision::Ready(plan) = session.request(Transport::Stopped, &request, 44).unwrap()
        else {
            panic!("stopped");
        };
        assert!(plan.valid_at(Transport::Stopped));
        assert_eq!(
            plan.operations,
            [
                Operation::Unload { build: a },
                Operation::LoadFreshWorker {
                    build: b,
                    parameters: values.clone()
                }
            ]
        );
        assert_eq!(plan.transfer, StateTransfer::Carried);
        assert!(plan.differences.is_empty());
        assert!(!plan.level_match.enabled);
    }

    #[test]
    fn parameter_carry_is_confirmed_and_exact_and_a_is_untouched() {
        let dir = Dir::new();
        let (registry, config, production) = comparison(&dir);
        let mut session = Session::new(config, &production, &registry, 40).unwrap();
        let mut loaded = schema();
        loaded.insert("type".into(), ParameterSpec::Toggle { default: false });
        loaded.insert(
            "removed".into(),
            ParameterSpec::Integer {
                min: 1,
                max: 4,
                default: 2,
            },
        );
        let values = State::from([
            ("gain".into(), ParameterValue::Float(0.9)),
            ("type".into(), ParameterValue::Toggle(true)),
            ("removed".into(), ParameterValue::Integer(4)),
        ]);
        let before = values.clone();
        let level = LevelMatch {
            enabled: true,
            measured_gain_db: Some(-3.0),
        };
        let no_confirm = SwapRequest {
            from: Side::A,
            loaded: &loaded,
            destination: &loaded,
            values: &values,
            confirm_carry: false,
            level_match: level,
        };
        let Decision::Ready(plan) = session
            .request(Transport::Stopped, &no_confirm, 40)
            .unwrap()
        else {
            panic!("stopped");
        };
        assert_eq!(plan.transfer, StateTransfer::Defaults);
        assert!(plan.differences.is_empty());
        assert_eq!(plan.level_match, level);
        let Operation::LoadFreshWorker { parameters, .. } = &plan.operations[1] else {
            panic!("load");
        };
        assert_eq!(parameters["gain"], ParameterValue::Float(0.5));

        let destination = Schema::from([
            (
                "gain".into(),
                ParameterSpec::Float {
                    min: 0.0,
                    max: 2.0,
                    default: 1.0,
                },
            ),
            (
                "type".into(),
                ParameterSpec::Integer {
                    min: 0,
                    max: 4,
                    default: 3,
                },
            ),
            ("new".into(), ParameterSpec::Toggle { default: false }),
        ]);
        let req = SwapRequest {
            destination: &destination,
            confirm_carry: true,
            ..no_confirm
        };
        let Decision::Ready(plan) = session.request(Transport::Stopped, &req, 41).unwrap() else {
            panic!("stopped");
        };
        assert_eq!(plan.transfer, StateTransfer::Defaults);
        assert_eq!(
            plan.differences
                .iter()
                .map(|d| (d.id.as_str(), d.reason))
                .collect::<Vec<_>>(),
            [
                ("gain", Difference::Range),
                ("new", Difference::MissingFromLoaded),
                ("removed", Difference::MissingFromDestination),
                ("type", Difference::Type),
            ]
        );
        let Operation::LoadFreshWorker { parameters, .. } = &plan.operations[1] else {
            panic!("load");
        };
        assert_eq!(
            parameters,
            &State::from([
                ("gain".into(), ParameterValue::Float(1.0)),
                ("type".into(), ParameterValue::Integer(3)),
                ("new".into(), ParameterValue::Toggle(false)),
            ])
        );
        assert_eq!(values, before);
    }

    #[test]
    fn production_alias_and_same_content_are_refused() {
        let dir = Dir::new();
        let (registry, mut config, production) = comparison(&dir);
        let alias = dir.0.join("alias");
        symlink(&production, &alias).unwrap();
        config.workspace = alias;
        assert!(matches!(
            Session::new(config, &production, &registry, 0),
            Err(session::Error::ProductionWorkspace)
        ));
        let dir = Dir::new();
        let (registry, mut config, production) = comparison(&dir);
        config.b = config.a;
        assert!(matches!(
            Session::new(config, &production, &registry, 0),
            Err(session::Error::SameBuild)
        ));
    }

    #[test]
    fn report_json_captures_fixture_hashes_and_all_decisions_in_order() {
        let dir = Dir::new();
        let (registry, config, production) = comparison(&dir);
        let (a, b) = (config.a, config.b);
        let mut session = Session::new(config, &production, &registry, 10).unwrap();
        let schema = Schema::new();
        let values = State::new();
        let request = SwapRequest {
            from: Side::A,
            loaded: &schema,
            destination: &schema,
            values: &values,
            confirm_carry: false,
            level_match: LevelMatch::default(),
        };
        session
            .request(
                Transport::Playing {
                    bar: 2,
                    at_boundary: false,
                },
                &request,
                11,
            )
            .unwrap();
        session.request(Transport::Recording, &request, 12).unwrap();
        session.request(Transport::Stopped, &request, 13).unwrap();
        let report = session.report(20).unwrap().json().unwrap();
        let actual: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(
            actual,
            serde_json::json!({
                "session_id":"Compare gain", "a":a, "b":b, "reported_at":20,
                "fixtures":[{"id":"impulse","hash":vec![7u8;32]}],
                "decisions":[
                    {"tick":11,"decision":{"Deferred":{"NextBar":3}}},
                    {"tick":12,"decision":{"Deferred":"Recording"}},
                    {"tick":13,"decision":{"Ready":{
                        "boundary":"Stopped","operations":[{"Unload":{"build":a}},
                            {"LoadFreshWorker":{"build":b,"parameters":{}}}],"transfer":"Defaults",
                        "differences":[],"level_match":{"enabled":false,"measured_gain_db":null}
                    }}}
                ]
            })
        );
    }
}

#[test]
fn validates_registered_builds_with_bounded_sandboxed_fixture() {
    use std::{process::Command, time::Duration};
    use xyn_plugin_lab::validator::{Kind, Options, Outcome, Validator};
    use xyn_plugin_scan::{Failure, Output, sandbox};

    let dir = Dir::new();
    let fake = dir.0.join("validator");
    let old = dir.0.join("old");
    let sdk = dir.0.join("sdk");
    let broken_help = dir.0.join("broken-help");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/fake_validator.rs");
    assert!(
        Command::new("rustc")
            .arg(source)
            .arg("-o")
            .arg(&fake)
            .status()
            .unwrap()
            .success()
    );
    for copy in [&old, &sdk, &broken_help] {
        fs::copy(&fake, copy).unwrap();
    }
    let executable = std::env::current_exe().unwrap();
    let launcher = executable
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("xyn-scan-sandbox");
    assert!(
        launcher.is_file(),
        "build xyn-scan-sandbox first for package-only tests"
    );
    let mut policy = sandbox::Config::system(launcher);
    if Path::new("/nix/store").is_dir() {
        policy.library_paths.push(PathBuf::from("/nix/store"));
    }
    let mut validator = Validator {
        kind: Kind::Pluginval,
        executable: fake,
        sandbox: policy,
    };
    let mut registry = new_registry();
    let mut options = Options {
        strictness: Some(5),
        sample_rates_hz: vec![44_100, 48_000],
        block_sizes_frames: vec![64, 128],
        timeout: Duration::from_secs(2),
    };
    for (index, mode) in [
        "pass", "fail", "crash", "hang", "unknown", "garbage", "flood", "vst3",
    ]
    .into_iter()
    .enumerate()
    {
        let bundle = dir.bundle(&format!("{mode}.vst3"));
        let module = bundle.join("Contents/x86_64-linux/module.so");
        fs::write(&module, mode).unwrap();
        let record = register(&mut registry, &bundle, index as u64 * 20);
        // Generous for quick modes: this test also runs inside the Nix build of
        // the system, often on a loaded VM.
        if mode == "hang" {
            options.timeout = Duration::from_millis(250);
        } else {
            options.timeout = Duration::from_secs(10);
        }
        if mode == "vst3" {
            validator.kind = Kind::Vst3;
            validator.executable = sdk.clone();
            options.strictness = None;
            options.sample_rates_hz.clear();
            options.block_sizes_frames.clear();
        }
        let report = validator
            .validate(&mut registry, record.hash, &bundle, &options)
            .unwrap();
        assert_eq!(report.version.as_deref(), Some("fixture 2.0"), "{mode}");
        assert!(report.sandbox.no_new_privileges, "{mode}");
        match mode {
            "pass" => {
                assert_eq!(report.outcome, Outcome::Pass);
                assert_eq!(report.tests[0].name, "Fixture / pass");
                assert_eq!(report.warnings, ["fixture warning"]);
                assert_eq!(report.exit_code, Some(0));
            }
            "fail" => {
                assert_eq!(report.outcome, Outcome::Fail);
                assert!(report.tests[0].message.contains("fixture mismatch"));
                assert!(!report.tests[0].passed);
                assert_eq!(report.exit_code, Some(1));
            }
            "crash" => assert!(
                matches!(
                    report.outcome,
                    Outcome::ExecutionFailed(Failure::Crash { .. })
                ),
                "crash: {:?}",
                report.outcome
            ),
            "hang" => assert_eq!(report.outcome, Outcome::ExecutionFailed(Failure::Timeout)),
            "unknown" => assert_eq!(
                report.outcome,
                Outcome::ExecutionFailed(Failure::BadExit { code: 2 })
            ),
            "garbage" => assert_eq!(report.outcome, Outcome::Unparsed),
            "flood" => {
                assert_eq!(
                    report.outcome,
                    Outcome::ExecutionFailed(Failure::OutputOverflow {
                        stream: Output::Stdout,
                        limit: 128 * 1024
                    })
                );
                assert_eq!(report.stdout.len(), 128 * 1024);
            }
            "vst3" => {
                assert_eq!(report.outcome, Outcome::Pass);
                assert_eq!(report.tests[0].message, "compared channels\n");
                let mut invalid = validator.clone();
                invalid.executable = broken_help.clone();
                let report = invalid
                    .validate(&mut registry, record.hash, &bundle, &options)
                    .unwrap();
                assert_eq!(
                    report.outcome,
                    Outcome::ProbeFailed(Some(Failure::BadExit { code: 1 }))
                );
            }
            _ => unreachable!(),
        }
        assert!(registry.validation(&record.hash, validator.kind).is_some());
        if mode == "pass" {
            let mut old_validator = validator.clone();
            old_validator.executable = old.clone();
            let report = old_validator
                .validate(&mut registry, record.hash, &bundle, &options)
                .unwrap();
            assert_eq!(report.version.as_deref(), Some("fixture 1.0"));
            assert_eq!(report.outcome, Outcome::UnsupportedOption("--sample-rates"));
            assert!(report.stderr.is_empty());
            fs::write(module, "changed after registration").unwrap();
            let report = validator
                .validate(&mut registry, record.hash, &bundle, &options)
                .unwrap();
            assert_eq!(report.outcome, Outcome::ExecutionFailed(Failure::Changed));
        }
    }
}

#[test]
fn standard_moduleinfo_takes_precedence_and_both_paths_are_hashed() {
    let dir = Dir::new();
    let bundle = dir.bundle("Standard.vst3");
    let legacy = bundle.join("Contents/moduleinfo.json");
    let resources = bundle.join("Contents/Resources");
    fs::create_dir(&resources).unwrap();
    fs::rename(&legacy, resources.join("moduleinfo.json")).unwrap();
    let mut registry = new_registry();
    let standard = register(&mut registry, &bundle, 0);
    fs::write(&legacy, b"ignored invalid fallback").unwrap();
    let both = register(&mut registry, &bundle, 20);
    assert_eq!(both.vendor_version, standard.vendor_version);
    assert_ne!(both.hash, standard.hash);
}

#[test]
fn discovery_skips_bundle_symlinks_but_lab_inspection_rejects_them() {
    use xyn_plugin_scan::discovery;
    let dir = Dir::new();
    let bundle = dir.bundle("Symlink.vst3");
    let other = dir.0.join("Other.clap");
    fs::write(&other, b"independent plugin").unwrap();
    symlink(&other, bundle.join("Contents/alias")).unwrap();
    let limits = Limits::default().inspection;
    let candidates = discovery::discover(std::slice::from_ref(&dir.0), limits).unwrap();
    assert_eq!(candidates.len(), 2);
    assert!(candidates.iter().any(|candidate| candidate.path == other));
    assert!(
        candidates
            .iter()
            .any(|candidate| candidate.bundle.as_ref() == Some(&bundle))
    );
    assert!(matches!(
        discovery::inspect_vst3(&bundle, limits),
        Err(discovery::Error::UnsafeEntry(_))
    ));
}

#[test]
fn registry_rejects_records_that_would_exceed_the_store_budget() {
    let dir = Dir::new();
    let mut registry = new_registry();
    let mut rejected = false;
    let metadata = Metadata {
        dependencies: (0..500)
            .map(|i| format!("{i:03}-{}", "\\\"".repeat(253)))
            .collect(),
        ..Metadata::default()
    };
    for index in 0..6 {
        let path = dir.bundle(&format!("Build{index}.vst3"));
        fs::write(path.join("Contents/x86_64-linux/module.so"), [index]).unwrap();
        let tick = u64::from(index) * 20;
        assert!(matches!(
            registry.register(&path, Format::Vst3, &metadata, tick),
            Ok(Registration::Pending)
        ));
        match registry.register(&path, Format::Vst3, &metadata, tick + 10) {
            Ok(Registration::Registered(_)) => {}
            Err(Error::StorageCapacity) => {
                rejected = true;
                break;
            }
            other => panic!("unexpected registration: {other:?}"),
        }
    }
    assert!(
        rejected,
        "expected encoded JSON bytes to consume the store budget"
    );
    registry.save(&dir.0).unwrap();
}

#[test]
fn loading_at_lower_record_capacity_preserves_the_active_file() {
    let dir = Dir::new();
    let bundle = dir.bundle("Saved.vst3");
    let mut registry = new_registry();
    register(&mut registry, &bundle, 0);
    registry.save(&dir.0).unwrap();
    let store = dir.0.join("lab-builds.json");
    let before = fs::read(&store).unwrap();
    let result = Registry::load(
        &dir.0,
        Limits {
            max_records: 0,
            ..Limits::default()
        },
    );
    assert_eq!(fs::read(&store).unwrap(), before);
    assert!(matches!(
        result,
        Err(xyn_plugin_lab::StoreError::RecordCapacity {
            records: 1,
            limit: 0
        })
    ));
}

#[test]
fn schema_rejection_releases_the_pending_slot() {
    let dir = Dir::new();
    let bad = dir.bundle("WrongSchema.vst3");
    let good = dir.bundle("Good.vst3");
    fs::write(bad.join("Contents/moduleinfo.json"), b"{}").unwrap();
    let mut registry = Registry::new(Limits {
        settle_ticks: 10,
        max_pending: 1,
        ..Limits::default()
    });
    let metadata = Metadata::default();
    assert!(matches!(
        registry.register(&bad, Format::Vst3, &metadata, 0),
        Ok(Registration::Pending)
    ));
    assert!(matches!(
        registry.register(&bad, Format::Vst3, &metadata, 10),
        Err(Error::Metadata(_))
    ));
    register(&mut registry, &good, 20);
}
