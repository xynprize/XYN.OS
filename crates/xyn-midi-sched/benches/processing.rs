use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use xyn_midi_sched::{
    Event, LoopRegion, Message, Meter, ScheduledEvent, Scheduler, TempoMap, TempoPoint,
};

fn scheduler() -> Scheduler {
    let tempo = TempoMap::new(
        48_000,
        vec![TempoPoint {
            tick: 0,
            micros_per_quarter: 500_000,
            meter: Meter {
                numerator: 4,
                denominator: 4,
            },
        }],
    )
    .unwrap();
    let events = (0..960)
        .step_by(4)
        .flat_map(|tick| {
            [
                Event {
                    tick,
                    message: Message::NoteOn {
                        channel: 0,
                        key: 60,
                        velocity: 90,
                    },
                },
                Event {
                    tick: tick + 2,
                    message: Message::NoteOff {
                        channel: 0,
                        key: 60,
                        velocity: 0,
                    },
                },
            ]
        })
        .collect();
    let mut scheduler = Scheduler::new(tempo, events, 480).unwrap();
    scheduler
        .set_loop(Some(LoopRegion {
            start_tick: 0,
            end_tick: 960,
        }))
        .unwrap();
    scheduler.play();
    scheduler
}

fn benchmark(c: &mut Criterion) {
    let mut group = c.benchmark_group("cloud-only/midi-sched-48000");
    for frames in [64, 256, 1024] {
        let mut scheduler = scheduler();
        let mut clock = 0;
        let mut output = [ScheduledEvent::default(); 64];
        group.bench_with_input(BenchmarkId::from_parameter(frames), &frames, |b, _| {
            b.iter(|| {
                let report = scheduler.process_block(clock, frames, &mut output).unwrap();
                black_box(&output[..report.written]);
                clock += frames as u64;
            });
        });
    }
    group.finish();
}

criterion_group!(benches, benchmark);
criterion_main!(benches);
