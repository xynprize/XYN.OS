use std::hint::black_box;

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use xyn_media::{AudioFormat, AudioSpec, LiveWaveform, OnsetSettings, detect_onsets};

const RATE: usize = 48_000;

fn waveform(c: &mut Criterion) {
    let spec = AudioSpec {
        format: AudioFormat::Wav,
        channels: 2,
        sample_rate: RATE as u32,
        bit_depth: Some(32),
    };
    let pcm: Vec<_> = (0..RATE)
        .flat_map(|i| [0.125 * (i as f32 * std::f32::consts::TAU / 128.0).sin(); 2])
        .collect();
    let mut group = c.benchmark_group("cloud-only/live-peaks-stereo-48000");
    group.throughput(Throughput::Elements(RATE as u64));
    for frames in [64, 256, 1024] {
        group.bench_with_input(
            BenchmarkId::from_parameter(frames),
            &frames,
            |b, &frames| {
                b.iter_batched_ref(
                    || LiveWaveform::new(spec).unwrap(),
                    |live| {
                        for block in pcm.chunks(frames * spec.channels) {
                            live.push(black_box(block)).unwrap();
                        }
                        black_box(live);
                    },
                    BatchSize::LargeInput,
                );
            },
        );
    }
    group.finish();
}

fn onsets(c: &mut Criterion) {
    const FRAMES: usize = RATE * 60;
    let mut pcm: Vec<_> = (0..FRAMES)
        .map(|i| 0.015625 * (i as f32 * std::f32::consts::TAU / 128.0).sin())
        .collect();
    for frame in (RATE..FRAMES).step_by(RATE / 4) {
        pcm[frame] = 0.75;
    }
    let settings = OnsetSettings::for_rate(RATE as u32);
    let mut group = c.benchmark_group("cloud-only/onsets-mono-48000");
    group.throughput(Throughput::Elements(FRAMES as u64));
    group.bench_function("one-minute", |b| {
        b.iter(|| black_box(detect_onsets(black_box(&pcm), 1, settings).unwrap()));
    });
    group.finish();
}

criterion_group!(benches, waveform, onsets);
criterion_main!(benches);
