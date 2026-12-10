use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use xyn_plugin_scan::{
    Completion, Failure, Format, Limits, Output, StartError, Status, Supervisor, run_sandboxed,
    sandbox::{Config, Enforcement, ProcessIsolation, ResourceLimits, Stage},
};

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
        let path = parent.join(format!(
            "xyn-scan-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn fixture(&self, mode: &str) -> PathBuf {
        let path = self.0.join(format!("{mode} fixture.txt"));
        fs::write(&path, mode).unwrap();
        path
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn scanner() -> &'static Path {
    // Build an executable from this crate exclusively for the integration test suite.
    static SOURCE: &str = include_str!("support/fake_scanner.rs");
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        // The executable lives next to the harness in Cargo's build output.
        let mut output = std::env::current_exe().unwrap();
        let filename = format!(
            "{}-fake-scanner-{}",
            output.file_name().unwrap().to_string_lossy(),
            std::process::id()
        );
        output.set_file_name(filename);
        let directory = Directory::new();
        let source = directory.0.join("fake_scanner.rs");
        fs::write(&source, SOURCE).unwrap();
        let status = Command::new("rustc")
            .args(["--edition=2024", "--crate-name=xyn_fake_scanner"])
            .arg(source)
            .arg("-o")
            .arg(&output)
            .status()
            .unwrap();
        assert!(status.success());
        output
    })
}

fn sandbox() -> Config {
    let mut config = Config::system(PathBuf::from(env!("CARGO_BIN_EXE_xyn-scan-sandbox")));
    if Path::new("/nix/store").is_dir() {
        // Cargo's Nix fixture binary uses the Nix dynamic-loader closure.
        config.library_paths.push("/nix/store".into());
    }
    config
}

fn hash(path: &Path) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(Sha256::digest(fs::read(path).unwrap())).into()
}

fn supervisor(timeout: Duration) -> Supervisor {
    Supervisor::new_with_sandbox(
        scanner().to_owned(),
        Limits {
            timeout,
            output_bytes: 4096,
        },
        sandbox(),
    )
    .unwrap()
}

fn eventually<T>(mut poll: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = poll() {
            return value;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out waiting for test observation"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn done(supervisor: &Supervisor, path: &Path) -> Status {
    eventually(|| match supervisor.status(path) {
        Some(Status::Running | Status::Cancelling) | None => None,
        status => status,
    })
}

#[test]
fn successful_manifest_is_typed_and_complete() {
    let dir = Directory::new();
    let path = dir.fixture("success");
    let supervisor = supervisor(Duration::from_secs(5));
    supervisor.scan(&path).unwrap();
    let Status::Succeeded(manifest) = done(&supervisor, &path) else {
        panic!("expected a manifest");
    };
    assert_eq!(
        (
            manifest.vendor.as_str(),
            manifest.name.as_str(),
            manifest.format
        ),
        ("Fixture Audio", "Gain fixture", Format::Vst3)
    );
    assert_eq!(
        (manifest.uid.as_str(), manifest.version.as_str()),
        ("fixture.gain", "1.2")
    );
    assert_eq!(manifest.parameters.len(), 1);
    assert_eq!(
        (
            manifest.parameters[0].id.as_str(),
            manifest.parameters[0].default
        ),
        ("gain", 0.5)
    );
    assert_eq!(supervisor.quarantine_reason(&path), None);
}

#[test]
fn quarantine_records_crash_bad_exit_malformed_output_and_each_stream_limit() {
    let dir = Directory::new();
    let supervisor = supervisor(Duration::from_secs(5));
    for (mode, why) in [
        ("crash", Failure::Crash { signal: 6 }),
        ("bad-exit", Failure::BadExit { code: 17 }),
        ("garbage", Failure::BadManifest),
        ("trailing-json", Failure::BadManifest),
        ("unknown-field", Failure::BadManifest),
        ("bad-range", Failure::BadManifest),
        ("duplicate-parameter", Failure::BadManifest),
        ("array-parameter", Failure::BadManifest),
        (
            "flood-stdout",
            Failure::OutputOverflow {
                stream: Output::Stdout,
                limit: 4096,
            },
        ),
        (
            "flood-stderr",
            Failure::OutputOverflow {
                stream: Output::Stderr,
                limit: 4096,
            },
        ),
    ] {
        let path = dir.fixture(mode);
        supervisor.scan(&path).unwrap();
        assert_eq!(
            done(&supervisor, &path),
            Status::Quarantined(why.clone()),
            "{mode}"
        );
        assert_eq!(
            supervisor.quarantine_reason(&path),
            Some(why.clone()),
            "{mode}"
        );
        assert!(
            supervisor.result(&path).unwrap().sandbox.no_new_privileges,
            "{mode}"
        );
        assert_eq!(
            supervisor.scan(&path),
            Err(StartError::Quarantined(why)),
            "{mode}"
        );
    }
}

#[test]
fn explicit_retry_can_clear_quarantine_after_success() {
    let dir = Directory::new();
    let path = dir.fixture("garbage");
    let supervisor = supervisor(Duration::from_secs(5));
    supervisor.scan(&path).unwrap();
    assert_eq!(
        done(&supervisor, &path),
        Status::Quarantined(Failure::BadManifest)
    );
    fs::write(&path, "success").unwrap();
    assert_eq!(
        supervisor.scan(&path),
        Err(StartError::Quarantined(Failure::BadManifest))
    );
    supervisor.retry(&path).unwrap();
    assert!(matches!(done(&supervisor, &path), Status::Succeeded(_)));
    assert_eq!(supervisor.quarantine_reason(&path), None);
}

fn child_pid(supervisor: &Supervisor, fixture: &Path) -> u32 {
    eventually(|| supervisor.child_pid(fixture))
}

fn assert_reaped(pid: u32) {
    assert!(!Path::new("/proc").join(pid.to_string()).exists());
}

#[test]
fn hanging_child_times_out_while_status_and_busy_checks_remain_available() {
    let dir = Directory::new();
    let path = dir.fixture("hang");
    let other = dir.fixture("success");
    let supervisor = supervisor(Duration::from_secs(1));
    supervisor.scan(&path).unwrap();
    let pid = child_pid(&supervisor, &path);
    assert_eq!(supervisor.status(&path), Some(Status::Running));
    assert_eq!(supervisor.status(&other), None);
    assert_eq!(supervisor.scan(&other), Err(StartError::Busy));
    assert_eq!(
        done(&supervisor, &path),
        Status::Quarantined(Failure::Timeout)
    );
    assert_reaped(pid);
    assert_eq!(
        supervisor.scan(&path),
        Err(StartError::Quarantined(Failure::Timeout))
    );
}

#[test]
fn cancellation_reaps_a_running_child_and_preserves_prior_quarantine() {
    let dir = Directory::new();
    let path = dir.fixture("garbage");
    let supervisor = supervisor(Duration::from_secs(5));
    supervisor.scan(&path).unwrap();
    assert_eq!(
        done(&supervisor, &path),
        Status::Quarantined(Failure::BadManifest)
    );
    fs::write(&path, "hang").unwrap();
    supervisor.retry(&path).unwrap();
    let pid = child_pid(&supervisor, &path);
    assert!(supervisor.cancel(&path));
    assert!(matches!(
        supervisor.status(&path),
        Some(Status::Cancelling | Status::Cancelled)
    ));
    assert_eq!(done(&supervisor, &path), Status::Cancelled);
    assert_reaped(pid);
    assert!(!supervisor.cancel(&path));
    assert_eq!(
        supervisor.scan(&path),
        Err(StartError::Quarantined(Failure::BadManifest))
    );
}

#[test]
fn a_fresh_cancel_is_not_quarantine_and_start_failure_is() {
    let dir = Directory::new();
    let path = dir.fixture("hang");
    let supervisor = supervisor(Duration::from_secs(5));
    supervisor.scan(&path).unwrap();
    assert!(supervisor.cancel(&path));
    assert_eq!(done(&supervisor, &path), Status::Cancelled);
    assert_eq!(supervisor.quarantine_reason(&path), None);

    let missing = Supervisor::new(dir.0.join("missing"), Limits::default()).unwrap();
    assert_eq!(
        missing.scan(Path::new("relative")),
        Err(StartError::PluginPath)
    );
    missing.scan(&path).unwrap();
    assert_eq!(
        done(&missing, &path),
        Status::Quarantined(Failure::StartChild(std::io::ErrorKind::NotFound))
    );
}

#[test]
fn discovers_nested_vst3_and_clap_without_following_symlinks() {
    use std::os::unix::fs::symlink;
    use xyn_plugin_scan::discovery::{Error, Limits, discover};
    let root = Directory::new();
    let outside = Directory::new();
    let contents = root.0.join("nested/Gain.vst3/Contents");
    let arch = contents.join("x86_64-linux");
    let other = root.0.join("Bare.vst3/Contents/x86_64-linux");
    fs::create_dir_all(&arch).unwrap();
    fs::create_dir_all(&other).unwrap();
    fs::write(arch.join("gain.so"), "").unwrap();
    fs::write(other.join("bare.so"), "empty fixture").unwrap();
    fs::write(
        contents.join("moduleinfo.json"),
        r#"{"Name":"Gain fixture"}"#,
    )
    .unwrap();
    fs::write(root.0.join("demo.clap"), "fake clap").unwrap();
    fs::write(outside.0.join("escape.clap"), "outside").unwrap();
    symlink(&outside.0, root.0.join("outside")).unwrap();
    symlink(outside.0.join("escape.clap"), root.0.join("escape.clap")).unwrap();
    let limits = Limits {
        max_depth: 8,
        max_entries: 50,
        max_file_bytes: 128,
        max_moduleinfo_bytes: 128,
    };
    let found = discover(std::slice::from_ref(&root.0), limits).unwrap();
    assert_eq!(found.len(), 3);
    assert_eq!(found.iter().filter(|p| p.format == Format::Vst3).count(), 2);
    assert_eq!(
        found.iter().filter_map(|p| p.moduleinfo.as_ref()).count(),
        1
    );
    let old = found
        .iter()
        .find(|p| p.path.ends_with("gain.so"))
        .unwrap()
        .hash;
    fs::write(arch.join("gain.so"), "changed").unwrap();
    let found = discover(std::slice::from_ref(&root.0), limits).unwrap();
    assert_ne!(
        found
            .iter()
            .find(|p| p.path.ends_with("gain.so"))
            .unwrap()
            .hash,
        old
    );
    assert!(matches!(
        discover(
            std::slice::from_ref(&root.0),
            Limits {
                max_depth: 2,
                ..limits
            }
        ),
        Err(Error::Depth(_))
    ));
    assert!(matches!(
        discover(
            std::slice::from_ref(&root.0),
            Limits {
                max_entries: 1,
                ..limits
            }
        ),
        Err(Error::Entries)
    ));
}

#[test]
fn queue_uses_injected_backoff_and_requires_new_hash_after_quarantine() {
    use xyn_plugin_scan::queue::{Limits, QueueStatus, ScanQueue, Submit};
    let dir = Directory::new();
    let path = dir.fixture("crash");
    let mut queue = ScanQueue::new(
        supervisor(Duration::from_secs(5)),
        Limits {
            max_jobs: 8,
            max_attempts: 3,
            initial_backoff_ms: 50,
            max_backoff_ms: 100,
            batch_attempt_budget: 5,
        },
    );
    let first = hash(&path);
    assert_eq!(queue.submit(path.clone(), first), Submit::Accepted);
    for (now, attempt, ready) in [(100, 1, 150), (150, 2, 250), (250, 3, 0)] {
        queue.poll(now);
        assert_eq!(
            queue.status(&path),
            Some(&QueueStatus::Running { attempts: attempt })
        );
        eventually(|| {
            queue.poll(now);
            (!matches!(queue.status(&path), Some(QueueStatus::Running { .. }))).then_some(())
        });
        if ready != 0 {
            queue.poll(ready - 1);
            assert_eq!(
                queue.status(&path),
                Some(&QueueStatus::Waiting {
                    attempts: attempt,
                    ready_at: ready
                })
            );
        }
    }
    assert!(matches!(
        queue.status(&path),
        Some(QueueStatus::Quarantined {
            attempts: 3,
            reason: Failure::Crash { .. }
        })
    ));
    fs::write(&path, "success").unwrap();
    assert_eq!(queue.submit(path.clone(), first), Submit::Quarantined);
    assert_eq!(queue.submit(path.clone(), hash(&path)), Submit::Accepted);
    eventually(|| {
        queue.poll(300);
        matches!(queue.status(&path), Some(QueueStatus::Succeeded(_))).then_some(())
    });
}

#[test]
fn queue_submit_is_responsive_during_hang_and_attempt_budget_bounds_batch() {
    use xyn_plugin_scan::queue::{Limits, QueueStatus, ScanQueue, Submit};
    let dir = Directory::new();
    let path = dir.fixture("hang");
    let next = dir.fixture("success");
    let mut queue = ScanQueue::new(
        supervisor(Duration::from_secs(1)),
        Limits {
            max_jobs: 2,
            max_attempts: 1,
            initial_backoff_ms: 10,
            max_backoff_ms: 10,
            batch_attempt_budget: 1,
        },
    );
    let first = hash(&path);
    assert_eq!(queue.submit(path.clone(), first), Submit::Accepted);
    queue.poll(0);
    eventually(|| queue.child_pid(&path));
    assert_eq!(queue.submit(next.clone(), hash(&next)), Submit::Accepted);
    assert_eq!(
        queue.status(&path),
        Some(&QueueStatus::Running { attempts: 1 })
    );
    eventually(|| {
        queue.poll(20);
        matches!(
            queue.status(&path),
            Some(QueueStatus::Quarantined {
                reason: Failure::Timeout,
                ..
            })
        )
        .then_some(())
    });
    assert!(queue.budget_exhausted());
    assert!(matches!(
        queue.status(&next),
        Some(QueueStatus::Waiting { attempts: 0, .. })
    ));
    queue.begin_batch();
    eventually(|| {
        queue.poll(21);
        matches!(queue.status(&next), Some(QueueStatus::Succeeded(_))).then_some(())
    });
}

#[test]
fn persisted_queue_restores_backoff_known_good_and_hash_keyed_quarantine() {
    use xyn_plugin_scan::{
        queue::{Limits, QueueStatus, ScanQueue, Submit},
        state::Snapshot,
    };
    let dir = Directory::new();
    let limits = Limits {
        max_jobs: 5,
        max_attempts: 2,
        initial_backoff_ms: 100,
        max_backoff_ms: 100,
        batch_attempt_budget: 10,
    };
    let mut queue = ScanQueue::new(supervisor(Duration::from_secs(5)), limits);
    let crash = dir.fixture("crash");
    let malformed = dir.fixture("garbage");
    let okay = dir.fixture("success");
    for path in [&crash, &malformed, &okay] {
        assert_eq!(queue.submit(path.clone(), hash(path)), Submit::Accepted);
    }
    eventually(|| {
        queue.poll(30);
        (matches!(queue.status(&okay), Some(QueueStatus::Succeeded(_)))
            && matches!(
                queue.status(&crash),
                Some(QueueStatus::Waiting { attempts: 1, .. })
            ))
        .then_some(())
    });
    queue.poll(50);
    queue.snapshot().save(&dir.0).unwrap();
    let loaded = Snapshot::load(&dir.0).unwrap();
    assert!(loaded.warning.is_none());
    assert_eq!(loaded.snapshot, queue.snapshot());
    let mut restored = ScanQueue::new(supervisor(Duration::from_secs(5)), limits);
    restored.restore(loaded.snapshot, 1000).unwrap();
    assert_eq!(
        restored.status(&crash),
        Some(&QueueStatus::Waiting {
            attempts: 1,
            ready_at: 1080
        })
    );
    assert!(matches!(
        restored.status(&okay),
        Some(QueueStatus::Succeeded(_))
    ));
    assert_eq!(
        restored.submit(malformed.clone(), hash(&malformed)),
        Submit::Quarantined
    );
    fs::write(&malformed, "success").unwrap();
    assert_eq!(
        restored.submit(malformed.clone(), hash(&malformed)),
        Submit::Accepted
    );
    eventually(|| {
        restored.poll(1001);
        matches!(restored.status(&malformed), Some(QueueStatus::Succeeded(_))).then_some(())
    });
}

fn probes(
    supervisor: &Supervisor,
    path: &Path,
) -> (Completion, std::collections::BTreeMap<String, bool>) {
    supervisor.scan(path).unwrap();
    let status = done(supervisor, path);
    let result = supervisor.result(path).unwrap();
    assert_eq!(result.status, status);
    let Status::Succeeded(manifest) = &result.status else {
        panic!("{result:?}");
    };
    let values = manifest
        .parameters
        .iter()
        .map(|parameter| (parameter.id.clone(), parameter.default == 1.0))
        .collect();
    (result, values)
}

#[test]
fn sandbox_limits_environment_and_network_and_reports_all_caps() {
    let dir = Directory::new();
    let supervisor = supervisor(Duration::from_secs(5));
    let (result, values) = probes(&supervisor, &dir.fixture("sandbox-env-network"));
    assert!(!values["environment_leak"]);
    let report = result.sandbox;
    assert!(
        report.environment_scrubbed
            && report.private_working_directory
            && report.descriptors_closed
            && report.no_new_privileges
            && report.core_dumps_disabled
    );
    assert_eq!(report.resources.address_space_bytes, Some(2 << 30));
    assert_eq!(report.resources.cpu_seconds, Some(5));
    assert_eq!(report.resources.open_files, Some(64));
    assert_eq!(report.resources.file_size_bytes, Some(32 << 20));
    assert_eq!(report.resources.processes, Some(32));
    assert_eq!(report.network, Enforcement::Applied);
    assert!(!values["udp_socket"]);
    assert!(!values["unix_socket"]);
}

#[test]
fn sandbox_filesystem_confines_scanner_when_landlock_is_available() {
    let dir = Directory::new();
    let unlisted = dir.0.join("unlisted.txt");
    fs::write(&unlisted, b"isolated fixture").unwrap();
    let fixture = dir.fixture("sandbox-filesystem");
    fs::write(
        &fixture,
        format!("sandbox-filesystem\n{}", unlisted.display()),
    )
    .unwrap();
    let (result, values) = probes(&supervisor(Duration::from_secs(5)), &fixture);
    match result.sandbox.filesystem {
        Enforcement::Applied | Enforcement::Partial => {
            assert!(result.sandbox.landlock_abi.is_some());
            assert!(!values["outside_read"]);
            assert!(!values["outside_write"]);
            assert!(!fixture.with_extension("outside-write").exists());
            eprintln!(
                "Landlock ABI {:?}: unlisted read and outside write denied.",
                result.sandbox.landlock_abi
            );
        }
        Enforcement::Unavailable => {
            assert_eq!(result.sandbox.landlock_abi, None);
            eprintln!("Filesystem denial checks skipped: Landlock unavailable on this kernel.");
        }
        state => panic!("unexpected filesystem report: {state:?}"),
    }
}

#[test]
fn sandbox_rejects_over_limit_memory_and_a_single_spawn_probe() {
    let dir = Directory::new();
    let mut policy = sandbox();
    policy.resources = ResourceLimits {
        address_space_bytes: 128 << 20,
        processes: 1,
        ..ResourceLimits::default()
    };
    let supervisor =
        Supervisor::new_with_sandbox(scanner().to_owned(), Limits::default(), policy).unwrap();
    let (memory, values) = probes(&supervisor, &dir.fixture("sandbox-memory"));
    assert!(!values["oversized_reserve"]);
    assert_eq!(
        memory.sandbox.resources.address_space_bytes,
        Some(128 << 20)
    );
    let (fork, values) = probes(&supervisor, &dir.fixture("sandbox-process"));
    assert_eq!(fork.sandbox.resources.processes, Some(1));
    if fork.sandbox.process_limit_enforced {
        assert!(!values["child_started"]);
        assert!(values["process_limit"]);
        eprintln!("Process limit denied the single bounded spawn probe.");
    } else {
        eprintln!("Process limit test skipped for privileged execution.");
    }
}

#[test]
fn sandbox_closes_an_inherited_descriptor_before_scanner_exec() {
    use rustix::io::{FdFlags, fcntl_dupfd_cloexec, fcntl_setfd};
    use std::os::fd::AsRawFd;
    let dir = Directory::new();
    let path = dir.fixture("sandbox-descriptor");
    let file = fs::File::open(&path).unwrap();
    let inherited = fcntl_dupfd_cloexec(&file, 100).unwrap();
    fcntl_setfd(&inherited, FdFlags::empty()).unwrap();
    fs::write(
        &path,
        format!("sandbox-descriptor\n{}", inherited.as_raw_fd()),
    )
    .unwrap();
    let mut policy = sandbox();
    policy.library_paths.push("/proc".into());
    let supervisor =
        Supervisor::new_with_sandbox(scanner().to_owned(), Limits::default(), policy).unwrap();
    let (result, values) = probes(&supervisor, &path);
    assert!(result.sandbox.descriptors_closed);
    assert!(!values["descriptor_inherited"]);
}

#[test]
fn namespace_hides_the_supervisor_and_reaps_a_worker_descendant() {
    let kill = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|directory| directory.join("kill"))
        .find(|path| path.is_file())
        .unwrap()
        .canonicalize()
        .unwrap();
    let mut policy = sandbox();
    policy.resources.processes = 256;
    policy
        .library_paths
        .extend([PathBuf::from("/proc"), kill.clone()]);
    let execution = run_sandboxed(
        scanner(),
        &policy,
        Limits::default(),
        &[
            "--sandbox-fixture-lifecycle".into(),
            std::process::id().to_string().into(),
            kill.into_os_string(),
        ],
        None,
    )
    .unwrap();
    assert_eq!(
        execution.sandbox.process_isolation,
        ProcessIsolation::Applied,
        "{execution:?}"
    );
    assert_eq!(execution.failure, None, "{execution:?}");
    let output = std::str::from_utf8(&execution.stdout).unwrap();
    let mut fields = output.split_whitespace();
    let descendant = fields.next().unwrap();
    assert_eq!(fields.next(), Some("false"));
    assert_eq!(
        fields.next(),
        Some("true"),
        "worker must own its process group"
    );
    assert_reaped(descendant.parse().unwrap());
}

// Apply an inherited test-only filter in a separate process. Production has
// no switches for injecting or bypassing sandbox failures.
fn with_denied_syscall(test: &str, syscall: libc::c_long) -> bool {
    use seccompiler::{BpfProgram, SeccompAction, SeccompFilter, apply_filter};
    const CHILD: &str = "XYN_SANDBOX_FILTER_TEST";
    if std::env::var_os(CHILD).is_none() {
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test, "--nocapture"])
                .env(CHILD, "1")
                .status()
                .unwrap()
                .success()
        );
        return false;
    }
    let filter = SeccompFilter::new(
        [(syscall, Vec::new())].into_iter().collect(),
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        std::env::consts::ARCH.try_into().unwrap(),
    )
    .unwrap();
    let program: BpfProgram = filter.try_into().unwrap();
    apply_filter(&program).unwrap();
    true
}

#[test]
fn unavailable_namespace_stops_the_scan_before_seccomp() {
    if !with_denied_syscall(
        "unavailable_namespace_stops_the_scan_before_seccomp",
        libc::SYS_unshare,
    ) {
        return;
    }
    let execution = run_sandboxed(
        scanner(),
        &sandbox(),
        Limits::default(),
        &["--sandbox-fixture-marker".into()],
        None,
    )
    .unwrap();
    assert_eq!(
        execution.sandbox.process_isolation,
        ProcessIsolation::Unavailable { errno: libc::EPERM }
    );
    assert_eq!(execution.sandbox.network, Enforcement::Unverified);
    assert_eq!(execution.sandbox.setup_error, Some(Stage::ProcessIsolation));
    assert_eq!(
        execution.failure,
        Some(Failure::SandboxStage {
            stage: Stage::ProcessIsolation
        })
    );
    assert!(execution.status.is_none());
    assert!(execution.stdout.is_empty());
}

#[test]
fn seccomp_install_failure_keeps_the_plugin_unscanned() {
    use xyn_plugin_scan::queue::{QueueStatus, Submit};

    if !with_denied_syscall(
        "seccomp_install_failure_keeps_the_plugin_unscanned",
        libc::SYS_seccomp,
    ) {
        return;
    }
    let failure = Failure::SandboxStage {
        stage: Stage::Seccomp,
    };
    let execution = run_sandboxed(
        scanner(),
        &sandbox(),
        Limits::default(),
        &["--sandbox-fixture-marker".into()],
        None,
    )
    .unwrap();
    assert_eq!(
        execution.sandbox.process_isolation,
        ProcessIsolation::Applied
    );
    assert_eq!(execution.sandbox.network, Enforcement::Unavailable);
    assert_eq!(execution.sandbox.setup_error, Some(Stage::Seccomp));
    assert_eq!(execution.failure, Some(failure.clone()));
    assert!(execution.status.is_none());
    assert!(execution.stdout.is_empty());

    let directory = Directory::new();
    let path = directory.fixture("success");
    let mut queue = review_queue();
    assert_eq!(queue.submit(path.clone(), hash(&path)), Submit::Accepted);
    let status = eventually(|| {
        queue.poll(1);
        match queue.status(&path) {
            None | Some(QueueStatus::Waiting { .. } | QueueStatus::Running { .. }) => None,
            status => status.cloned(),
        }
    });
    assert_eq!(
        status,
        QueueStatus::StartFailed(StartError::Stage(failure.clone()))
    );
    let scan = queue.scan_result(&path).unwrap();
    assert_eq!(scan.status, Status::PreparationFailed(failure));
    assert_eq!(scan.sandbox.setup_error, Some(Stage::Seccomp));
    assert!(queue.snapshot().entries.is_empty());
}

#[test]
fn a_missing_launcher_never_runs_the_scanner_unconfined() {
    let dir = Directory::new();
    let input = dir.fixture("success");
    let policy = Config::system(dir.0.join("missing-launcher"));
    let supervisor =
        Supervisor::new_with_sandbox(scanner().to_owned(), Limits::default(), policy).unwrap();
    supervisor.scan(&input).unwrap();
    assert_eq!(
        done(&supervisor, &input),
        Status::Quarantined(Failure::StartChild(std::io::ErrorKind::NotFound))
    );
    let report = supervisor.result(&input).unwrap().sandbox;
    assert_eq!(report.filesystem, Enforcement::Unverified);
    assert!(!report.no_new_privileges);
}

fn review_queue() -> xyn_plugin_scan::queue::ScanQueue {
    xyn_plugin_scan::queue::ScanQueue::new(
        supervisor(Duration::from_secs(5)),
        xyn_plugin_scan::queue::Limits {
            max_jobs: 2,
            max_attempts: 1,
            initial_backoff_ms: 1,
            max_backoff_ms: 4,
            batch_attempt_budget: 1,
        },
    )
}

#[test]
fn verified_dispatch_refuses_replaced_module_without_caching() {
    use xyn_plugin_scan::queue::{QueueStatus, Submit};
    let dir = Directory::new();
    let path = dir.fixture("success");
    let mut queue = review_queue();
    assert_eq!(queue.submit(path.clone(), hash(&path)), Submit::Accepted);
    let replacement = dir.fixture("garbage");
    fs::rename(&replacement, &path).unwrap();
    eventually(|| {
        queue.poll(0);
        matches!(queue.status(&path), Some(QueueStatus::Changed)).then_some(())
    });
    assert!(queue.snapshot().entries.is_empty());
    assert!(queue.child_pid(&path).is_none());
    assert_eq!(queue.submit(path.clone(), hash(&path)), Submit::Accepted);
}

#[test]
fn symlinked_moduleinfo_is_skipped_without_losing_other_candidates() {
    use std::os::unix::fs::symlink;
    use xyn_plugin_scan::discovery::{Limits, discover};
    let dir = Directory::new();
    let contents = dir.0.join("Fixture.vst3/Contents");
    fs::create_dir_all(contents.join("x86_64-linux")).unwrap();
    fs::write(contents.join("x86_64-linux/fake.so"), b"test module").unwrap();
    fs::write(dir.0.join("Demo.clap"), b"test module").unwrap();
    symlink("/dev/null", contents.join("moduleinfo.json")).unwrap();
    let candidates = discover(
        std::slice::from_ref(&dir.0),
        Limits {
            max_depth: 8,
            max_entries: 32,
            max_file_bytes: 1024,
            max_moduleinfo_bytes: 1024,
        },
    )
    .unwrap();
    assert_eq!(candidates.len(), 2);
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.moduleinfo.is_none())
    );
}

#[test]
fn restored_queue_keeps_fifo_and_reconciles_missing_paths() {
    use xyn_plugin_scan::{
        discovery::Candidate,
        queue::{QueueStatus, Submit},
    };
    let dir = Directory::new();
    let z = dir.0.join("z.clap");
    let a = dir.0.join("a.clap");
    for path in [&z, &a] {
        fs::write(path, b"success").unwrap();
    }
    let mut first = review_queue();
    first.submit(z.clone(), hash(&z));
    first.submit(a.clone(), hash(&a));
    let mut queue = review_queue();
    queue.restore(first.snapshot(), 0).unwrap();
    queue.poll(0);
    assert!(matches!(
        queue.status(&z),
        Some(QueueStatus::Running { .. })
    ));
    let new = dir.0.join("new.clap");
    fs::rename(&a, &new).unwrap();
    assert_eq!(queue.submit(new.clone(), hash(&new)), Submit::Full);
    queue.reconcile(&[Candidate {
        path: new.clone(),
        bundle: None,
        format: Format::Clap,
        hash: hash(&new),
        moduleinfo: None,
    }]);
    assert!(queue.status(&z).is_some());
    assert!(queue.status(&a).is_none());
    assert_eq!(queue.submit(new.clone(), hash(&new)), Submit::Accepted);
    eventually(|| {
        queue.poll(0);
        matches!(queue.status(&z), Some(QueueStatus::Succeeded(_))).then_some(())
    });
}

#[test]
fn snapshot_harvests_child_success_even_before_polling() {
    use xyn_plugin_scan::queue::QueueStatus;
    let dir = Directory::new();
    let path = dir.fixture("success");
    let mut queue = review_queue();
    queue.submit(path.clone(), hash(&path));
    queue.poll(0);
    eventually(|| queue.scan_result(&path));
    assert!(matches!(
        queue.status(&path),
        Some(QueueStatus::Running { attempts: 1 })
    ));
    let mut restored = review_queue();
    restored.restore(queue.snapshot(), 0).unwrap();
    assert!(matches!(
        restored.status(&path),
        Some(QueueStatus::Succeeded(_))
    ));
}

#[test]
fn state_reserves_space_for_quarantine_ahead_of_large_good_manifests() {
    use xyn_plugin_scan::{
        Manifest, Parameter,
        state::{Entry, SavedStatus, Snapshot},
    };
    let dir = Directory::new();
    let manifest = Manifest {
        vendor: "Synthetic".into(),
        name: "Many params".into(),
        format: Format::Vst3,
        uid: "fixture.big".into(),
        version: "1".into(),
        ports: Vec::new(),
        parameters: (0..400)
            .map(|i| Parameter {
                id: i.to_string(),
                name: "x".repeat(3000),
                min: 0.,
                max: 1.,
                default: 0.5,
            })
            .collect(),
    };
    let quarantine = Entry {
        path: dir.0.join("bad.clap"),
        hash: [2; 32],
        state: SavedStatus::Quarantined {
            attempts: 1,
            reason: Failure::Timeout,
        },
    };
    let snapshot = Snapshot {
        entries: vec![
            Entry {
                path: dir.0.join("good.clap"),
                hash: [1; 32],
                state: SavedStatus::KnownGood(manifest),
            },
            quarantine,
        ],
    };
    snapshot.save(&dir.0).unwrap();
    assert_eq!(
        Snapshot::load(&dir.0).unwrap().snapshot.entries,
        &snapshot.entries[1..]
    );
}

#[test]
fn sandbox_accepts_normal_umask() {
    const CHILD: &str = "XYN_SCAN_UMASK_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let result = Command::new("sh")
            .args(["-c", "umask 022 && exec \"$@\"", "xyn-test"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "sandbox_accepts_normal_umask", "--nocapture"])
            .env(CHILD, scanner())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}
{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    assert_ne!(
        scanner().as_os_str(),
        std::env::var_os(CHILD).as_deref().unwrap()
    );
    let dir = Directory::new();
    let path = dir.fixture("success");
    let supervisor = supervisor(Duration::from_secs(2));
    supervisor.scan(&path).unwrap();
    assert!(
        matches!(done(&supervisor, &path), Status::Succeeded(_)),
        "{:?}",
        supervisor.result(&path)
    );
    let staged = dir.0.join("verified.clap");
    fs::write(&staged, "success").unwrap();
    let candidate = xyn_plugin_scan::discovery::discover(
        std::slice::from_ref(&dir.0),
        xyn_plugin_scan::discovery::Limits {
            max_depth: 1,
            max_entries: 8,
            max_file_bytes: 1024,
            max_moduleinfo_bytes: 1024,
        },
    )
    .unwrap()
    .pop()
    .unwrap();
    supervisor.retry_verified(&staged, candidate.hash).unwrap();
    assert!(matches!(done(&supervisor, &staged), Status::Succeeded(_)));
}

#[test]
fn launcher_exec_denial_is_not_a_plugin_exit_or_quarantine() {
    let dir = Directory::new();
    let non_executable = dir.fixture("not-executable");
    let input = dir.fixture("success");
    let denied =
        Supervisor::new_with_sandbox(non_executable, Limits::default(), sandbox()).unwrap();
    denied.scan(&input).unwrap();
    let status = done(&denied, &input);
    assert_eq!(denied.quarantine_reason(&input), None, "{status:?}");
    assert_eq!(
        status,
        Status::LaunchFailed {
            errno: libc::EACCES
        }
    );
    for code in [126, 127] {
        let path = dir.fixture(&format!("exit-{code}"));
        let scanner = supervisor(Duration::from_secs(2));
        scanner.scan(&path).unwrap();
        assert_eq!(
            done(&scanner, &path),
            Status::Quarantined(Failure::BadExit { code })
        );
    }
}

#[test]
fn reconcile_evicts_supervisor_results_for_removed_paths() {
    let directory = Directory::new();
    let path = directory.fixture("bad-exit");
    let mut queue = review_queue();
    queue.submit(path.clone(), hash(&path));
    eventually(|| {
        queue.poll(0);
        queue.scan_result(&path)
    });
    queue.poll(0);
    queue.reconcile(&[]);
    assert!(queue.status(&path).is_none());
    assert!(queue.scan_result(&path).is_none());
}

#[test]
fn a_changed_input_does_not_use_the_only_child_launch_slot() {
    use xyn_plugin_scan::queue::QueueStatus;
    let dir = Directory::new();
    let changed = dir.fixture("success");
    let good = dir.0.join("next.clap");
    fs::write(&good, b"success").unwrap();
    let mut queue = review_queue();
    queue.submit(changed.clone(), hash(&changed));
    queue.submit(good.clone(), hash(&good));
    fs::write(&changed, b"now different").unwrap();
    eventually(|| {
        queue.poll(0);
        matches!(queue.status(&changed), Some(QueueStatus::Changed)).then_some(())
    });
    eventually(|| {
        queue.poll(0);
        matches!(queue.status(&good), Some(QueueStatus::Succeeded(_))).then_some(())
    });
}

#[test]
fn staging_reports_limits_and_io_instead_of_claiming_content_changed() {
    let dir = Directory::new();
    let path = dir.fixture("success");
    let limit = fs::OpenOptions::new().write(true).open(&path).unwrap();
    limit.set_len((256 << 20) + 1).unwrap();
    drop(limit);
    let scan = supervisor(Duration::from_secs(2));
    scan.retry_verified(&path, [0; 32]).unwrap();
    assert_eq!(
        done(&scan, &path),
        Status::PreparationFailed(Failure::StagingLimit)
    );
    fs::remove_file(&path).unwrap();
    scan.retry_verified(&path, [0; 32]).unwrap();
    assert_eq!(
        done(&scan, &path),
        Status::PreparationFailed(Failure::StagingIo(std::io::ErrorKind::NotFound))
    );
}

#[test]
fn discovery_and_verified_queue_can_share_an_inspection_limit() {
    use xyn_plugin_scan::{
        discovery::{Limits, discover},
        queue::QueueStatus,
    };
    let dir = Directory::new();
    let path = dir.0.join("shared.clap");
    fs::write(&path, b"success").unwrap();
    let limits = Limits {
        max_file_bytes: 7,
        ..Limits::default()
    };
    let candidates = discover(std::slice::from_ref(&dir.0), limits).unwrap();
    let mut queue = review_queue().with_inspection_limits(limits);
    queue.submit(path.clone(), candidates[0].hash);
    eventually(|| {
        queue.poll(0);
        matches!(queue.status(&path), Some(QueueStatus::Succeeded(_))).then_some(())
    });
}

#[test]
fn oversized_vst3_does_not_hide_unrelated_candidates() {
    use xyn_plugin_scan::discovery::{Limits, discover_with_report};

    let dir = Directory::new();
    let bundle = dir.0.join("Oversized.vst3");
    let contents = bundle.join("Contents");
    let modules = contents.join("x86_64-linux");
    let resources = contents.join("Resources");
    fs::create_dir_all(&modules).unwrap();
    fs::create_dir_all(&resources).unwrap();
    fs::write(modules.join("module.so"), b"fixture module").unwrap();
    fs::write(modules.join("second.so"), b"another module").unwrap();
    fs::write(resources.join("moduleinfo.json"), b"{}").unwrap();
    for index in 0..3 {
        fs::File::create(resources.join(format!("resource-{index}")))
            .unwrap()
            .set_len(180 << 20)
            .unwrap();
    }
    let clap = dir.0.join("Independent.clap");
    fs::write(&clap, b"fixture CLAP").unwrap();

    let roots = std::slice::from_ref(&dir.0);
    let limits = Limits::default();
    let report = discover_with_report(roots, limits).unwrap();
    assert_eq!(report.candidates.len(), 1);
    assert_eq!(report.candidates[0].path, clap);
    assert_eq!(report.oversized_bundles, [bundle]);
}

#[test]
fn older_launcher_is_refused_before_dispatch() {
    use std::os::unix::fs::PermissionsExt;
    let directory = Directory::new();
    let old = directory.0.join("old-launcher");
    let marker = directory.0.join("worker-ran");
    fs::write(
        &old,
        format!(
            "#!/bin/sh\nif [ \"$1\" = --xyn-sandbox-v2 ]; then printf yes > '{}' ; fi\n",
            marker.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&old, fs::Permissions::from_mode(0o700)).unwrap();
    let execution = run_sandboxed(
        scanner(),
        &Config::system(old),
        Limits::default(),
        &[],
        None,
    )
    .unwrap();
    assert_eq!(execution.failure, Some(Failure::SandboxSetup));
    assert!(!marker.exists());
}

#[test]
fn exec_errno_retains_the_workers_exit_status() {
    let directory = Directory::new();
    let non_executable = directory.fixture("non-executable");
    let execution =
        run_sandboxed(&non_executable, &sandbox(), Limits::default(), &[], None).unwrap();
    assert_eq!(
        execution.failure,
        Some(Failure::Exec {
            errno: libc::EACCES
        })
    );
    assert_eq!(execution.status.and_then(|status| status.code()), Some(126));
}

#[test]
fn preauthorization_failure_reports_typed_stage_after_control_eof() {
    let report = xyn_plugin_scan::sandbox::Report {
        setup_error: Some(Stage::Paths),
        ..Default::default()
    };
    let execution = run_sandboxed(
        scanner(),
        &Config::system(scanner().to_owned()),
        Limits::default(),
        &[
            "--fixture-path-setup-failure".into(),
            serde_json::to_string(&report).unwrap().into(),
        ],
        None,
    )
    .unwrap();
    assert_eq!(
        execution.failure,
        Some(Failure::SandboxStage {
            stage: Stage::Paths
        }),
        "launcher stderr: {}",
        String::from_utf8_lossy(&execution.stderr)
    );
    assert_eq!(execution.sandbox.setup_error, Some(Stage::Paths));
    assert!(execution.status.is_none());
    assert!(execution.stdout.is_empty());
}
