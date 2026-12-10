use xyn_midi_sched::{
    Error, Event, LoopRegion, Message, Meter, ScheduledEvent, Scheduler, TempoMap, TempoPoint,
};

const RATE: u32 = 48_000;
const METER: Meter = Meter {
    numerator: 4,
    denominator: 4,
};

fn point(tick: u64, micros_per_quarter: u32) -> TempoPoint {
    TempoPoint {
        tick,
        micros_per_quarter,
        meter: METER,
    }
}

fn scheduler(events: Vec<Event>) -> Scheduler {
    let map = TempoMap::new(RATE, vec![point(0, 500_000)]).unwrap();
    let mut scheduler = Scheduler::new(map, events, 100).unwrap();
    scheduler.play();
    scheduler
}

fn on(tick: u64, key: u8) -> Event {
    Event {
        tick,
        message: Message::NoteOn {
            channel: 0,
            key,
            velocity: 96,
        },
    }
}

fn off(tick: u64, key: u8) -> Event {
    Event {
        tick,
        message: Message::NoteOff {
            channel: 0,
            key,
            velocity: 0,
        },
    }
}

fn cc(tick: u64, controller: u8, value: u8) -> Event {
    Event {
        tick,
        message: Message::ControlChange {
            channel: 0,
            controller,
            value,
        },
    }
}

#[test]
fn tempo_change_frames_and_meter_match_closed_form() {
    let shifted = TempoPoint {
        meter: Meter {
            numerator: 7,
            denominator: 8,
        },
        ..point(960, 750_000)
    };
    let map = TempoMap::new(RATE, vec![point(0, 500_000), shifted, point(1921, 333_333)]).unwrap();
    assert_eq!(map.sample_rate(), RATE);
    for (tick, frame) in [
        (0, 0),
        (959, 23975),
        (960, 24000),
        (961, 24038),
        (1920, 60000),
        (1921, 60038),
    ] {
        assert_eq!(map.frame_at(tick).unwrap(), frame);
    }
    assert_eq!(map.meter_at(959), METER);
    assert_eq!(map.meter_at(960), shifted.meter);
    let mut scheduler = Scheduler::new(map, vec![on(959, 60), off(961, 60)], 2).unwrap();
    scheduler.seek(23970);
    scheduler.play();
    let mut out = [ScheduledEvent::default(); 4];
    assert_eq!(scheduler.process_block(0, 70, &mut out).unwrap().written, 2);
    assert_eq!(out[0].offset, 5);
    assert_eq!(out[1].offset, 68);
}

#[test]
fn fractional_segments_keep_exact_timing_after_a_day_and_seek_jumps_to_end() {
    let end = 165_888_000; // 24 hours at 120 BPM.
    let mut markers = vec![point(0, 500_003)];
    markers.extend((1..=1000).map(|i| point(i * 113 + 1, 500_003)));
    let map = TempoMap::new(RATE, markers).unwrap();
    let expected = 4_147_224_883;
    assert_eq!(map.frame_at(end).unwrap(), expected);
    let mut scheduler = Scheduler::new(map, vec![on(end, 60), off(end + 1, 60)], 2).unwrap();
    scheduler.seek(expected - 2);
    scheduler.play();
    let mut out = [ScheduledEvent::default(); 4];
    let count = scheduler.process_block(0, 40, &mut out).unwrap().written;
    assert_eq!(count, 2);
    assert_eq!(out[0].offset, 2);
    assert_eq!(out[1].offset, 27);
}

#[test]
fn block_sizes_preserve_absolute_offsets_and_same_sample_release_order() {
    let events = [
        on(0, 60),
        on(4, 61),
        cc(4, 10, 75),
        off(4, 60),
        on(4, 62),
        Event {
            tick: 8,
            message: Message::NoteOn {
                channel: 0,
                key: 61,
                velocity: 0,
            },
        },
        off(8, 62),
    ];
    let run = |block: usize| {
        let mut scheduler = scheduler(events.to_vec());
        let mut events = Vec::new();
        let mut out = [ScheduledEvent::default(); 16];
        for start in (0..251).step_by(block) {
            let report = scheduler
                .process_block(start as u64, block.min(251 - start), &mut out)
                .unwrap();
            events.extend(
                out[..report.written]
                    .iter()
                    .map(|event| (start + event.offset, event.message)),
            );
        }
        events
    };
    let expected = run(1);
    for size in [7, 25, 64, 100, 256] {
        assert_eq!(run(size), expected);
    }
    assert_eq!(
        expected,
        [
            (0, on(0, 60).message),
            (100, cc(4, 10, 75).message),
            (100, off(4, 60).message),
            (100, on(4, 61).message),
            (100, on(4, 62).message),
            (200, off(8, 61).message),
            (200, off(8, 62).message),
        ]
    );
}

#[test]
fn loop_flushes_spanning_notes_at_wrap_including_block_edge() {
    let mut s = scheduler(vec![on(3, 60), on(4, 61), off(8, 60), off(9, 61)]);
    s.set_loop(Some(LoopRegion {
        start_tick: 2,
        end_tick: 6,
    }))
    .unwrap();
    let mut out = [ScheduledEvent::default(); 16];
    let first = s.process_block(0, 150, &mut out).unwrap();
    assert_eq!(first.written, 2);
    assert_eq!(out[0].offset, 75);
    assert_eq!(out[1].offset, 100);
    let looped = s.process_block(150, 110, &mut out).unwrap();
    assert_eq!(looped.written, 6);
    let actual: Vec<_> = out[..looped.written]
        .iter()
        .map(|item| (item.offset, item.message))
        .collect();
    assert_eq!(
        actual,
        [
            (0, off(0, 60).message),
            (0, off(0, 61).message),
            (25, on(0, 60).message),
            (50, on(0, 61).message),
            (100, off(0, 60).message),
            (100, off(0, 61).message),
        ]
    );
    assert_eq!(s.playhead(), 60);
}

#[test]
fn seeks_and_stop_release_sounding_notes_and_pedal_in_the_same_block() {
    let mut s = scheduler(vec![
        cc(0, 64, 127),
        on(0, 60),
        on(1, 61),
        off(2, 61),
        on(6, 62),
        off(10, 60),
    ]);
    let mut out = [ScheduledEvent::default(); 8];
    assert_eq!(s.process_block(0, 60, &mut out).unwrap().written, 4);
    s.seek_tick(6).unwrap();
    let report = s.process_block(60, 10, &mut out).unwrap();
    assert_eq!(report.written, 3);
    assert_eq!(
        [out[0], out[1], out[2]].map(|item| (item.offset, item.message)),
        [
            (0, off(0, 60).message),
            (0, cc(0, 64, 0).message),
            (0, on(0, 62).message)
        ]
    );
    s.stop();
    assert_eq!(s.process_block(70, 5, &mut out).unwrap().written, 1);
    assert_eq!(
        out[0],
        ScheduledEvent {
            offset: 0,
            message: off(0, 62).message
        }
    );
    assert_eq!(s.process_block(75, 5, &mut out).unwrap().written, 0);
}

#[test]
fn output_budget_drops_new_starts_but_preserves_real_releases() {
    let mut s = scheduler(vec![
        on(0, 60),
        on(0, 61),
        off(1, 60),
        on(1, 62),
        off(2, 61),
        off(3, 62),
    ]);
    let mut out = [ScheduledEvent::default(); 1];
    let first = s.process_block(0, 25, &mut out).unwrap();
    assert_eq!(first.written, 1);
    assert_eq!(first.dropped_note_ons, 1);
    assert_eq!(out[0].message, on(0, 60).message);
    let second = s.process_block(25, 25, &mut out).unwrap();
    assert_eq!(second.written, 1);
    assert_eq!(second.dropped_note_ons, 1);
    assert_eq!(out[0].message, off(1, 60).message);
    assert_eq!(s.process_block(50, 50, &mut out).unwrap().written, 0);
    assert_eq!(s.total_dropped_note_ons(), 2);
}

#[test]
fn mandatory_buffer_error_preserves_state_for_retry() {
    let mut s = scheduler(vec![on(0, 60), on(0, 61)]);
    let mut out = [ScheduledEvent::default(); 2];
    assert_eq!(s.process_block(0, 5, &mut out).unwrap().written, 2);
    s.stop();
    assert_eq!(
        s.process_block(5, 5, &mut out[..1]),
        Err(Error::InsufficientOutput {
            required: 2,
            available: 1
        })
    );
    assert_eq!(s.process_block(5, 5, &mut out).unwrap().written, 2);
    assert_eq!(
        out.map(|item| item.message),
        [off(0, 60).message, off(0, 61).message]
    );
    let map = TempoMap::new(RATE, vec![point(0, 500_000)]).unwrap();
    assert!(matches!(
        Scheduler::new(map, vec![on(0, 60)], 0),
        Err(Error::EventCapacity)
    ));
}

#[test]
fn allocation_counter_covers_loop_wrap_seek_and_stop() {
    let mut s = scheduler(vec![
        on(0, 60),
        cc(0, 64, 127),
        on(2, 62),
        off(8, 60),
        off(9, 62),
    ]);
    s.set_loop(Some(LoopRegion {
        start_tick: 0,
        end_tick: 4,
    }))
    .unwrap();
    let mut out = [ScheduledEvent::default(); 16];
    let usage = allocation_counter::measure(|| {
        for i in 0..100 {
            std::hint::black_box(s.process_block(i * 64, 64, &mut out).unwrap());
        }
        s.seek_tick(2).unwrap();
        std::hint::black_box(s.process_block(6400, 64, &mut out).unwrap());
        s.stop();
        assert!(s.process_block(6464, 64, &mut out).is_ok());
    });
    assert_eq!(usage.count_total, 0, "{usage:?}");
    assert_eq!(usage.bytes_total, 0, "{usage:?}");
    assert_eq!(usage.count_current, 0, "{usage:?}");
    assert_eq!(usage.bytes_current, 0, "{usage:?}");
}

#[test]
fn all_notes_off_breaks_pairing_across_seeks() {
    let mut s = scheduler(vec![on(0, 60), cc(4, 123, 0), on(8, 60), off(12, 60)]);
    s.seek_tick(8).unwrap();
    let mut out = [ScheduledEvent::default(); 4];
    assert_eq!(s.process_block(0, 101, &mut out).unwrap().written, 2);
    assert_eq!(out[1].message, off(12, 60).message);

    let mut s = scheduler(vec![on(0, 60), cc(4, 123, 0)]);
    assert_eq!(s.process_block(0, 101, &mut out).unwrap().written, 2);
    assert_eq!(out[1].message, cc(4, 123, 0).message);
    s.stop();
    assert_eq!(s.process_block(101, 1, &mut out).unwrap().written, 0);
}

#[test]
fn same_sample_controller_precedes_its_release() {
    let mut s = scheduler(vec![on(0, 60), on(4, 61), cc(4, 64, 127), off(4, 60)]);
    let mut out = [ScheduledEvent::default(); 8];
    assert_eq!(s.process_block(0, 101, &mut out).unwrap().written, 4);
    assert_eq!(
        [out[1], out[2], out[3]].map(|event| event.message),
        [
            cc(4, 64, 127).message,
            off(4, 60).message,
            on(4, 61).message
        ]
    );
}

#[test]
fn pending_release_allows_start_with_a_free_output_slot() {
    let mut s = scheduler(vec![on(0, 60), on(0, 61), on(4, 62), off(5, 60)]);
    let mut out = [ScheduledEvent::default(); 2];
    assert_eq!(s.process_block(0, 100, &mut out).unwrap().written, 2);
    let next = s.process_block(100, 50, &mut out).unwrap();
    assert_eq!(next.dropped_note_ons, 0);
    assert_eq!(next.written, 2);
    assert_eq!(
        out.map(|event| (event.offset, event.message)),
        [(0, on(4, 62).message), (25, off(5, 60).message)]
    );
    s.stop();
    assert_eq!(s.process_block(150, 1, &mut out).unwrap().written, 2);
}

#[test]
fn channel_clear_before_wrap_needs_no_individual_release_slots() {
    let mut s = scheduler(vec![on(0, 60), on(4, 61), cc(8, 123, 0)]);
    s.set_loop(Some(LoopRegion {
        start_tick: 0,
        end_tick: 12,
    }))
    .unwrap();
    let mut out = [ScheduledEvent::default(); 3];
    assert_eq!(s.process_block(0, 100, &mut out).unwrap().written, 1);
    let report = s.process_block(100, 201, &mut out).unwrap();
    assert_eq!(report.written, 3);
    assert_eq!(report.dropped_note_ons, 0);
    assert_eq!(
        out.map(|event| (event.offset, event.message)),
        [
            (0, on(4, 61).message),
            (100, cc(8, 123, 0).message),
            (200, on(0, 60).message)
        ]
    );
}

#[test]
fn channel_clear_credits_prior_notes_without_double_counting_offs() {
    let other = Event {
        tick: 4,
        message: Message::NoteOn {
            channel: 1,
            key: 62,
            velocity: 96,
        },
    };
    let mut slots = [ScheduledEvent::default(); 2];
    let mut s = scheduler(vec![on(0, 60), on(0, 61), other, cc(5, 123, 0)]);
    assert_eq!(s.process_block(0, 100, &mut slots).unwrap().written, 2);
    let block = s.process_block(100, 50, &mut slots).unwrap();
    assert_eq!((block.written, block.dropped_note_ons), (2, 0));
    assert_eq!(
        slots.map(|event| event.message),
        [other.message, cc(5, 123, 0).message]
    );

    let mut s = scheduler(vec![
        on(0, 60),
        on(0, 61),
        off(4, 60),
        cc(5, 123, 0),
        on(6, 62),
    ]);
    let mut slots = [ScheduledEvent::default(); 3];
    assert_eq!(s.process_block(0, 100, &mut slots).unwrap().written, 2);
    let block = s.process_block(100, 51, &mut slots).unwrap();
    assert_eq!((block.written, block.dropped_note_ons), (3, 0));
    assert_eq!(
        slots.map(|event| event.message),
        [off(4, 60).message, cc(5, 123, 0).message, on(6, 62).message]
    );
}
