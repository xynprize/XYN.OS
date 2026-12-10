use proptest::prelude::*;
use xyn_recall::{
    GapKind, PushOutcome, Segment, SourceConfig,
    export::{ExportError, Selection},
    policy::{
        AuditKind, Descriptor, Indicator, PolicyError, PolicyRegistry, SourceClass, SourceId,
    },
};

const ID: SourceId = SourceId(12);

fn setup(class: SourceClass, audit: usize) -> (PolicyRegistry<1>, xyn_recall::policy::GrantHandle) {
    let mut registry = PolicyRegistry::new(1 << 20, audit);
    let handle = registry
        .register(
            Descriptor { id: ID, class },
            SourceConfig {
                channels: 1,
                sample_rate: 8,
                seconds: 1,
                queue_blocks: 8,
                first_frame: 0,
            },
        )
        .unwrap();
    (registry, handle)
}

#[test]
fn sensitive_sources_deny_start_until_granted_and_grants_are_source_specific() {
    for class in [
        SourceClass::Microphone,
        SourceClass::Communication,
        SourceClass::Unknown,
    ] {
        let (mut registry, grant) = setup(class, 8);
        assert_eq!(
            registry.start(ID, 0),
            Err(PolicyError::PermissionDenied(ID))
        );
        let another = SourceId(13);
        registry
            .register(
                Descriptor { id: another, class },
                SourceConfig {
                    channels: 1,
                    ..SourceConfig::default()
                },
            )
            .unwrap();
        grant.grant(0, None).unwrap();
        assert_eq!(
            registry.start(another, 0),
            Err(PolicyError::PermissionDenied(another))
        );
        registry.start(ID, 0).unwrap();
    }
}

#[test]
fn expiry_and_revocation_withhold_audio_and_disclose_frame_gaps() {
    for revoke in [false, true] {
        let (mut registry, grant) = setup(SourceClass::Microphone, 8);
        grant.grant(0, Some(if revoke { 100 } else { 2 })).unwrap();
        registry.start(ID, 0).unwrap();
        let mut session = registry.session(ID).unwrap();
        assert_eq!(session.push(1, &[0.5]), PushOutcome::Queued);
        if revoke {
            grant.revoke(2);
        }
        assert_eq!(session.push(2, &[0.9]), PushOutcome::PermissionDenied);
        assert_eq!(session.indicator(), Indicator::Off);
        session.worker().drain();
        assert_eq!(
            session
                .worker()
                .read_sequences(0..2)
                .unwrap()
                .collect::<Vec<_>>(),
            [
                Segment::Audio {
                    sequence: 0,
                    frames: 0..1,
                    samples: &[0.5]
                },
                Segment::Gap {
                    kind: GapKind::PermissionDenied,
                    frames: 1..2
                },
            ]
        );
        let (worker, export) = session.export();
        assert!(matches!(
            export.begin(worker, Selection::Sequences(1..2)),
            Err(ExportError::PermissionDenied)
        ));
        grant.grant(3, None).unwrap();
        let (worker, export) = session.export();
        assert!(export.begin(worker, Selection::Sequences(0..2)).is_ok());
        assert_eq!(session.push(3, &[0.2]), PushOutcome::Queued);
        assert_eq!(session.indicator(), Indicator::Capturing);
    }
}

#[test]
fn revocation_invalidates_a_prepared_export_and_audit_stays_bounded() {
    let (mut registry, grant) = setup(SourceClass::SystemOutput, 3);
    registry.start(ID, 0).unwrap();
    let mut session = registry.session(ID).unwrap();
    session.pause(true);
    session.pause(false);
    session.clear();
    session.push(1, &[0.5]);
    session.worker().drain();
    let (worker, export) = session.export();
    let mut job = export
        .begin(worker, Selection::Sequences(0..1))
        .unwrap()
        .allocate()
        .unwrap();
    grant.revoke(2);
    assert!(matches!(
        job.copy_next(worker),
        Err(ExportError::PermissionDenied)
    ));
    drop(job);
    let kinds: Vec<_> = registry
        .audit()
        .into_iter()
        .map(|entry| entry.kind)
        .collect();
    assert_eq!(
        kinds,
        [AuditKind::Resumed, AuditKind::Cleared, AuditKind::Revoked]
    );
}

proptest! {
    #[test]
    fn indicator_tracks_random_commands(commands in prop::collection::vec(0u8..6, 1..100)) {
        let (mut registry, grant) = setup(SourceClass::BrowserOutput, 4);
        registry.start(ID, 0).unwrap();
        let mut session = registry.session(ID).unwrap();
        let mut allowed = true;
        let mut paused = false;
        let mut blocked = false;
        let mut cleared = false;
        for (tick, command) in commands.into_iter().enumerate() {
            let tick = tick as u64 + 1;
            match command {
                0 => { allowed = false; grant.revoke(tick); }
                1 => { allowed = true; grant.grant(tick, None).unwrap(); }
                2 | 3 => {
                    let next = command == 2;
                    if next != paused { cleared = false; }
                    paused = next;
                    session.pause(paused);
                }
                4 => { cleared = true; session.clear(); }
                _ => {
                    cleared = false;
                    blocked = !allowed;
                    let actual = session.push(tick, &[0.3]);
                    let expected = if blocked { PushOutcome::PermissionDenied }
                        else if paused { PushOutcome::Paused } else { PushOutcome::Queued };
                    prop_assert_eq!(actual, expected);
                    session.worker().drain();
                }
            }
            let expected = if blocked { Indicator::Off } else if cleared { Indicator::Cleared }
                else if paused { Indicator::Paused } else { Indicator::Capturing };
            prop_assert_eq!(session.indicator(), expected);
        }
    }
}

#[test]
fn split_worker_drains_during_managed_export() {
    let (mut registry, _) = setup(SourceClass::SystemOutput, 8);
    registry.start(ID, 0).unwrap();
    let mut session = registry.session(ID).unwrap();
    let (mut producer, worker) = session.split();
    let directory = std::env::temp_dir().join(format!("xyn-split-export-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    producer.push(1, &[0.5]);
    worker.worker.drain();
    let plan = worker
        .access
        .begin(worker.worker, Selection::Sequences(0..1))
        .unwrap();
    producer.push(2, &[0.2]);
    worker.worker.drain();
    let mut export = plan.allocate().unwrap();
    export.copy_next(worker.worker).unwrap();
    let sealed = export.seal(worker.worker).unwrap();
    std::thread::scope(|scope| {
        let path = &directory;
        let write = scope.spawn(move || {
            sealed.write(
                path,
                "take.wav".as_ref(),
                xyn_recall::export::WavFormat::Float32,
            )
        });
        assert_eq!(producer.push(3, &[0.1]), PushOutcome::Queued);
        worker.worker.drain();
        assert_eq!(write.join().unwrap().unwrap().frames, 1);
    });
    std::fs::remove_dir_all(directory).unwrap();
}
