mod plan;
mod publication;
mod range;
mod stems;

use std::{io, path::Path};

use serde::Serialize;
use tempfile::NamedTempFile;
use xyn_media::{WavOptions, export_wav, resample_pcm};
use xyn_meter::{Config, Meter, MeterReader, Reading};

use crate::{Options, Result};

use publication::{Ownership, REJECTED_REPORT_KIND};
use range::Selection;

const CHANNELS: usize = 2;
const REPORT_SCHEMA_VERSION: u32 = 1;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    schema_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ownership: Option<Ownership>,
    sample_rate: u32,
    length_frames: u64,
    tail_frames: u64,
    sample_peak: f64,
    true_peak: f64,
    integrated_lufs: Option<f64>,
    max_short_term_lufs: Option<f64>,
    clipped_samples: u64,
    clipped: bool,
}

struct Measurements {
    meter: Meter,
    reader: MeterReader,
    interval: usize,
    until_update: usize,
    max_short_term: f64,
}

impl Measurements {
    fn new(rate: u32) -> Result<Self> {
        let interval = rate as usize / 10;
        let (meter, reader) = Meter::new(Config {
            sample_rate: rate,
            channels: CHANNELS,
            max_block_frames: interval,
            rms_window_frames: interval,
            peak_hold_frames: u32::MAX,
            peak_release_db_per_second: 20.0,
        }).map_err(|error| format!("output rate {rate} is unsupported for metered export (use 44100, 48000, or 96000 Hz): {error}"))?;
        Ok(Self {
            meter,
            reader,
            interval,
            until_update: interval,
            max_short_term: f64::NEG_INFINITY,
        })
    }

    // Feed all 100 ms display updates even if an upstream block straddles
    // multiple intervals. The meter's final query also covers a short tail.
    fn measure(&mut self, mut samples: &[f32]) -> io::Result<()> {
        while !samples.is_empty() {
            let count = samples.len().min(self.until_update * CHANNELS);
            let (block, rest) = samples.split_at(count);
            samples = rest;
            self.meter.process(block).map_err(io::Error::other)?;
            self.until_update -= count / CHANNELS;
            if self.until_update == 0 {
                let reading = self
                    .reader
                    .try_read()
                    .expect("meter and reader run on this thread");
                self.max_short_term = self.max_short_term.max(reading.short_term_lufs);
                self.until_update = self.interval;
            }
        }
        Ok(())
    }

    fn finish(self, sample_rate: u32, length_frames: u64) -> Report {
        let Reading {
            channels,
            integrated_lufs,
            short_term_lufs,
            ..
        } = self.meter.finish();
        let sample_peak = channels
            .iter()
            .map(|channel| channel.sample_peak)
            .fold(0.0, f64::max);
        let true_peak = channels
            .iter()
            .map(|channel| channel.true_peak)
            .fold(0.0, f64::max);
        let clipped_samples = channels.iter().map(|channel| channel.clip_count).sum();
        let max_short_term = self.max_short_term.max(short_term_lufs);
        Report {
            schema_version: REPORT_SCHEMA_VERSION,
            kind: None,
            ownership: None,
            sample_rate,
            length_frames,
            tail_frames: 0,
            sample_peak,
            true_peak,
            integrated_lufs: integrated_lufs.is_finite().then_some(integrated_lufs),
            max_short_term_lufs: max_short_term.is_finite().then_some(max_short_term),
            clipped_samples,
            clipped: clipped_samples > 0 || true_peak > 1.0,
        }
    }
}

struct Encoder {
    options: WavOptions,
    source_rate: u32,
    stage_bytes: usize,
}

type PcmSink<'a> = dyn FnMut(&[f32]) -> io::Result<()> + 'a;

impl Encoder {
    /// Stream WAV and meter values with fixed-size buffers, O(samples) work.
    fn encode(
        &self,
        path: &Path,
        has_frames: bool,
        produce: impl FnOnce(&mut PcmSink<'_>) -> io::Result<()>,
    ) -> Result<Report> {
        let rate = self.options.sample_rate;
        let mut measured = Measurements::new(rate)?;
        let output = export_wav(path, self.options, |writer| {
            let mut sink = |samples: &[f32]| {
                measured.measure(samples)?;
                writer.write(samples).map_err(io::Error::other)
            };
            if rate != self.source_rate && has_frames {
                let chunk = self.stage_bytes / size_of::<f32>() / CHANNELS * CHANNELS;
                if chunk == 0 {
                    return Err(
                        io::Error::other("PCM staging limit is shorter than a frame").into(),
                    );
                }
                resample_pcm(
                    CHANNELS,
                    self.source_rate,
                    rate,
                    |submit| {
                        produce(&mut |samples| {
                            for block in samples.chunks(chunk) {
                                submit(block)?;
                            }
                            Ok(())
                        })
                    },
                    sink,
                )?;
            } else {
                produce(&mut sink)?;
            }
            Ok(())
        })?;
        Ok(measured.finish(rate, output.frames))
    }

    fn set_tail(&self, report: &mut Report, selection: &Selection) {
        let source = u128::from(self.source_rate);
        let body = (u128::from(selection.programme()) * u128::from(self.options.sample_rate)
            + source / 2)
            / source;
        report.tail_frames = report
            .length_frames
            .saturating_sub(u64::try_from(body).unwrap_or(u64::MAX));
    }
}

pub(super) fn run(options: Options) -> Result<()> {
    run_with_staging_limit(options, 8192 * CHANNELS * size_of::<f32>())
}

fn run_with_staging_limit(options: Options, stage_bytes: usize) -> Result<()> {
    let (plan, inputs) = plan::load(&options.plan)?;
    let mut renderer = plan.prepare_stems(&options.selection.stems)?;
    let mut selection = Selection::prepare(&mut renderer, &options.selection)?;
    let source_rate = renderer.sample_rate();
    let rate = options.rate.unwrap_or(source_rate);
    let encoder = Encoder {
        options: WavOptions::new(rate, CHANNELS, options.encoding),
        source_rate,
        stage_bytes,
    };
    if !options.selection.stems.is_empty() {
        return stems::run(&options, &inputs, &encoder, &mut renderer, &mut selection);
    }
    let parent = plan::directory(&options.output);
    let report_path = publication::append(&options.output, ".json");
    let rejected_path = publication::append(&options.output, ".rejected.json");
    let check_inputs = || {
        publication::check_inputs(
            parent,
            &[&options.output, &report_path, &rejected_path],
            &inputs,
        )
    };
    // Only input collisions stop a render early. Whether the WAV pair can be
    // replaced matters only when publishing it: a clipping rejection writes
    // its own sidecar and leaves any pair, owned or not, untouched.
    {
        let _directory = publication::lock(parent)?;
        check_inputs()?;
    }
    let staged_wav = NamedTempFile::new_in(parent)?.into_temp_path();
    let mut report = encoder.encode(&staged_wav, renderer.length_frames() != 0, |submit| {
        selection.stream(&mut renderer, |renderer, region| {
            submit(renderer.current_block()[region].as_flattened())
        })
    })?;
    encoder.set_tail(&mut report, &selection);
    let rejected = report.clipped && !options.allow_clip;
    let directory = publication::lock(parent)?;
    check_inputs()?;
    if rejected {
        report.kind = Some(REJECTED_REPORT_KIND);
        let staged_report = publication::write_report(parent, &report)?;
        publication::publish_rejection(staged_report.path(), &rejected_path)?;
        directory.sync_all()?;
        return Err(format!(
            "render clipped ({} full-scale samples, true peak {:.6}); see {}",
            report.clipped_samples,
            report.true_peak,
            rejected_path.display()
        )
        .into());
    }
    let existing = publication::pair_exists(&options.output, &report_path)?;
    report.ownership = Some(Ownership::for_output(&staged_wav, existing.wav.clone())?);
    let staged_report = publication::write_report(parent, &report)?;
    // Once the WAV is in place the report drops the replaced WAV's hash.
    // Stage that version now, so nothing is written after the swap.
    let settled_report = match &mut report.ownership {
        Some(ownership) if existing.wav.is_some() => {
            ownership.settle();
            Some(publication::write_report(parent, &report)?)
        }
        _ => None,
    };
    publication::publish_pair(
        &staged_wav,
        &options.output,
        staged_report.path(),
        &report_path,
        &existing,
        settled_report.as_ref().map(|report| report.path()),
    )?;
    publication::clear_rejection(&rejected_path)?;
    directory.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_conversion_needs_only_a_bounded_source_chunk() {
        let directory = tempfile::tempdir().unwrap();
        let plan = directory.path().join("silence.json");
        let output = directory.path().join("output.wav");
        std::fs::write(
            &plan,
            br#"{"schemaVersion":1,"sampleRate":96000,"lengthFrames":4801}"#,
        )
        .unwrap();
        run_with_staging_limit(
            Options {
                plan,
                output: output.clone(),
                encoding: xyn_media::WavEncoding::Int24,
                rate: Some(44_100),
                allow_clip: false,
                selection: crate::ExportSelection::default(),
            },
            512,
        )
        .unwrap();
        assert_eq!(
            xyn_media::decode_file(output, |_, _| Ok(()))
                .unwrap()
                .frames,
            2205
        );
    }
}
