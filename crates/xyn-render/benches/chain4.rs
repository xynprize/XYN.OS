use std::{hint::black_box, sync::Arc};

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use xyn_render::{Delay, Gain, Instrument, MidiEvent, RenderPlan, Renderer, Track};
use xyn_sampler::{Channels, Message, SamplerConfig, SamplerZone, TriggerMode};

const RATE: u32 = 48_000;

fn prepare(frames: usize, tracks: usize, zone: &SamplerZone) -> Renderer {
    let mut plan = RenderPlan::new(RATE, RATE as usize, frames);
    for index in 0..tracks {
        let mut track = Track::audio(format!("instrument-{index:02}"));
        track.inserts.push(Box::new(Gain(0.25)));
        if index % 2 == 1 {
            track.inserts.push(Box::new(Delay::new(20)));
        }
        let events = [60, 64, 67, 70]
            .into_iter()
            .map(|key| MidiEvent {
                tick: 0,
                message: Message::NoteOn {
                    channel: 0,
                    key,
                    velocity: 100,
                },
            })
            .collect();
        plan.instruments.insert(
            track.id.clone(),
            Instrument {
                config: SamplerConfig {
                    sample_rate: RATE,
                    voice_count: 4,
                    ..SamplerConfig::default()
                },
                zones: vec![zone.clone()],
                events,
                fade_in: None,
                fade_out: None,
            },
        );
        plan.tracks.push(track);
    }
    plan.prepare().unwrap()
}

fn benchmark(c: &mut Criterion) {
    let pcm: Arc<[f32]> = (0..2048)
        .map(|i| 0.015625 * (i as f32 * std::f32::consts::TAU / 128.0).sin())
        .collect();
    let mut zone = SamplerZone::new(pcm, Channels::Mono, RATE);
    zone.mode = TriggerMode::Gated;
    zone.loop_points = Some(0..2048);
    let mut group = c.benchmark_group("cloud-only/sampler-render-stereo-48000");
    group.throughput(Throughput::Elements(u64::from(RATE)));
    for tracks in [1, 16] {
        for frames in [64, 256, 1024] {
            group.bench_with_input(
                BenchmarkId::new(format!("{tracks}-tracks"), frames),
                &frames,
                |b, &frames| {
                    b.iter_batched_ref(
                        || prepare(frames, tracks, &zone),
                        |renderer| {
                            loop {
                                let block = renderer.next_block();
                                if block.is_empty() {
                                    break;
                                }
                                black_box(block);
                            }
                        },
                        BatchSize::LargeInput,
                    );
                },
            );
        }
    }
    group.finish();
}

criterion_group!(benches, benchmark);
criterion_main!(benches);
