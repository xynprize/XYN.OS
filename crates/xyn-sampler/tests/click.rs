use xyn_sampler::click::{BarTempo, ClickError, Config, Metronome, Start};

const TEMPO: [BarTempo; 3] = [
    BarTempo {
        bar: 0,
        beats_per_bar: 4,
        bpm: 120.0,
    },
    BarTempo {
        bar: 1,
        beats_per_bar: 4,
        bpm: 90.0,
    },
    BarTempo {
        bar: 2,
        beats_per_bar: 3,
        bpm: 150.0,
    },
];

fn click(start: Start) -> Metronome {
    Metronome::new(
        Config {
            sample_rate: 48_000,
            level: 0.75,
            start,
        },
        &TEMPO,
    )
    .unwrap()
}

fn render(source: &mut Metronome, frames: usize, block_size: usize) -> (Vec<[f32; 2]>, Vec<usize>) {
    let mut audio = vec![[0.0; 2]; frames];
    let mut records = Vec::new();
    for (i, block) in audio.chunks_mut(block_size).enumerate() {
        if let Some(at) = source.process(block) {
            records.push(i * block_size + at);
        }
    }
    (audio, records)
}

fn click_times(audio: &[[f32; 2]]) -> Vec<(usize, bool)> {
    // Both tones start at their maximum, with distinct downbeat and beat levels.
    audio
        .iter()
        .enumerate()
        .filter_map(|(i, frame)| match *frame {
            [0.75, 0.75] => Some((i, true)),
            [0.375, 0.375] => Some((i, false)),
            _ => None,
        })
        .collect()
}

#[test]
fn clicks_land_on_exact_frames_across_tempo_and_meter_changes() {
    let (audio, events) = render(&mut click(Start::Playback { bar: 0 }), 282_000, 251);
    assert!(events.is_empty());
    assert_eq!(
        click_times(&audio),
        [
            (0, true),
            (24_000, false),
            (48_000, false),
            (72_000, false),
            (96_000, true),
            (128_000, false),
            (160_000, false),
            (192_000, false),
            (224_000, true),
            (243_200, false),
            (262_400, false),
            (281_600, true),
        ]
    );
    let (from_bar, _) = render(&mut click(Start::Playback { bar: 2 }), 58_000, 637);
    assert_eq!(from_bar, audio[224_000..]);
}

#[test]
fn record_starts_after_exact_count_in_including_bars_before_zero() {
    for (bar, count_in_bars, expected) in [
        (2, 2, 224_000),
        (2, 1, 128_000),
        (0, 2, 192_000),
        (1, 2, 192_000),
        (1, 0, 0),
    ] {
        let mut source = click(Start::Record { bar, count_in_bars });
        assert_eq!(source.record_start_frame(), Some(expected as u64));
        assert_eq!(source.process(&mut []), None);
        let (audio, indices) = render(&mut source, expected + 1, 128);
        assert_eq!(indices, [expected]);
        assert_eq!(audio[expected], [0.75; 2]);
        assert_eq!(source.process(&mut [[0.0; 2]; 64]), None);
    }
}

#[test]
fn click_and_record_offset_are_bit_identical_across_block_partitions() {
    let start = Start::Record {
        bar: 2,
        count_in_bars: 2,
    };
    let (expected, marker) = render(&mut click(start), 285_000, 1);
    assert_eq!(marker, [224_000]);
    for size in [2, 7, 64, 256, 1024, 4087, 8192] {
        let (actual, markers) = render(&mut click(start), expected.len(), size);
        assert_eq!(markers, marker);
        assert!(
            actual
                .into_iter()
                .zip(&expected)
                .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
        );
    }
}

#[test]
fn process_performs_no_allocations_at_beats_or_record_start() {
    let mut source = click(Start::Record {
        bar: 1,
        count_in_bars: 1,
    });
    let mut output = vec![[0.0; 2]; 100_000];
    let usage =
        allocation_counter::measure(|| assert_eq!(source.process(&mut output), Some(96_000)));
    assert_eq!(usage.count_total, 0);
    assert_eq!(usage.bytes_current, 0);
}

#[test]
fn invalid_meter_tempo_and_overflow_fail_in_setup() {
    let config = Config {
        sample_rate: 48_000,
        level: 0.5,
        start: Start::Playback { bar: 0 },
    };
    assert!(matches!(
        Metronome::new(config, &[]),
        Err(ClickError::InvalidTempo)
    ));
    let mut points = TEMPO;
    points[1].bpm = f64::NAN;
    assert!(matches!(
        Metronome::new(config, &points),
        Err(ClickError::InvalidTempo)
    ));
    points = TEMPO;
    points[1].beats_per_bar = 0;
    assert!(matches!(
        Metronome::new(config, &points),
        Err(ClickError::InvalidTempo)
    ));
    let config = Config {
        start: Start::Playback { bar: u64::MAX },
        ..config
    };
    assert!(matches!(
        Metronome::new(config, &TEMPO),
        Err(ClickError::TimelineOverflow)
    ));
}
