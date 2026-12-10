use std::convert::identity;

use xyn_plugin_lab::measure::{
    Bypass, Error, FixtureKind, LatencyOutcome, LatencyPolarity, NullDb, Settings, Tail, measure,
};

fn settings() -> Settings {
    Settings {
        fixture_hash: [3; 32],
        build_hash: [6; 32],
        sample_rate_hz: 48_000,
        block_frames: 64,
        channels: 1,
        kind: FixtureKind::Impulse,
        seed: None,
        reported_latency_frames: 3,
        latency_tolerance_frames: 1,
        max_lag_frames: 20,
        input_end_frame: 1,
        tail_threshold: 0.1,
    }
}

fn waveform() -> [f32; 48] {
    std::array::from_fn(|n| ((n * n * 13 % 53) as i32 - 26) as f32 / 26.0)
}

fn render_delay(
    input: &[f32],
    delay: usize,
    max_lag: u32,
    process: impl Fn(f32) -> f32,
) -> Vec<f32> {
    let mut output = vec![0.0; input.len() + max_lag as usize];
    for (sample, &source) in output[delay..delay + input.len()].iter_mut().zip(input) {
        *sample = process(source);
    }
    output
}

#[test]
fn impulse_latency_and_mismatch() {
    let mut input = [0.0; 32];
    input[0] = 1.0;
    for delay in [0, 3, 12] {
        let mut output = [0.0; 32];
        output[delay] = -1.0;
        let report = measure(&input, &output, settings(), None).unwrap();
        assert_eq!(report.latency.measured_frames, Some(delay as u32));
        assert_eq!(report.latency.mismatch, Some(delay != 3));
    }
}

#[test]
fn correlation_finds_shifted_waveform() {
    let input = waveform();
    let mut output = [0.0; 68];
    output[7..55].copy_from_slice(&input);
    let options = Settings {
        kind: FixtureKind::Other,
        input_end_frame: 48,
        ..settings()
    };
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.measured_frames, Some(7));
}

#[test]
fn nonfinite_dc_and_denormal_sanity() {
    let input = [1.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    let output = [0.5, -0.5, f32::NAN, f32::INFINITY, 0.5, f32::from_bits(1)];
    let report = measure(
        &input,
        &output,
        Settings {
            channels: 2,
            ..settings()
        },
        None,
    )
    .unwrap();
    assert_eq!(report.sanity.nan_samples, 1);
    assert_eq!(report.sanity.infinite_samples, 1);
    assert_eq!(report.sanity.first_nonfinite_sample, Some(2));
    assert_eq!(
        report.sanity.dc_offset_per_channel,
        vec![Some(0.5), Some(-0.25)]
    );
    assert_eq!(report.sanity.denormal_samples_after_input, 1);
}

#[test]
fn tail_uses_last_threshold_crossing() {
    let mut output = vec![1.0];
    output.extend((0..12).map(|n| 0.5_f32.powi(n)));
    output[8] = 0.12;
    let report = measure(&[1.0], &output, settings(), None).unwrap();
    assert_eq!(
        report.tail,
        Tail::Settled {
            frames: 8,
            seconds: 8.0 / 48_000.0
        }
    );
    let report = measure(&[1.0], &output[..9], settings(), None).unwrap();
    assert_eq!(report.tail, Tail::Truncated { observed_frames: 8 });
}

#[test]
fn bypass_null_respects_gain_and_seed_and_exports_units() {
    let input = [1.0, -1.0];
    let output = [0.5, -0.5];
    let bypass = |gain_offset_db| {
        Some(Bypass {
            output: &output,
            gain_offset_db,
        })
    };
    let exact = measure(&input, &output, settings(), bypass(20.0 * 2f64.log10())).unwrap();
    assert_eq!(
        exact.bypass.unwrap().residual_dbfs,
        NullDb::NegativeInfinity
    );
    let report = measure(&input, &output, settings(), bypass(0.0)).unwrap();
    let NullDb::DbFs(db) = report.bypass.unwrap().residual_dbfs else {
        panic!("expected finite null")
    };
    assert!((db - 20.0 * 0.5f64.log10()).abs() < 1e-9);
    let json: serde_json::Value = serde_json::from_str(&report.json().unwrap()).unwrap();
    assert_eq!(json["sample_rate_hz"], 48_000);
    assert_eq!(json["build_hash"][0], 6);
    assert!(report.csv().contains("block_size,64,frames"));
    assert!(report.csv().contains("bypass_rms,0.5,full scale"));
    for kind in [FixtureKind::Random, FixtureKind::Nonlinear] {
        let options = Settings { kind, ..settings() };
        assert_eq!(
            measure(&input, &output, options, bypass(0.0)).unwrap_err(),
            Error::NonDeterministicNull
        );
        assert!(
            measure(
                &input,
                &output,
                Settings {
                    seed: Some(42),
                    ..options
                },
                bypass(0.0)
            )
            .is_ok()
        );
    }
}

#[test]
fn correlation_recovers_shift_with_silent_first_frame_across_full_lag_range() {
    let input = [0.0, 1.0, -0.5, 0.25, -1.0, 0.75, 1.0, 0.0];
    let mut output = [0.0; 25];
    output[5..13].copy_from_slice(&input);
    let options = Settings {
        kind: FixtureKind::Other,
        reported_latency_frames: 5,
        latency_tolerance_frames: 0,
        max_lag_frames: 17,
        input_end_frame: input.len(),
        ..settings()
    };
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.measured_frames, Some(5));
    assert_eq!(report.latency.mismatch, Some(false));

    let short = measure(&input, &output[..18], options, None).unwrap();
    assert_eq!(
        short.latency.outcome,
        LatencyOutcome::InsufficientCaptureCoverage
    );
    assert_eq!(short.latency.measured_frames, None);
    assert_eq!(short.latency.mismatch, None);
}

#[test]
fn correlation_without_shared_channel_signal_does_not_report_a_lag() {
    let input = [1.0, 0.0, -1.0, 0.0, 0.5, 0.0];
    let output = [0.0, 1.0, 0.0, -1.0, 0.0, 0.5, 0.0, 0.0];
    let options = Settings {
        kind: FixtureKind::Other,
        channels: 2,
        max_lag_frames: 1,
        input_end_frame: 3,
        ..settings()
    };
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::NoMatch);
    assert_eq!(report.latency.measured_frames, None);
    assert_eq!(report.latency.mismatch, None);
}

#[test]
fn correlation_keeps_a_short_tail_from_outscoring_the_full_reference() {
    let input = [1.0, -1.0, 0.5, 0.25];
    let output = [0.0, 1.0, -1.0, 0.25, 0.25, 1.0, -1.0, 0.0, 0.0];
    let options = Settings {
        kind: FixtureKind::Other,
        reported_latency_frames: 1,
        latency_tolerance_frames: 0,
        max_lag_frames: 5,
        input_end_frame: input.len(),
        ..settings()
    };
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.measured_frames, Some(1));
    assert_eq!(report.latency.mismatch, Some(false));
}

fn waveform_options() -> Settings {
    Settings {
        kind: FixtureKind::Other,
        reported_latency_frames: 7,
        latency_tolerance_frames: 0,
        input_end_frame: 48,
        ..settings()
    }
}

#[test]
fn correlation_finds_seven_frame_pure_delay_with_capture_tail() {
    let input = waveform();
    let options = waveform_options();
    let output = render_delay(&input, 7, options.max_lag_frames, identity);
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Measured(7));
    assert_eq!(report.latency.measured_frames, Some(7));
    assert_eq!(report.latency.mismatch, Some(false));
}

#[test]
fn correlation_reports_insufficient_capture_coverage() {
    let input = waveform();
    let mut output = [0.0; 48];
    output[7..].copy_from_slice(&input[..41]);

    let wide_search = Settings {
        max_lag_frames: 44,
        ..waveform_options()
    };
    let equal_length = measure(&input, &output, wide_search, None).unwrap();
    assert_eq!(
        equal_length.latency.outcome,
        LatencyOutcome::InsufficientCaptureCoverage
    );
    assert_eq!(equal_length.latency.measured_frames, None);
    assert_eq!(equal_length.latency.mismatch, None);

    let output_with_tail = render_delay(&input, 7, wide_search.max_lag_frames, identity);
    let one_short = measure(
        &input,
        &output_with_tail[..output_with_tail.len() - 1],
        wide_search,
        None,
    )
    .unwrap();
    assert_eq!(
        one_short.latency.outcome,
        LatencyOutcome::InsufficientCaptureCoverage
    );

    let too_short = measure(&input, &output[..8], waveform_options(), None).unwrap();
    assert_eq!(
        too_short.latency.outcome,
        LatencyOutcome::InsufficientCaptureCoverage
    );
    assert_eq!(too_short.latency.measured_frames, None);
    assert_eq!(too_short.latency.mismatch, None);
    assert_eq!(too_short.tail, Tail::Truncated { observed_frames: 0 });
    let json: serde_json::Value = serde_json::from_str(&too_short.json().unwrap()).unwrap();
    assert_eq!(
        json["latency"]["outcome"]["status"],
        "insufficient_capture_coverage"
    );
    assert!(
        too_short
            .csv()
            .contains("latency_outcome,insufficient_capture_coverage,status")
    );
}

#[test]
fn correlation_finds_delay_after_gain_and_saturation() {
    let input = waveform();
    let options = waveform_options();
    let output = render_delay(&input, 7, options.max_lag_frames, |sample| {
        (1.2 * sample).tanh()
    });
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.measured_frames, Some(7));
    assert_eq!(report.latency.mismatch, Some(false));
}

#[test]
fn correlation_finds_the_delay_of_two_clipped_events() {
    let input = [1.0, 0.5, 0.0, 0.0, 0.25, 0.125, 0.0, 0.0];
    let options = Settings {
        kind: FixtureKind::Other,
        reported_latency_frames: 2,
        latency_tolerance_frames: 0,
        max_lag_frames: 8,
        input_end_frame: input.len(),
        ..settings()
    };
    let output = render_delay(&input, 2, options.max_lag_frames, |sample| sample.min(0.5));
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Measured(2));
    assert_eq!(report.latency.mismatch, Some(false));
}

#[test]
fn correlation_fits_the_budget_for_a_sparse_padded_fixture() {
    let mut input = vec![0.0; 384_000];
    for start in [0, 96_000, 192_000, 360_956] {
        input[start..start + 4].copy_from_slice(&[1.0, 0.25, -0.5, 0.125]);
    }
    let mut output = vec![0.0; input.len() + 44];
    output[7..7 + input.len()].copy_from_slice(&input);
    let options = Settings {
        kind: FixtureKind::Other,
        reported_latency_frames: 7,
        max_lag_frames: 44,
        input_end_frame: input.len(),
        ..settings()
    };
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Measured(7));
    assert_eq!(report.latency.mismatch, Some(false));
}

#[test]
fn correlation_work_limit_preserves_other_measurements() {
    let input = vec![0.5; 240_000];
    let mut output = vec![0.0; input.len() + 80];
    output[..input.len()].copy_from_slice(&input);
    output[3] = f32::NAN;
    output[input.len() + 2] = 0.25;
    let options = Settings {
        kind: FixtureKind::Other,
        max_lag_frames: 80,
        input_end_frame: input.len(),
        ..settings()
    };
    let bypass = Bypass {
        output: &input,
        gain_offset_db: 0.0,
    };
    let report = measure(&input, &output, options, Some(bypass)).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::WorkLimitExceeded);
    assert_eq!(report.latency.measured_frames, None);
    assert_eq!(report.latency.mismatch, None);
    assert_eq!(report.sanity.nan_samples, 1);
    assert_eq!(report.sanity.first_nonfinite_sample, Some(3));
    assert_eq!(
        report.tail,
        Tail::Settled {
            frames: 3,
            seconds: 3.0 / 48_000.0,
        }
    );
    assert_eq!(
        report.bypass.unwrap().residual_dbfs,
        NullDb::NegativeInfinity
    );
    let json: serde_json::Value = serde_json::from_str(&report.json().unwrap()).unwrap();
    assert_eq!(json["latency"]["outcome"]["status"], "work_limit_exceeded");
    assert!(
        report
            .csv()
            .contains("latency_outcome,work_limit_exceeded,status")
    );
}

#[test]
fn correlation_charges_every_nonzero_sample_at_every_lag() {
    // 4,096 lags times 8,191 nonzero samples exceed the 16 Mi comparisons.
    let input = vec![0.5; 8_191];
    let options = Settings {
        kind: FixtureKind::Other,
        max_lag_frames: 4_095,
        input_end_frame: input.len(),
        ..settings()
    };
    let output = render_delay(&input, 0, options.max_lag_frames, identity);
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::WorkLimitExceeded);
    assert_eq!(report.latency.measured_frames, None);
    assert_eq!(report.sanity.nan_samples, 0);
    assert_eq!(
        report.tail,
        Tail::Settled {
            frames: 0,
            seconds: 0.0
        }
    );
}

#[test]
fn correlation_finds_delay_of_a_fixture_with_a_nearly_constant_level() {
    let input = [0.5, 0.5, 0.75, 0.5, 0.5, 0.5];
    let options = Settings {
        kind: FixtureKind::Other,
        max_lag_frames: 3,
        input_end_frame: input.len(),
        ..settings()
    };
    let output = render_delay(&input, 2, options.max_lag_frames, identity);
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Measured(2));
    let truncated = measure(&input, &output[..input.len()], options, None).unwrap();
    assert_eq!(
        truncated.latency.outcome,
        LatencyOutcome::InsufficientCaptureCoverage
    );
}

#[test]
fn correlation_finds_delay_of_clipped_transient_with_trailing_silence() {
    let input = [0.25, -0.5, 1.0, 0.0, 0.0, 0.0, 0.0];
    let options = Settings {
        kind: FixtureKind::Other,
        max_lag_frames: 3,
        input_end_frame: input.len(),
        ..settings()
    };
    let output = render_delay(&input, 1, options.max_lag_frames, |sample| {
        sample.clamp(-0.5, 0.5)
    });
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Measured(1));
}

#[test]
fn correlation_finds_clipped_transient_among_repeated_quieter_events() {
    let mut input = vec![1.0, 0.5, 0.0, 0.0, 0.0];
    input.extend([0.25, 0.125, 0.125].repeat(4));
    let options = Settings {
        kind: FixtureKind::Other,
        max_lag_frames: 16,
        input_end_frame: input.len(),
        ..settings()
    };
    let output = render_delay(&input, 2, options.max_lag_frames, |sample| {
        sample.clamp(-0.5, 0.5)
    });
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Measured(2));
}

#[test]
fn correlation_reports_inverted_polarity_and_confidence() {
    let input = waveform();
    let options = waveform_options();
    let output = render_delay(&input, 4, options.max_lag_frames, |sample| -sample);
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Measured(4));
    assert_eq!(report.latency.polarity, Some(LatencyPolarity::Inverted));
    assert_eq!(report.latency.confidence, Some(1.0));
    let json: serde_json::Value = serde_json::from_str(&report.json().unwrap()).unwrap();
    assert_eq!(json["latency"]["polarity"], "inverted");
    assert_eq!(json["latency"]["confidence"], 1.0);
    let csv = report.csv();
    assert!(csv.contains("latency_polarity,inverted,polarity"));
    assert!(csv.contains("latency_confidence,1,ratio"));
}

#[test]
fn correlation_uses_the_edges_of_a_periodic_fixture() {
    let input: [f32; 64] =
        std::array::from_fn(|frame| (std::f32::consts::TAU * (frame % 8) as f32 / 8.0).sin());
    let options = Settings {
        kind: FixtureKind::Other,
        max_lag_frames: 16,
        input_end_frame: input.len(),
        ..settings()
    };
    let output = render_delay(&input, 3, options.max_lag_frames, identity);
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Measured(3));
    assert_eq!(report.latency.polarity, Some(LatencyPolarity::Normal));
}

fn assert_no_latency_for_steady_tone(delay: u32) {
    let sample_rate_hz = 48_000;
    let fixture_frames = 5 * sample_rate_hz;
    let options = Settings {
        kind: FixtureKind::SteadyTone,
        max_lag_frames: 63,
        reported_latency_frames: delay,
        sample_rate_hz,
        input_end_frame: fixture_frames as usize,
        tail_threshold: 0.01,
        ..settings()
    };
    // Match the repository's 1 kHz, -18 dBFS, 5-second mono 24-bit PCM fixture.
    let amplitude = 10f64.powf(-18.0 / 20.0);
    let full_scale = f64::from((1 << 23) - 1);
    let input: Vec<_> = (0..fixture_frames)
        .map(|frame| {
            let phase = std::f64::consts::TAU * 1_000.0 * f64::from(frame)
                / f64::from(options.sample_rate_hz);
            ((amplitude * phase.sin() * full_scale).round_ties_even() / full_scale) as f32
        })
        .collect();
    let output = render_delay(
        &input,
        delay as usize,
        options.max_lag_frames.max(delay) + 1,
        identity,
    );
    let bypass = Bypass {
        output: &input,
        gain_offset_db: 0.0,
    };
    let report = measure(&input, &output, options, Some(bypass)).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::NotApplicable);
    assert_eq!(report.latency.measured_frames, None);
    assert_eq!(report.latency.mismatch, None);
    assert_eq!(report.latency.polarity, None);
    assert_eq!(report.latency.confidence, None);
    let json: serde_json::Value = serde_json::from_str(&report.json().unwrap()).unwrap();
    assert_eq!(json["latency"]["outcome"]["status"], "not_applicable");
    assert_eq!(json["latency"]["reason"], "periodic fixture");
    let csv = report.csv();
    assert!(csv.contains("latency_outcome,not_applicable,status"));
    assert!(csv.contains("latency_reason,periodic fixture,text"));

    assert_eq!(report.sanity.nan_samples, 0);
    assert!(report.sanity.dc_offset_per_channel[0].unwrap().abs() < 1e-9);
    assert_eq!(
        report.tail,
        Tail::Settled {
            frames: delay as usize,
            seconds: f64::from(delay) / f64::from(options.sample_rate_hz),
        }
    );
    assert_eq!(
        report.bypass.unwrap().residual_dbfs,
        NullDb::NegativeInfinity
    );
}

#[test]
fn steady_tone_latency_is_not_applicable_when_delay_exceeds_search_range() {
    assert_no_latency_for_steady_tone(64);
}

#[test]
fn steady_tone_latency_is_not_applicable_when_delay_is_in_search_range() {
    assert_no_latency_for_steady_tone(11);
}

#[test]
fn correlation_reports_an_exact_tie_across_polarities() {
    let input = [1.0, 0.0];
    let output = [1.0, -1.0, 0.0];
    let options = Settings {
        kind: FixtureKind::Other,
        max_lag_frames: 1,
        input_end_frame: input.len(),
        ..settings()
    };
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Inconclusive);
    assert_eq!(report.latency.measured_frames, None);
    assert_eq!(report.latency.polarity, None);
    assert_eq!(report.latency.confidence, None);
    assert_eq!(report.latency.mismatch, None);
    let json: serde_json::Value = serde_json::from_str(&report.json().unwrap()).unwrap();
    assert_eq!(json["latency"]["outcome"]["status"], "inconclusive");
    assert!(report.csv().contains("latency_outcome,inconclusive,status"));
}

#[test]
fn correlation_uses_the_entire_capture_to_determine_confidence() {
    let input = [1.0, 0.0];
    let output = [1.0, 0.0, 1.0];
    let options = Settings {
        kind: FixtureKind::Other,
        max_lag_frames: 0,
        input_end_frame: input.len(),
        ..settings()
    };
    let report = measure(&input, &output, options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Measured(0));
    assert_eq!(report.latency.confidence, Some(1.0 / 2.0_f64.sqrt()));

    for (input, output) in [
        ([0.0; 2], output),
        (input, [0.0; 3]),
        (input, [1e-8, 0.0, 1.0]),
    ] {
        let report = measure(&input, &output, options, None).unwrap();
        assert_eq!(report.latency.outcome, LatencyOutcome::NoMatch);
        assert_eq!(report.latency.confidence, None);
    }

    let report = measure(&input, &[1.0, 0.0, f32::NAN], options, None).unwrap();
    assert_eq!(report.latency.outcome, LatencyOutcome::Inconclusive);
    assert_eq!(report.sanity.nan_samples, 1);
}
