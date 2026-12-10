use std::{hint::black_box, sync::Arc};

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use xyn_sampler::{
    Channels, Event, Interpolation, Message, Sampler, SamplerConfig, SamplerZone, TriggerMode,
};

const RATE: u32 = 48_000;

fn benchmark(c: &mut Criterion) {
    let pcm: Arc<[f32]> = (0..2048)
        .map(|i| 0.125 * (i as f32 * std::f32::consts::TAU / 128.0).sin())
        .collect();
    let mut zone = SamplerZone::new(pcm, Channels::Mono, RATE);
    zone.mode = TriggerMode::Gated;
    zone.loop_points = Some(0..2048);

    let mut group = c.benchmark_group("cloud-only/sampler-48000");
    for (name, interpolation) in [
        ("hermite", Interpolation::CubicHermite),
        ("linear", Interpolation::Linear),
    ] {
        for voices in [1, 8, 32] {
            let config = SamplerConfig {
                sample_rate: RATE,
                voice_count: voices,
                interpolation,
                ..SamplerConfig::default()
            };
            let mut sampler = Sampler::new(config, vec![zone.clone()]).unwrap();
            // A fractional pitch exercises interpolation rather than integer reads.
            let events = vec![
                Event {
                    offset: 0,
                    message: Message::NoteOn {
                        channel: 0,
                        key: 67,
                        velocity: 100
                    }
                };
                voices
            ];
            sampler.process(&mut [[0.0; 2]; 1], &events).unwrap();
            for frames in [64, 256, 1024] {
                let mut output = vec![[0.0; 2]; frames];
                group.throughput(Throughput::Elements(frames as u64));
                group.bench_with_input(
                    BenchmarkId::new(format!("{name}-{voices}-voices"), frames),
                    &frames,
                    |b, _| {
                        b.iter(|| {
                            sampler.process(black_box(&mut output), &[]).unwrap();
                            black_box(&output);
                        });
                    },
                );
            }
        }
    }
    group.finish();
}

criterion_group!(benches, benchmark);
criterion_main!(benches);
