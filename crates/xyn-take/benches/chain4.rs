use std::{
    hint::black_box,
    time::{Duration, Instant},
};

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use xyn_take::{PushStatus, TakeOptions, TakeWriter};

const RATE: usize = 48_000;
const CHANNELS: usize = 2;

fn benchmark(c: &mut Criterion) {
    let samples: Vec<_> = (0..RATE)
        .flat_map(|i| [0.125 * (i as f32 * std::f32::consts::TAU / 128.0).sin(); CHANNELS])
        .collect();
    let mut group = c.benchmark_group("cloud-only/take-writer-stereo-48000");
    group.throughput(Throughput::Bytes((samples.len() * size_of::<f32>()) as u64));
    for (mode, commit_interval) in [
        ("finish-only", Duration::from_secs(60)),
        ("checkpoint-20ms", Duration::from_millis(20)),
    ] {
        for frames in [64, 256, 1024] {
            group.bench_with_input(BenchmarkId::new(mode, frames), &frames, |b, &frames| {
                b.iter_custom(|iterations| {
                    let mut elapsed = Duration::ZERO;
                    for _ in 0..iterations {
                        let root = tempfile::tempdir().unwrap();
                        let options = TakeOptions {
                            ring_capacity: 65_536,
                            commit_interval,
                            ..TakeOptions::default()
                        };
                        let (mut input, writer) =
                            TakeWriter::start(root.path(), "bench.wav", options).unwrap();
                        let start = Instant::now();
                        for block in samples.chunks(frames * CHANNELS) {
                            assert_eq!(input.push(black_box(block)), PushStatus::Accepted);
                        }
                        let take = writer.finish().unwrap();
                        elapsed += start.elapsed();
                        assert_eq!(take.frames, RATE as u64);
                        assert!(take.discontinuities.is_empty());
                        black_box(take);
                    }
                    elapsed
                });
            });
        }
    }
    group.finish();
}

criterion_group!(benches, benchmark);
criterion_main!(benches);
