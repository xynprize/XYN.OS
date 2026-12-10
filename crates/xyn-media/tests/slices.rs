use xyn_media::{OnsetSettings, detect_onsets, grid_starts, snap_slices};

#[test]
fn finds_every_generated_click_even_in_opposite_polarity_channels() {
    let positions = [1201, 6333, 13_823, 24_998, 38_201];
    let mut samples = vec![0.0; 48_000 * 2];
    for (index, frame) in positions.into_iter().enumerate() {
        let value = 0.36 + index as f32 * 0.13;
        samples[frame * 2] = value;
        samples[frame * 2 + 1] = -value;
    }
    let onsets = detect_onsets(&samples, 2, OnsetSettings::default()).unwrap();
    assert_eq!(onsets.len(), positions.len(), "{onsets:?}");
    for (onset, expected) in onsets.iter().zip(positions) {
        assert!(
            onset.frame.abs_diff(expected) <= 1,
            "{onset:?}, expected {expected}"
        );
        assert!(onset.strength > 0.0);
    }
}

#[test]
fn sustained_tones_have_no_onsets() {
    for frequency in [55.0, 440.0, 7_111.0] {
        let samples: Vec<_> = (0..24_003)
            .map(|i| {
                0.8 * (std::f64::consts::TAU * frequency * f64::from(i) / 48_000.0).sin() as f32
            })
            .collect();
        let onsets = detect_onsets(&samples, 1, OnsetSettings::default()).unwrap();
        assert!(onsets.is_empty(), "{frequency}: {onsets:?}");
    }
}

#[test]
fn grid_and_zero_snap_produce_contiguous_nonempty_slices() {
    assert_eq!(
        grid_starts(127_000, 48_000, 120.0, 2).unwrap(),
        [48_000, 96_000]
    );
    let samples = [-1.0, -0.5, 0.0, 0.25, 0.5, -0.125, -0.25, -0.5, -0.75, -1.0];
    let slices = snap_slices(&samples, 1, &[0, 4, 7, 9], 3).unwrap();
    assert_eq!(slices, [0..2, 2..5, 5..9, 9..10]);
    assert!(snap_slices(&samples, 1, &[4, 2], 3).is_err());
    assert!(grid_starts(100, 48_000, 0.0, 2).is_err());
}

#[test]
fn a_click_that_peaks_in_the_last_complete_window_is_found() {
    let mut samples = vec![0.0; 4096];
    samples[3730] = 1.0;
    let onsets = detect_onsets(&samples, 1, OnsetSettings::default()).unwrap();
    assert_eq!(onsets.len(), 1, "{onsets:?}");
    assert_eq!(onsets[0].frame, 3730);
}

#[test]
fn a_snap_lands_on_an_exact_zero_between_negative_samples() {
    let samples = [-0.5, -0.5, 0.0, -0.5, -0.5];
    assert_eq!(snap_slices(&samples, 1, &[4], 3).unwrap(), [0..2, 2..5]);
    // A crossing between nonzero samples still counts.
    let samples = [0.5, 0.5, -0.5, -0.5, -0.5];
    assert_eq!(snap_slices(&samples, 1, &[4], 3).unwrap(), [0..2, 2..5]);
}
