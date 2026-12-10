use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use xyn_meter::{Config, Meter, MeterBus};

fn benchmark(c: &mut Criterion) {
    let mut group = c.benchmark_group("cloud-only/meter-stereo-48000");
    for frames in [64, 256, 1024] {
        let samples: Vec<_> = (0..frames)
            .flat_map(|frame| [0.125 * (frame as f32 * std::f32::consts::TAU / 64.0).sin(); 2])
            .collect();
        let (mut meter, _) = Meter::new(Config {
            sample_rate: 48_000,
            channels: 2,
            max_block_frames: frames,
            rms_window_frames: 4800,
            peak_hold_frames: 4800,
            peak_release_db_per_second: 20.0,
        })
        .unwrap();
        group.bench_with_input(BenchmarkId::from_parameter(frames), &frames, |b, _| {
            b.iter(|| meter.process(black_box(&samples)).unwrap());
        });
    }
    group.finish();
}

fn meter_bus(c: &mut Criterion) {
    let mut group = c.benchmark_group("cloud-only/meter-bus-stereo-48000");
    for frames in [64, 128, 1024] {
        let samples: Vec<_> = (0..frames)
            .map(|frame| 0.125 * (frame as f32 * std::f32::consts::TAU / 64.0).sin())
            .collect();
        let (mut producer, _consumer) = MeterBus::prepare(1, 2, 48_000).unwrap();
        let block = [samples.as_slice(), samples.as_slice()];
        group.bench_with_input(BenchmarkId::from_parameter(frames), &frames, |b, _| {
            b.iter(|| producer.push(0, black_box(&block)).unwrap());
        });
    }
    group.finish();
}

criterion_group!(benches, benchmark, meter_bus);
criterion_main!(benches);
