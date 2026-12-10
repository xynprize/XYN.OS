use xyn_recall::{
    BudgetError, CapturePool, CaptureStats, Disconnect, GapKind, PushOutcome, RangeError, Segment,
    SourceConfig, WrongProducer,
};

fn config(sample_rate: u32) -> SourceConfig {
    SourceConfig {
        sample_rate,
        channels: 2,
        seconds: 1,
        queue_blocks: 2,
        first_frame: 100,
    }
}

#[test]
fn documented_budget_figures_and_aggregate_cap() {
    let config = SourceConfig::default();
    let stereo = CapturePool::allocation::<256>(config).unwrap();
    assert_eq!(config.seconds, 300);
    assert_eq!(stereo.bytes_per_second, 384_000);
    assert_eq!(stereo.audio_bytes, 115_200_000);
    assert_eq!(4 * stereo.audio_bytes, 460_800_000);
    assert!(4 * stereo.total_bytes() < xyn_recall::DEFAULT_CAP_BYTES);
    assert!(stereo.overhead_bytes > config.queue_blocks * 256 * size_of::<f32>());

    let mono = CapturePool::allocation::<128>(SourceConfig {
        channels: 1,
        ..config
    })
    .unwrap();
    assert_eq!(mono.audio_bytes, stereo.audio_bytes / 2);

    let small = self::config(5);
    let bytes = CapturePool::allocation::<4>(small).unwrap().total_bytes();
    let too_small = CapturePool::new(bytes - 1);
    assert_eq!(
        too_small.add_source::<4>(small).unwrap_err(),
        BudgetError::ExceedsCap {
            requested_bytes: bytes,
            reserved_bytes: 0,
            cap_bytes: bytes - 1
        },
    );
    let pool = CapturePool::new(bytes * 2);
    let (producer, worker) = pool.add_source::<4>(small).unwrap();
    let second = pool.add_source::<4>(small).unwrap();
    assert_eq!(pool.reserved_bytes(), bytes * 2);
    assert_eq!(
        pool.add_source::<4>(small).unwrap_err(),
        BudgetError::ExceedsCap {
            requested_bytes: bytes,
            reserved_bytes: bytes * 2,
            cap_bytes: bytes * 2
        },
    );
    drop(worker);
    assert_eq!(pool.reserved_bytes(), bytes * 2);
    drop(producer);
    assert_eq!(pool.reserved_bytes(), bytes);
    drop(second);
    assert_eq!(pool.reserved_bytes(), 0);
    assert!(pool.add_source::<4>(small).is_ok());
}

#[test]
fn rejects_invalid_geometry_and_arithmetic_overflow() {
    let base = config(4);
    for (input, expected) in [
        (
            SourceConfig {
                sample_rate: 0,
                ..base
            },
            BudgetError::ZeroSampleRate,
        ),
        (
            SourceConfig {
                channels: 0,
                ..base
            },
            BudgetError::InvalidChannelCount,
        ),
        (
            SourceConfig {
                channels: 3,
                ..base
            },
            BudgetError::InvalidChannelCount,
        ),
        (
            SourceConfig { seconds: 0, ..base },
            BudgetError::ZeroDuration,
        ),
        (
            SourceConfig {
                queue_blocks: 0,
                ..base
            },
            BudgetError::ZeroQueueCapacity,
        ),
        (
            SourceConfig {
                queue_blocks: usize::MAX,
                ..base
            },
            BudgetError::SizeOverflow,
        ),
        (
            SourceConfig {
                sample_rate: u32::MAX,
                seconds: u32::MAX,
                ..base
            },
            BudgetError::SizeOverflow,
        ),
    ] {
        assert_eq!(CapturePool::allocation::<4>(input), Err(expected));
    }
    assert_eq!(
        CapturePool::allocation::<0>(base),
        Err(BudgetError::InvalidBlockSize)
    );
    assert_eq!(
        CapturePool::allocation::<3>(base),
        Err(BudgetError::InvalidBlockSize)
    );
}

#[test]
fn wraps_without_mixing_audio_and_clips_partial_stereo_blocks() {
    // Two frames per block and five frames retained, so the oldest block is partial.
    let (mut tx, mut rx) = CapturePool::default().add_source::<4>(config(5)).unwrap();
    for samples in [
        [0., 1., 2., 3.],
        [4., 5., 6., 7.],
        [8., 9., 10., 11.],
        [12., 13., 14., 15.],
        [16., 17., 18., 19.],
    ] {
        assert_eq!(tx.push(&samples), PushOutcome::Queued);
        rx.drain();
    }
    assert_eq!(
        rx.read_frames(104..109).unwrap().collect::<Vec<_>>(),
        [
            Segment::Gap {
                kind: GapKind::Expired,
                frames: 104..105
            },
            Segment::Audio {
                sequence: 2,
                frames: 105..106,
                samples: &[10., 11.]
            },
            Segment::Audio {
                sequence: 3,
                frames: 106..108,
                samples: &[12., 13., 14., 15.]
            },
            Segment::Audio {
                sequence: 4,
                frames: 108..109,
                samples: &[16., 17.]
            },
        ]
    );
    assert_eq!(
        rx.read_sequences(0..2).unwrap().collect::<Vec<_>>(),
        [Segment::Gap {
            kind: GapKind::Expired,
            frames: 100..104
        }]
    );
    assert_eq!(rx.stats().overwritten_frames, 5);
    rx.drain();
    assert_eq!(rx.stats().overwritten_frames, 5);
}

#[test]
fn reports_interior_and_trailing_drops_and_expires_only_captured_frames() {
    let (mut tx, mut rx) = CapturePool::default().add_source::<4>(config(9)).unwrap();
    assert_eq!(tx.push(&[1.; 4]), PushOutcome::Queued);
    assert_eq!(tx.push(&[2.; 4]), PushOutcome::Queued);
    assert_eq!(tx.push(&[3.; 4]), PushOutcome::QueueFull);
    assert_eq!(tx.push(&[4.; 4]), PushOutcome::QueueFull);
    rx.drain();
    assert_eq!(
        rx.read_sequences(2..4).unwrap().collect::<Vec<_>>(),
        [Segment::Gap {
            kind: GapKind::Dropped,
            frames: 104..108
        }]
    );

    assert_eq!(tx.push(&[5.; 4]), PushOutcome::Queued);
    rx.drain();
    assert_eq!(
        rx.read_frames(103..111).unwrap().collect::<Vec<_>>(),
        [
            Segment::Audio {
                sequence: 1,
                frames: 103..104,
                samples: &[2.; 2]
            },
            Segment::Gap {
                kind: GapKind::Dropped,
                frames: 104..108
            },
            Segment::Audio {
                sequence: 4,
                frames: 108..110,
                samples: &[5.; 4]
            },
            Segment::Gap {
                kind: GapKind::Unavailable,
                frames: 110..111
            },
        ]
    );
    assert_eq!(
        rx.stats(),
        CaptureStats {
            dropped_blocks: 2,
            dropped_frames: 4,
            overwritten_frames: 1
        }
    );

    for _ in 0..7 {
        tx.push(&[6.; 4]);
        rx.drain();
    }
    assert_eq!(
        rx.stats(),
        CaptureStats {
            dropped_blocks: 2,
            dropped_frames: 4,
            overwritten_frames: 11
        }
    );
}

#[test]
fn pause_freezes_clock_and_clear_discards_pending_blocks_and_disclosures() {
    let pool = CapturePool::default();
    let (mut tx, mut rx) = pool.add_source::<4>(config(2)).unwrap();
    let reserved = pool.reserved_bytes();
    tx.push(&[1.; 4]);
    tx.set_paused(true);
    assert_eq!(tx.push(&[9.; 4]), PushOutcome::Paused);
    rx.drain();
    assert_eq!(
        rx.read_sequences(0..2).unwrap().collect::<Vec<_>>(),
        [
            Segment::Audio {
                sequence: 0,
                frames: 100..102,
                samples: &[1.; 4]
            },
            Segment::Gap {
                kind: GapKind::Unavailable,
                frames: 102..104
            },
        ]
    );
    tx.set_paused(false);
    assert_eq!(tx.push(&[2.; 4]), PushOutcome::Queued);
    assert_eq!(tx.push(&[3.; 4]), PushOutcome::Queued);
    assert_eq!(tx.push(&[4.; 4]), PushOutcome::QueueFull);
    rx.drain();
    assert_eq!(rx.stats().dropped_blocks, 1);
    tx.push(&[5.; 4]);
    tx.set_paused(true);

    let measured = allocation_counter::measure(|| rx.clear(&mut tx).unwrap());
    assert_eq!(measured.count_total, 0);
    assert_eq!(measured.count_current, 0);
    rx.drain();
    assert_eq!(pool.reserved_bytes(), reserved);
    assert_eq!(rx.stats(), CaptureStats::default());
    assert_eq!(
        rx.read_sequences(0..1).unwrap().collect::<Vec<_>>(),
        [Segment::Gap {
            kind: GapKind::Unavailable,
            frames: 100..102
        }]
    );
    assert_eq!(tx.push(&[9.; 4]), PushOutcome::Paused);
    tx.set_paused(false);
    tx.push(&[7.; 4]);
    rx.drain();
    assert_eq!(
        rx.read_sequences(0..1).unwrap().collect::<Vec<_>>(),
        [Segment::Audio {
            sequence: 0,
            frames: 100..102,
            samples: &[7.; 4]
        }]
    );

    let (mut unrelated, _) = pool.add_source::<4>(config(2)).unwrap();
    assert_eq!(rx.clear(&mut unrelated), Err(WrongProducer));
}

#[test]
fn disconnect_marks_the_exact_boundary_even_after_queue_loss() {
    let (mut tx, mut rx) = CapturePool::default().add_source::<4>(config(10)).unwrap();
    tx.push(&[1.; 4]);
    tx.push(&[2.; 4]);
    tx.push(&[3.; 4]);
    tx.disconnect();
    assert_eq!(tx.push(&[4.; 4]), PushOutcome::Disconnected);
    rx.drain();
    let read = rx.read_sequences(2..4).unwrap();
    let marker = Disconnect {
        sequence: 3,
        frame: 106,
    };
    assert_eq!(rx.disconnect_marker(), Some(marker));
    assert_eq!(read.disconnect, Some(marker));
    assert_eq!(
        read.collect::<Vec<_>>(),
        [
            Segment::Gap {
                kind: GapKind::Dropped,
                frames: 104..106
            },
            Segment::Gap {
                kind: GapKind::Unavailable,
                frames: 106..108
            },
        ]
    );
    rx.clear(&mut tx).unwrap();
    assert_eq!(
        rx.disconnect_marker(),
        Some(Disconnect {
            sequence: 0,
            frame: 100
        })
    );
    assert_eq!(tx.push(&[5.; 4]), PushOutcome::Disconnected);

    let (mut tx, mut rx) = CapturePool::default().add_source::<4>(config(10)).unwrap();
    tx.push(&[1.; 4]);
    drop(tx);
    rx.drain();
    assert_eq!(
        rx.disconnect_marker(),
        Some(Disconnect {
            sequence: 1,
            frame: 102
        })
    );
}

#[test]
fn validates_clock_limits_and_mono_geometry() {
    let config = SourceConfig {
        channels: 1,
        first_frame: u64::MAX - 2,
        ..config(4)
    };
    let (mut tx, mut rx) = CapturePool::default().add_source::<2>(config).unwrap();
    assert_eq!(tx.push(&[0.25, 0.5]), PushOutcome::Queued);
    assert_eq!(tx.push(&[0.75, 1.]), PushOutcome::ClockExhausted);
    rx.drain();
    assert_eq!(
        rx.read_frames(u64::MAX - 1..u64::MAX)
            .unwrap()
            .collect::<Vec<_>>(),
        [Segment::Audio {
            sequence: 0,
            frames: u64::MAX - 1..u64::MAX,
            samples: &[0.5]
        }]
    );
    assert_eq!(
        rx.read_sequences(0..2).unwrap_err(),
        RangeError::ClockOverflow
    );
    let first = config.first_frame;
    assert_eq!(
        rx.read_frames(first..first - 1).unwrap_err(),
        RangeError::Reversed
    );
    drop(rx);
    assert_eq!(tx.push(&[0.; 2]), PushOutcome::Disconnected);
}

#[test]
fn concurrent_drain_counts_every_attempt_once() {
    use std::{sync::Barrier, thread};
    const ATTEMPTS: u64 = 10_000;
    let config = SourceConfig {
        channels: 1,
        ..config(20_000)
    };
    let (mut tx, mut rx) = CapturePool::default().add_source::<1>(config).unwrap();
    let barrier = Barrier::new(2);
    let full = thread::scope(|scope| {
        let producer = scope.spawn(|| {
            let mut full = 0;
            barrier.wait();
            for i in 0..ATTEMPTS {
                match tx.push(&[i as f32]) {
                    PushOutcome::Queued => {}
                    PushOutcome::QueueFull => full += 1,
                    other => panic!("unexpected outcome: {other:?}"),
                }
            }
            tx.disconnect();
            full
        });
        barrier.wait();
        while !producer.is_finished() {
            rx.drain();
            thread::yield_now();
        }
        producer.join().unwrap()
    });
    rx.drain();
    assert_eq!(rx.disconnect_marker().unwrap().sequence, ATTEMPTS);
    assert!(full < ATTEMPTS);
    assert_eq!(rx.stats().dropped_blocks, full);
    assert_eq!(rx.stats().dropped_frames, full);
    let mut gaps = 0;
    for segment in rx.read_sequences(0..ATTEMPTS).unwrap() {
        match segment {
            Segment::Audio {
                sequence, samples, ..
            } => assert_eq!(samples, &[sequence as f32]),
            Segment::Gap {
                kind: GapKind::Dropped,
                frames,
            } => gaps += frames.end - frames.start,
            Segment::Gap { kind, .. } => panic!("unexpected gap: {kind:?}"),
        }
    }
    assert_eq!(gaps, full);
}

#[test]
fn producer_push_never_allocates_or_frees() {
    let (mut tx, _rx) = CapturePool::default()
        .add_source::<4>(SourceConfig {
            queue_blocks: 1,
            ..config(4)
        })
        .unwrap();
    let queued = allocation_counter::measure(|| {
        assert_eq!(tx.push(&[0.5; 4]), PushOutcome::Queued);
    });
    let full = allocation_counter::measure(|| {
        assert_eq!(tx.push(&[0.5; 4]), PushOutcome::QueueFull);
    });
    for (path, counts) in [("queued", queued), ("full", full)] {
        assert_eq!(counts.count_total, 0, "{path} allocations");
        // With zero allocations, any free makes the net count negative.
        assert_eq!(counts.count_current, 0, "{path} frees");
    }
}
