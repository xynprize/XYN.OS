use std::f64::consts::{FRAC_PI_4, TAU};

use xyn_meter::{Config, Meter, MeterError, MeterReader};

fn config(sample_rate: u32, channels: usize) -> Config {
    Config {
        sample_rate,
        channels,
        max_block_frames: 511,
        rms_window_frames: 64,
        peak_hold_frames: 16,
        peak_release_db_per_second: 30.0,
    }
}

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected} ± {tolerance}, got {actual}",
    );
}

fn tone(meter: &mut Meter, cfg: Config, frequency: f64, dbfs: f64, seconds: usize, phase: f64) {
    let mut samples = vec![0.0; cfg.max_block_frames * cfg.channels];
    let amp = 10_f64.powf(dbfs / 20.0);
    let phase_increment = TAU * frequency / f64::from(cfg.sample_rate);
    let frames = cfg.sample_rate as usize * seconds;

    for start in (0..frames).step_by(cfg.max_block_frames) {
        let end = (start + cfg.max_block_frames).min(frames);
        let block = &mut samples[..(end - start) * cfg.channels];
        for (index, frame) in block.chunks_exact_mut(cfg.channels).enumerate() {
            let value = amp * (phase_increment * (start + index) as f64 + phase).sin();
            frame.fill(value as f32);
        }
        meter.process(block).unwrap();
    }
}

#[test]
fn ebu_tech_3341_steady_tones_at_all_rates() {
    // Tech 3341 sequences 1 and 2 use 1 kHz stereo tones with expected
    // M, S and I of -23 and -33 LUFS, each with ±0.1 LU tolerance.
    for (rate, level) in [(44_100, -23.0), (48_000, -33.0), (96_000, -23.0)] {
        let cfg = config(rate, 2);
        let (mut meter, reader) = Meter::new(cfg).unwrap();
        tone(&mut meter, cfg, 1000.0, level, 4, 0.0);
        let reading = reader.try_read().unwrap();
        near(reading.momentary_lufs, level, 0.1);
        near(reading.short_term_lufs, level, 0.1);
        near(reading.integrated_lufs, level, 0.1);
    }
}

#[test]
fn mono_loudness_uses_one_channel_and_integrated_applies_both_gates() {
    let cfg = config(48_000, 1);
    let (mut meter, reader) = Meter::new(cfg).unwrap();
    tone(&mut meter, cfg, 1000.0, -80.0, 3, 0.0);
    let reading = reader.try_read().unwrap();
    assert_eq!(reading.integrated_lufs, f64::NEG_INFINITY);
    near(reading.momentary_lufs, -83.01, 0.1);

    // Enough -43 dBFS blocks to affect an ungated mean. They fall below the
    // relative gate after the -23 dBFS programme has been measured.
    tone(&mut meter, cfg, 1000.0, -43.0, 5, 0.0);
    near(reader.try_read().unwrap().momentary_lufs, -46.01, 0.1);
    tone(&mut meter, cfg, 1000.0, -23.0, 12, 0.0);
    let reading = reader.try_read().unwrap();
    near(reading.integrated_lufs, -26.01, 0.1);
    near(reading.short_term_lufs, -26.01, 0.1);
    assert_eq!(reading.channels[1], Default::default());
}

#[test]
fn sample_peak_hold_release_rms_and_clips_are_per_channel() {
    let mut cfg = config(48_000, 2);
    cfg.peak_hold_frames = 2;
    cfg.peak_release_db_per_second = 20.0 * 2_f64.log10() * 48_000.0;
    cfg.rms_window_frames = 2;
    let (mut meter, reader) = Meter::new(cfg).unwrap();
    meter.process(&[1.0, 0.25, -1.5, 0.25]).unwrap();
    let reading = reader.try_read().unwrap();
    assert_eq!(reading.channels[0].sample_peak, 1.5);
    assert_eq!(reading.channels[0].clip_count, 2);
    near(reading.channels[0].rms, (3.25_f64 / 2.0).sqrt(), 1e-12);
    assert_eq!(reading.channels[1].rms, 0.25);
    assert_eq!(reading.channels[1].clip_count, 0);

    meter.process(&[0.0; 4]).unwrap();
    let held = reader.try_read().unwrap().channels[0];
    assert_eq!(held.sample_peak, 1.5);
    assert_eq!(held.rms, 0.0);

    meter.process(&[0.0; 2]).unwrap();
    let released = reader.try_read().unwrap().channels[0];
    near(released.sample_peak, 0.75, 1e-12);
    assert_eq!(released.clip_count, 2);
    assert!(released.true_peak >= 1.5);
}

#[test]
fn intersample_true_peak_matches_ebu_tolerance() {
    // At Fs/4 and 45 degrees the samples are 3.01 dB below the
    // underlying sine peak. Apply Tech 3341's +0.2/-0.4 dBTP tolerance.
    for rate in [44_100, 48_000, 96_000] {
        let cfg = config(rate, 1);
        let (mut meter, reader) = Meter::new(cfg).unwrap();
        tone(&mut meter, cfg, f64::from(rate) / 4.0, -6.0, 1, FRAC_PI_4);
        let channel = reader.try_read().unwrap().channels[0];
        let true_db = 20.0 * channel.true_peak.log10();
        assert!((-6.4..=-5.8).contains(&true_db), "true peak {true_db}");
        near(20.0 * channel.sample_peak.log10(), -9.01, 0.02);
        assert!(channel.true_peak > channel.sample_peak);
    }
}

#[test]
fn processing_and_publication_do_not_allocate_or_free() {
    for rate in [44_100, 48_000, 96_000] {
        for channels in [1, 2] {
            let cfg = config(rate, channels);
            let (mut meter, reader) = Meter::new(cfg).unwrap();
            let block = vec![0.1; cfg.max_block_frames * channels];
            let usage = allocation_counter::measure(|| {
                // Cross the gates and all window boundaries from cold start.
                for _ in 0..4 * rate as usize / cfg.max_block_frames {
                    meter.process(&block).unwrap();
                    std::hint::black_box(reader.try_read().unwrap());
                }
            });
            assert_eq!(usage.count_total, 0, "{usage:?}");
            assert_eq!(usage.bytes_total, 0, "{usage:?}");
            assert_eq!(usage.count_current, 0, "{usage:?}");
            assert_eq!(usage.bytes_current, 0, "{usage:?}");
            assert!(reader.try_read().unwrap().short_term_lufs.is_finite());
        }
    }
}

#[test]
fn rejected_blocks_do_not_advance_meter_and_readers_share_latest_snapshot() {
    let cfg = config(48_000, 2);
    let (mut meter, reader) = Meter::new(cfg).unwrap();
    let before = reader.try_read().unwrap();
    for (samples, error) in [
        (vec![0.0; 1], MeterError::InvalidBlock),
        (vec![1.0; 1024], MeterError::InvalidBlock),
        (vec![1.0, f32::NAN], MeterError::NonFiniteSample),
    ] {
        assert_eq!(meter.process(&samples), Err(error));
        assert_eq!(reader.try_read().unwrap(), before);
    }

    fn observe(reader: &MeterReader) {
        if let Some(reading) = reader.try_read() {
            assert_eq!(reading.channels[0], reading.channels[1]);
        }
    }

    std::thread::scope(|scope| {
        let writer = scope.spawn(move || {
            for _ in 0..2000 {
                meter.process(&[-1.1, -1.1]).unwrap();
            }
            meter.finish()
        });
        while !writer.is_finished() {
            observe(&reader);
        }
        let final_reading = writer.join().unwrap();
        assert_eq!(reader.try_read(), Some(final_reading));
        assert_eq!(final_reading.channels[0].clip_count, 2000);
    });
}

#[test]
fn finish_reads_loudness_after_a_partial_final_interval() {
    let mut cfg = config(48_000, 1);
    cfg.max_block_frames = 4800;
    let (mut meter, reader) = Meter::new(cfg).unwrap();
    for _ in 0..30 {
        meter.process(&[0.0; 4800]).unwrap();
    }
    let signal: Vec<_> = (0..2400)
        .map(|i| (i as f32 * std::f32::consts::TAU / 48.0).sin() * 0.125)
        .collect();
    meter.process(&signal).unwrap();
    let live = reader.try_read().unwrap();
    assert_eq!(live.short_term_lufs, f64::NEG_INFINITY);
    let final_reading = meter.finish();
    assert!(final_reading.momentary_lufs.is_finite());
    assert!(final_reading.short_term_lufs.is_finite());
    assert_eq!(final_reading.integrated_lufs, live.integrated_lufs);
}
