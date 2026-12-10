use std::io;
use std::path::Path;

use rubato::{Resampler, SincFixedIn};

mod kernel;

use crate::{AudioInfo, AudioSpec, Error, decode_file};

const BLOCK: usize = 1024;
type Sink<'a> = dyn FnMut(&[f32]) -> io::Result<()> + 'a;

struct Conversion {
    filter: SincFixedIn<f32>,
    input: Vec<Vec<f32>>,
    output: Vec<Vec<f32>>,
    packed: Vec<f32>,
    fill: usize,
    delay: usize,
    written: u64,
    consumed: u64,
}

impl Conversion {
    fn new(channels: usize, ratio: f64) -> io::Result<Self> {
        let filter = kernel::new_filter(channels, ratio, BLOCK)?;
        Ok(Self {
            delay: filter.output_delay(),
            output: filter.output_buffer_allocate(true),
            packed: Vec::with_capacity(filter.output_frames_max() * channels),
            filter,
            input: vec![vec![0.0; BLOCK]; channels],
            fill: 0,
            written: 0,
            consumed: 0,
        })
    }

    fn flush(&mut self, limit: u64, sink: &mut Sink<'_>) -> io::Result<()> {
        let (_, produced) = self
            .filter
            .process_into_buffer(&self.input, &mut self.output, None)
            .map_err(io::Error::other)?;
        let start = self.delay.min(produced);
        self.delay -= start;
        let end = start + (produced - start).min(limit.saturating_sub(self.written) as usize);
        self.packed.clear();
        for frame in start..end {
            self.packed
                .extend(self.output.iter().map(|channel| channel[frame]));
        }
        if !self.packed.is_empty() {
            sink(&self.packed)?;
        }
        self.written += (end - start) as u64;
        self.fill = 0;
        Ok(())
    }
    fn push(
        &mut self,
        block: &[f32],
        source_rate: u32,
        rate: u32,
        sink: &mut Sink<'_>,
    ) -> io::Result<()> {
        let channels = self.input.len();
        if !block.len().is_multiple_of(channels) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unaligned PCM block",
            ));
        }
        for frame in block.chunks_exact(channels) {
            for (source, target) in frame.iter().zip(&mut self.input) {
                target[self.fill] = *source;
            }
            self.fill += 1;
            self.consumed += 1;
            if self.fill == BLOCK {
                self.flush(scaled(self.consumed, source_rate, rate), sink)?;
            }
        }
        Ok(())
    }

    fn finish(mut self, source_rate: u32, rate: u32, sink: &mut Sink<'_>) -> io::Result<u64> {
        let frames = scaled(self.consumed, source_rate, rate);
        while self.written < frames {
            for channel in &mut self.input {
                channel[self.fill..].fill(0.0);
            }
            self.flush(frames, sink)?;
        }
        Ok(frames)
    }
}

fn scaled(frames: u64, source_rate: u32, rate: u32) -> u64 {
    let denominator = u128::from(source_rate);
    ((u128::from(frames) * u128::from(rate) + denominator / 2) / denominator)
        .try_into()
        .unwrap_or(u64::MAX)
}

/// Stream a band-limited resampling conversion with fixed working buffers.
/// Work is O(input + output samples) with a fixed 128-tap filter. The
/// output length is rounded to the nearest frame (ties up) and filter
/// latency is removed. The input path is opened read-only.
pub fn resample_file(
    path: impl AsRef<Path>,
    sample_rate: u32,
    mut sink: impl FnMut(AudioSpec, &[f32]) -> io::Result<()>,
) -> Result<AudioInfo, Error> {
    if sample_rate == 0 {
        return Err(Error::Unsupported("invalid output sample rate"));
    }
    let mut conversion = None::<Conversion>;
    let info = decode_file(path, |source, block| {
        if sample_rate == source.sample_rate {
            return sink(source, block);
        }
        let spec = AudioSpec {
            sample_rate,
            bit_depth: None,
            ..source
        };
        if conversion.is_none() {
            conversion = Some(Conversion::new(
                source.channels,
                f64::from(sample_rate) / f64::from(source.sample_rate),
            )?);
        }
        conversion
            .as_mut()
            .expect("initialized on first block")
            .push(block, source.sample_rate, sample_rate, &mut |samples| {
                sink(spec, samples)
            })
    })?;
    let Some(converter) = conversion else {
        return Ok(info);
    };
    let spec = AudioSpec {
        sample_rate,
        bit_depth: None,
        ..info.spec
    };
    let frames = converter.finish(info.spec.sample_rate, sample_rate, &mut |samples| {
        sink(spec, samples)
    })?;
    Ok(AudioInfo { spec, frames })
}

/// Resample streamed interleaved PCM with the file converter's fixed staging
/// buffers, nearest-rounded length and delay flush. Rates must differ.
/// Runs off the callback in O(input + output samples).
pub fn resample_pcm(
    channels: usize,
    source_rate: u32,
    output_rate: u32,
    produce: impl FnOnce(&mut dyn FnMut(&[f32]) -> io::Result<()>) -> io::Result<()>,
    mut sink: impl FnMut(&[f32]) -> io::Result<()>,
) -> Result<u64, Error> {
    if !(1..=crate::MAX_CHANNELS).contains(&channels) || source_rate == output_rate {
        return Err(Error::Unsupported("invalid PCM conversion geometry"));
    }
    let mut conversion =
        Conversion::new(channels, f64::from(output_rate) / f64::from(source_rate))?;
    produce(&mut |block| conversion.push(block, source_rate, output_rate, &mut sink))?;
    Ok(conversion.finish(source_rate, output_rate, &mut sink)?)
}
