use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use rubato::Resampler;

#[path = "../src/resample/kernel.rs"]
mod kernel;

fn benchmark(c: &mut Criterion) {
    let mut group = c.benchmark_group("cloud-only/media-resampler-stereo-48000-to-44100");
    for frames in [64, 256, 1024] {
        let plane: Vec<_> = (0..frames)
            .map(|i| 0.125 * (i as f32 * std::f32::consts::TAU / 64.0).sin())
            .collect();
        let input = [plane.clone(), plane];
        let mut filter = kernel::new_filter(2, 44_100.0 / 48_000.0, frames).unwrap();
        let mut output = filter.output_buffer_allocate(true);
        group.bench_with_input(BenchmarkId::from_parameter(frames), &frames, |b, _| {
            b.iter(|| {
                let (_, count) = filter
                    .process_into_buffer(black_box(&input), &mut output, None)
                    .unwrap();
                black_box(&output[0][..count]);
            });
        });
    }
    group.finish();
}
criterion_group!(benches, benchmark);
criterion_main!(benches);
