use std::{ffi::OsStr, fs};

use sha2::{Digest, Sha256};
use xyn_recall::{
    GapKind, PushOutcome, SourceConfig,
    export::{Gap, WavFormat},
    policy::{Descriptor, PolicyRegistry, SourceClass, SourceId},
    timeline::{Error, Snap},
};

const ID: SourceId = SourceId(7);

fn config(sample_rate: u32) -> SourceConfig {
    SourceConfig {
        sample_rate,
        seconds: 1,
        channels: 1,
        queue_blocks: 1,
        first_frame: 50,
    }
}

#[test]
fn view_after_wrap_trims_and_exports_only_selected_frames_with_gaps() {
    let mut registry = PolicyRegistry::<2>::new(1 << 20, 8);
    registry
        .register(
            Descriptor {
                id: ID,
                class: SourceClass::SystemOutput,
            },
            config(8),
        )
        .unwrap();
    registry.start(ID, 0).unwrap();
    {
        let mut session = registry.session(ID).unwrap();
        for tick in 0..7 {
            session.push(tick, &[0.5, -0.5]);
            if tick != 0 && tick != 4 {
                session.worker().drain();
            }
        }
    }
    let mut timeline = registry.timeline(&[ID], 50..66).unwrap();
    let stream = timeline.streams().next().unwrap();
    assert!(stream.authorized && stream.started);
    assert_eq!(stream.retained, 56..64);
    assert_eq!(stream.buffered_frames, 6);
    assert_eq!(
        stream.gaps,
        [
            Gap {
                kind: GapKind::Expired,
                frames: 50..56
            },
            Gap {
                kind: GapKind::Dropped,
                frames: 60..62
            },
            Gap {
                kind: GapKind::Unavailable,
                frames: 64..66
            },
        ]
    );
    timeline.select(ID, 55..63, Snap::Blocks).unwrap();
    assert_eq!(timeline.selection().unwrap().frames(), 54..64);
    timeline.trim(55..63).unwrap();
    assert!(timeline.trim(54..63).is_err());
    let offer = timeline.export_offer().unwrap();
    let mut session = registry.session(ID).unwrap();
    let (_, worker) = session.split();
    let (worker, plan) = worker.prepare_timeline_export(offer).unwrap();
    let mut export = plan.allocate().unwrap();
    assert!(export.copy_next(worker).unwrap());
    let directory =
        std::env::temp_dir().join(format!("xyn-recall-timeline-{}", std::process::id()));
    fs::create_dir(&directory).unwrap();
    let report = export
        .seal(worker)
        .unwrap()
        .write(&directory, OsStr::new("clip.wav"), WavFormat::Float32)
        .unwrap();
    let wav = fs::read(directory.join("clip.wav")).unwrap();
    fs::remove_dir_all(&directory).unwrap();
    assert_eq!(report.frames, 8);
    assert_eq!(
        report.gaps,
        [
            Gap {
                kind: GapKind::Expired,
                frames: 55..56
            },
            Gap {
                kind: GapKind::Dropped,
                frames: 60..62
            },
        ]
    );
    assert_eq!(&wav[56..60], &0f32.to_le_bytes());
    assert_eq!(worker.stats().overwritten_frames, 4);
}

#[test]
fn sampler_asset_hashes_the_published_wav() {
    let mut registry = PolicyRegistry::<2>::new(1 << 20, 8);
    registry
        .register(
            Descriptor {
                id: ID,
                class: SourceClass::Instrument,
            },
            config(48_000),
        )
        .unwrap();
    registry.start(ID, 0).unwrap();
    {
        let mut session = registry.session(ID).unwrap();
        session.push(0, &[0.5, -0.5]);
        session.worker().drain();
    }
    let mut timeline = registry.timeline(&[ID], 50..52).unwrap();
    timeline.select(ID, 51..52, Snap::Exact).unwrap();
    let mut session = registry.session(ID).unwrap();
    let (_, worker) = session.split();
    let (worker, plan) = worker
        .prepare_timeline_export(timeline.export_offer().unwrap())
        .unwrap();
    let mut export = plan.allocate().unwrap();
    assert!(export.copy_next(worker).unwrap());
    let directory = std::env::temp_dir().join(format!("xyn-recall-sampler-{}", std::process::id()));
    fs::create_dir(&directory).unwrap();
    let sampler = export
        .seal(worker)
        .unwrap()
        .write_for_sampler(&directory, OsStr::new("asset.wav"))
        .unwrap();
    let wav = fs::read(directory.join("asset.wav")).unwrap();
    fs::remove_dir_all(&directory).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(sampler.sha256, format!("{:x}", Sha256::digest(&wav)));
    assert_eq!(
        (sampler.report.sample_rate, sampler.report.frames),
        (48_000, 1)
    );
    assert_eq!(&wav[44..], &[0, 0, 192, 0]);
}

#[test]
fn unauthorized_and_withheld_ranges_have_no_offer_and_stale_offers_are_rechecked() {
    let mut registry = PolicyRegistry::<2>::new(1 << 20, 8);
    let grant = registry
        .register(
            Descriptor {
                id: ID,
                class: SourceClass::Microphone,
            },
            config(8),
        )
        .unwrap();
    let mut timeline = registry.timeline(&[ID], 50..56).unwrap();
    let stream = timeline.streams().next().unwrap();
    assert!(!stream.authorized && !stream.started);
    timeline.select(ID, 50..52, Snap::Exact).unwrap();
    assert!(timeline.export_offer().is_none());

    grant.grant(0, Some(2)).unwrap();
    registry.start(ID, 0).unwrap();
    {
        let mut session = registry.session(ID).unwrap();
        assert_eq!(session.push(1, &[0.5; 2]), PushOutcome::Queued);
        session.worker().drain();
        assert_eq!(session.push(2, &[0.5; 2]), PushOutcome::PermissionDenied);
        session.worker().drain();
    }
    grant.grant(2, None).unwrap();
    let mut timeline = registry.timeline(&[ID], 50..56).unwrap();
    timeline.select(ID, 50..54, Snap::Exact).unwrap();
    assert!(timeline.export_offer().is_none());
    timeline.trim(50..52).unwrap();
    let offer = timeline.export_offer().unwrap();
    grant.revoke(3);
    let mut session = registry.session(ID).unwrap();
    let (_, worker) = session.split();
    assert!(matches!(
        worker.prepare_timeline_export(offer),
        Err(Error::Unauthorized)
    ));
    grant.grant(3, None).unwrap();
    session.clear();
    let (_, worker) = session.split();
    assert!(matches!(
        worker.prepare_timeline_export(offer),
        Err(Error::StaleSelection)
    ));
}
