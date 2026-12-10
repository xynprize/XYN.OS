use std::{sync::mpsc, thread, time::Duration};

use xyn_meter::{ChannelReading, MeterBus, MeterError, MeterFrame};

#[test]
fn block_metrics_and_slot_reuse() {
    let (mut producer, mut consumer) = MeterBus::prepare(3, 2, 48_000).unwrap();
    assert_eq!(consumer.latest(0), None);
    assert!(consumer.drain_changed().is_empty());
    producer
        .push(1, &[&[0.0, -0.5, 0.5, 1.0], &[0.0; 4]])
        .unwrap();

    let first = consumer.latest(1).unwrap();
    assert_eq!(first.sequence, 1);
    assert_eq!(first.channel_count, 2);
    let left = first.channels[0];
    assert_eq!(left.sample_peak, 1.0);
    assert_eq!(left.clip_count, 1);
    assert!((left.rms - (1.5_f64 / 4.0).sqrt()).abs() < 1e-12);
    assert!(left.true_peak >= 1.0);
    assert_eq!(first.channels[1], ChannelReading::default());

    producer.push(1, &[&[0.25; 16], &[0.125; 16]]).unwrap();
    producer.push(2, &[&[0.0; 8], &[0.0; 8]]).unwrap();
    let updates = consumer.drain_changed();
    assert_eq!(
        updates
            .iter()
            .map(|u| (u.track_slot, u.sequence))
            .collect::<Vec<_>>(),
        [(1, 2), (2, 1)]
    );
    assert!(consumer.drain_changed().is_empty());

    assert_eq!(producer.clear(1).unwrap(), 3);
    assert_eq!(consumer.latest(1), None);
    let updates = consumer.drain_changed();
    assert_eq!(updates.len(), 1);
    assert_eq!(
        (updates[0].track_slot, updates[0].sequence, updates[0].frame),
        (1, 3, None)
    );
    producer.push(1, &[&[0.0; 16], &[0.0; 16]]).unwrap();
    let reused = consumer.latest(1).unwrap();
    assert_eq!(reused.sequence, 4);
    assert_eq!(reused.channels, [ChannelReading::default(); 2]);
}

#[test]
fn invalid_blocks_leave_measurement_and_history_intact() {
    assert!(MeterBus::prepare(0, 1, 48_000).is_err());
    assert!(MeterBus::prepare(1, 0, 48_000).is_err());
    assert!(MeterBus::prepare(1, 3, 48_000).is_err());
    assert!(MeterBus::prepare(1, 2, 1).is_err());
    let (mut producer, mut consumer) = MeterBus::prepare(2, 1, 96_000).unwrap();
    producer.push(0, &[&[1.0]]).unwrap();
    producer.push(1, &[&[1.0]]).unwrap();
    let frame = consumer.latest(0);
    assert_eq!(producer.push(0, &[]), Err(MeterError::InvalidBlock));
    assert_eq!(producer.push(0, &[&[]]), Err(MeterError::InvalidBlock));
    assert_eq!(producer.push(2, &[&[0.0]]), Err(MeterError::InvalidBlock));
    assert_eq!(
        producer.push(0, &[&[0.0, f32::NAN]]),
        Err(MeterError::NonFiniteSample)
    );
    assert_eq!(consumer.latest(0), frame);

    producer.push(0, &[&[0.0; 12]]).unwrap();
    producer.push(1, &[&[0.0; 12]]).unwrap();
    let block = consumer.latest(0).unwrap();
    assert_eq!(consumer.latest(1).unwrap(), block);
    assert_eq!(block.channels[0].sample_peak, 0.0);
    assert!(
        block.channels[0].true_peak > 0.0,
        "previous impulse leaves a FIR tail"
    );
    assert!(
        block.channels[0].true_peak < 1.0,
        "previous block's peak was reset"
    );
    assert_eq!(block.channels[1], ChannelReading::default());
}

fn verify_frame(frame: MeterFrame) {
    let value = frame.sequence as f64 / 65_536.0;
    let [left, right] = frame.channels;
    assert_eq!(frame.channel_count, 2);
    assert_eq!(left.sample_peak, value);
    assert_eq!(left.rms, value);
    assert_eq!(right.sample_peak, value * 0.5);
    assert_eq!(right.rms, value * 0.5);
    assert!((left.true_peak * 0.5 - right.true_peak).abs() < 1e-12);
}

#[test]
fn racing_reader_sees_complete_frames() {
    let (mut producer, mut consumer) = MeterBus::prepare(1, 2, 48_000).unwrap();
    thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for sequence in 1..=32_768 {
                let value = sequence as f32 / 65_536.0;
                producer
                    .push(0, &[&[value; 4], &[-value * 0.5; 4]])
                    .unwrap();
            }
        });
        let mut newest = 0;
        loop {
            if let Some(frame) = consumer.latest(0) {
                verify_frame(frame);
                assert!(frame.sequence >= newest);
                newest = frame.sequence;
            }
            if writer.is_finished() {
                break;
            }
        }
        writer.join().unwrap();
        let last = consumer.latest(0).unwrap();
        verify_frame(last);
        assert_eq!(last.sequence, 32_768);
    });
}

#[test]
fn stalled_reader_does_not_block_writer_or_allocate() {
    let (mut producer, mut consumer) = MeterBus::prepare(1, 2, 48_000).unwrap();
    let (sent, received) = mpsc::channel();
    let writer = thread::spawn(move || {
        let block = [&[0.9; 128][..], &[0.4; 128][..]];
        let usage = allocation_counter::measure(|| {
            for _ in 0..1024 {
                producer.push(0, &block).unwrap();
            }
            producer.clear(0).unwrap();
            producer.push(0, &block).unwrap();
        });
        sent.send(usage).unwrap();
    });
    let usage = received.recv_timeout(Duration::from_secs(10)).unwrap();
    writer.join().unwrap();
    assert_eq!(
        (
            usage.count_total,
            usage.count_current,
            usage.bytes_total,
            usage.bytes_current
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(consumer.latest(0).unwrap().sequence, 1026);
    assert_eq!(consumer.drain_changed().len(), 1);
}
