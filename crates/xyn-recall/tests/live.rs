use std::{
    fs,
    num::NonZeroU64,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use xyn_recall::{
    Segment, SourceConfig,
    live::{Error, Poll, Tap, Target},
    policy::{Descriptor, GrantHandle, PolicyRegistry, SourceClass, SourceId},
};

// A concurrent fork can inherit a writable script descriptor until exec, causing ETXTBSY.
static RECORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());

const ID: SourceId = SourceId(4);
const SAMPLES: [f32; 4] = [0.25, -0.5, 1.0, -0.0];

fn target() -> Target {
    Target {
        serial: NonZeroU64::new(1234).unwrap(),
        monitor_sink: false,
    }
}

fn setup() -> (PolicyRegistry<4>, GrantHandle) {
    let mut registry = PolicyRegistry::new(1 << 20, 16);
    let grant = registry
        .register(
            Descriptor {
                id: ID,
                class: SourceClass::Microphone,
            },
            SourceConfig {
                sample_rate: 48_000,
                channels: 1,
                seconds: 1,
                queue_blocks: 2,
                first_frame: 0,
            },
        )
        .unwrap();
    (registry, grant)
}

struct Fake(PathBuf, PathBuf);

impl Fake {
    fn new(name: &str, ending: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("xyn-recall-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let program = dir.join("pw-record");
        let data = dir.join("sample.raw");
        let mut audio: Vec<_> = SAMPLES.into_iter().flat_map(f32::to_ne_bytes).collect();
        audio.extend([1, 2]); // Incomplete sample is never published.
        fs::write(&data, audio).unwrap();
        fs::write(&program, format!("#!/bin/sh\n[ \"$1\" = --raw ] && [ \"$3\" = f32 ] && [ \"$5\" = 1234 ] || exit 3\nhead -c 7 '{}'\nsleep 0.03\ntail -c +8 '{}'\n{ending}\n", data.display(), data.display())).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        Self(dir, program)
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn until(mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(4));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn split_raw_samples_are_exact_and_child_failure_ends_the_source() {
    let _recorder = RECORDER.lock().unwrap();
    let fake = Fake::new("crash", "exit 7");
    let (mut registry, grant) = setup();
    grant.grant(0, None).unwrap();
    registry.start(ID, 0).unwrap();
    let mut session = registry.session(ID).unwrap();
    let mut tap = Tap::with_program(&mut session, target(), 0, &fake.1).unwrap();
    until(|| tap.poll(1).unwrap() == Poll::Disconnected);
    let worker = tap.worker();
    let read = worker.read_frames(0..4).unwrap();
    assert_eq!(
        read.collect::<Vec<_>>(),
        [Segment::Audio {
            sequence: 0,
            frames: 0..4,
            samples: &SAMPLES
        }]
    );
    assert_eq!(worker.disconnect_marker().unwrap().frame, 4);
}

#[test]
fn revoke_signals_the_child_before_polling_and_regrant_cannot_drain_old_bytes() {
    let _recorder = RECORDER.lock().unwrap();
    let fake = Fake::new("revoke", "exec sleep 30");
    let (mut registry, grant) = setup();
    grant.grant(0, None).unwrap();
    registry.start(ID, 0).unwrap();
    let mut session = registry.session(ID).unwrap();
    let mut tap = Tap::with_program(&mut session, target(), 0, &fake.1).unwrap();
    until(|| matches!(tap.poll(1).unwrap(), Poll::Captured { blocks: 1 }));
    let child = tap.child_pid().unwrap();
    let started = Instant::now();
    grant.revoke(2);
    // The child terminates before Tap::poll is called.
    until(|| {
        fs::read_to_string(format!("/proc/{child}/stat")).is_ok_and(|stat| {
            stat.split_once(") ")
                .is_some_and(|(_, tail)| tail.starts_with("Z "))
        })
    });
    grant.grant(3, None).unwrap();
    assert_eq!(tap.poll(3).unwrap(), Poll::Revoked);
    assert!(started.elapsed() < Duration::from_millis(500));
    assert!(tap.child_pid().is_none());
    assert_eq!(tap.worker().disconnect_marker().unwrap().frame, 4);
}

#[test]
fn expired_grant_refuses_launch_and_clock_expiry_stops_the_live_child() {
    let _recorder = RECORDER.lock().unwrap();
    let fake = Fake::new("expiry", "exec sleep 30");
    let (mut registry, grant) = setup();
    grant.grant(0, Some(2)).unwrap();
    registry.start(ID, 0).unwrap();
    let mut session = registry.session(ID).unwrap();
    assert_eq!(
        Tap::with_program(&mut session, target(), 2, &fake.1).unwrap_err(),
        Error::NotAuthorized
    );
    grant.grant(2, Some(4)).unwrap();
    let mut tap = Tap::with_program(&mut session, target(), 2, &fake.1).unwrap();
    grant.advance_clock(4);
    assert_eq!(tap.poll(4).unwrap(), Poll::Revoked);
    assert!(tap.child_pid().is_none());
    assert_eq!(tap.worker().disconnect_marker().unwrap().frame, 0);
}
