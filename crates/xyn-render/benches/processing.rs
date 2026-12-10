use std::{
    hint::black_box,
    sync::Arc,
    time::{Duration, Instant},
};

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use xyn_render::{Clip, Delay, Gain, RenderPlan, Renderer, Source, Track};

const CHUNK_BLOCKS: u64 = 128;

fn renderer(frames: usize, tracks: usize, pcm: Arc<[f32]>) -> Renderer {
    let mut plan = RenderPlan::new(48_000, pcm.len(), frames);
    let len = pcm.len();
    plan.sources.insert(
        "tone".into(),
        Source {
            channels: 1,
            samples: pcm,
        },
    );
    for index in 0..tracks {
        let mut track = Track::audio(format!("track-{index:02}"));
        track.clips.push(Clip::new("tone", 0, len));
        track.inserts.push(Box::new(Gain(0.5)));
        if index % 2 == 1 {
            track.inserts.push(Box::new(Delay::new(20)));
        }
        plan.tracks.push(track);
    }
    plan.prepare().unwrap()
}

fn benchmark(c: &mut Criterion) {
    let mut group = c.benchmark_group("cloud-only/render-48000");
    for frames in [64, 256, 1024] {
        let pcm: Arc<[f32]> = (0..frames * CHUNK_BLOCKS as usize)
            .map(|i| 0.015625 * (i as f32 * std::f32::consts::TAU / 64.0).sin())
            .collect();
        for tracks in [1, 16, 64] {
            group.bench_with_input(
                BenchmarkId::new(format!("{tracks}-tracks"), frames),
                &frames,
                |b, _| {
                    b.iter_custom(|mut blocks| {
                        let mut elapsed = Duration::ZERO;
                        while blocks > 0 {
                            let count = blocks.min(CHUNK_BLOCKS);
                            let mut renderer = renderer(frames, tracks, Arc::clone(&pcm));
                            let start = Instant::now();
                            for _ in 0..count {
                                black_box(renderer.next_block());
                            }
                            elapsed += start.elapsed();
                            blocks -= count;
                        }
                        elapsed
                    });
                },
            );
        }
    }
    group.finish();
}

criterion_group!(benches, benchmark);
criterion_main!(benches);
