use std::{f64::consts::TAU, sync::Arc, time::Duration};

use xyn_sampler::{
    Channels, ConfigError, Envelope, Event, Interpolation, Message, ProcessError, Sampler,
    SamplerConfig, SamplerZone, TriggerMode,
};

const RATE: u32 = 8_000;

fn config(voice_count: usize) -> SamplerConfig {
    SamplerConfig {
        sample_rate: RATE,
        voice_count,
        ..SamplerConfig::default()
    }
}

fn note_on(offset: usize, key: u8) -> Event {
    Event {
        offset,
        message: Message::NoteOn {
            channel: 0,
            key,
            velocity: 127,
        },
    }
}

fn note_off(offset: usize, key: u8) -> Event {
    Event {
        offset,
        message: Message::NoteOff { channel: 0, key },
    }
}

fn sustain(offset: usize, channel: u8, down: bool) -> Event {
    Event {
        offset,
        message: Message::Sustain { channel, down },
    }
}

fn constant_zone(key: u8, amplitude: f32) -> SamplerZone {
    let mut zone = SamplerZone::new(vec![amplitude; 4096].into(), Channels::Mono, RATE);
    zone.root_key = key;
    zone.keys = key..=key;
    zone
}

fn render<const N: usize>(sampler: &mut Sampler, events: &[Event]) -> [[f32; 2]; N] {
    let mut output = [[0.0; 2]; N];
    sampler.process(&mut output, events).unwrap();
    output
}

#[test]
fn process_uses_no_allocator_during_events_and_voice_turnover() {
    let mut gated = constant_zone(60, 0.25);
    gated.mode = TriggerMode::Gated;
    gated.choke_group = Some(1);
    let sample = Arc::clone(&gated.samples);
    let mut choke = constant_zone(61, -0.5);
    choke.choke_group = Some(1);
    let other = constant_zone(62, 0.5);
    let mut sampler = Sampler::new(config(1), vec![gated, choke, other]).unwrap();
    let events = [
        sustain(0, 0, true),
        note_on(0, 60),
        note_off(9, 60),
        sustain(12, 0, false),
        note_on(13, 61),
        note_on(24, 62),
        note_on(25, 61),
        note_on(52, 60),
    ];
    let mut output = [[0.0; 2]; 200];
    let usage = allocation_counter::measure(|| sampler.process(&mut output, &events).unwrap());
    assert_eq!(usage.count_total, 0);
    assert_eq!(usage.bytes_current, 0);
    assert_eq!(Arc::strong_count(&sample), 2);
    assert!(output[80][0] > 0.2);
}

#[test]
fn an_octave_up_reads_a440_as_880_hz_with_both_interpolators() {
    let rate = 48_000;
    let source: Arc<[f32]> = (0..rate)
        .map(|i| (TAU * 440.0 * f64::from(i) / f64::from(rate)).sin() as f32)
        .collect();
    for interpolation in [Interpolation::CubicHermite, Interpolation::Linear] {
        let zone = SamplerZone::new(Arc::clone(&source), Channels::Mono, rate);
        let mut sampler = Sampler::new(
            SamplerConfig {
                sample_rate: rate,
                interpolation,
                ..config(1)
            },
            vec![zone],
        )
        .unwrap();
        let mut output = vec![[0.0; 2]; 24_000];
        sampler.process(&mut output, &[note_on(0, 72)]).unwrap();
        let crossings: Vec<f64> = output
            .windows(2)
            .enumerate()
            .skip(100)
            .filter_map(|(index, pair)| {
                let [a, b] = [f64::from(pair[0][0]), f64::from(pair[1][0])];
                (a <= 0.0 && b > 0.0).then(|| index as f64 - a / (b - a))
            })
            .collect();
        let frequency = (crossings.len() - 1) as f64 * f64::from(rate)
            / (crossings.last().unwrap() - crossings[0]);
        assert!(
            (frequency - 880.0).abs() < 0.05,
            "{interpolation:?}: {frequency} Hz"
        );
    }
}

#[test]
fn reverse_reads_the_trimmed_stereo_frames_bit_exact_at_unity() {
    let source: Vec<[f32; 2]> = (0..92)
        .map(|i| {
            if (5..13).contains(&i) || (81..89).contains(&i) {
                [0.0, 0.0]
            } else {
                let phase = (f64::from(i) + 3.0) * 0.17;
                [phase.sin() as f32, phase.cos() as f32]
            }
        })
        .collect();
    let samples: Arc<[f32]> = source.iter().flatten().copied().collect();
    let mut zone = SamplerZone::new(Arc::clone(&samples), Channels::Stereo, RATE);
    zone.trim = 5..89;
    zone.reverse = true;
    let mut sampler = Sampler::new(config(1), vec![zone]).unwrap();
    let output = render::<86>(&mut sampler, &[note_on(0, 60)]);
    for (actual, expected) in output.iter().zip(source[5..89].iter().rev()) {
        assert_eq!(actual.map(f32::to_bits), expected.map(f32::to_bits));
    }
    assert_eq!(output[84..], [[0.0; 2]; 2]);
    assert_eq!(Arc::strong_count(&samples), 2);
}

#[test]
fn stealing_and_rapid_resteals_bound_the_sample_step() {
    let mut sampler = Sampler::new(
        SamplerConfig {
            declick: Duration::from_millis(8),
            ..config(1)
        },
        vec![constant_zone(60, 1.0), constant_zone(61, -1.0)],
    )
    .unwrap();
    let output = render::<400>(
        &mut sampler,
        &[
            note_on(0, 60),
            note_on(80, 61),
            note_on(160, 60),
            note_on(161, 61),
            note_on(161, 60),
            note_on(181, 61),
        ],
    );
    assert_eq!(output[79][0], 1.0);
    assert_eq!(output[159][0], -1.0);
    assert_eq!(output[280][0], -1.0);
    let max_step = output
        .windows(2)
        .map(|pair| (pair[1][0] - pair[0][0]).abs())
        .fold(0.0, f32::max);
    assert!(max_step <= 0.032, "step was {max_step}");
}

#[test]
fn steals_released_voices_before_held_and_then_the_oldest_held_voice() {
    let mut first = constant_zone(60, 0.125);
    let mut second = constant_zone(61, 0.25);
    let mut third = constant_zone(62, 0.5);
    for zone in [&mut first, &mut second, &mut third] {
        zone.mode = TriggerMode::Gated;
        zone.envelope.release = Duration::from_secs(1);
    }
    let mut sampler = Sampler::new(config(2), vec![first, second, third]).unwrap();
    let output = render::<100>(
        &mut sampler,
        &[
            note_on(0, 60),
            note_on(2, 61),
            note_off(16, 61),
            note_on(24, 62),
            note_on(56, 61),
        ],
    );
    assert_eq!(output[12][0], 0.375);
    assert_eq!(output[40][0], 0.625);
    assert_eq!(output[80][0], 0.75);
}

#[test]
fn sustain_releases_gated_notes_on_their_channel_and_one_shots_ignore_note_off() {
    let mut gated = constant_zone(60, 0.5);
    gated.mode = TriggerMode::Gated;
    gated.envelope.release = Duration::ZERO;
    let one_shot = constant_zone(61, 0.25);
    let mut sampler = Sampler::new(config(2), vec![gated, one_shot]).unwrap();
    let mut off = note_on(20, 60);
    off.message = Message::NoteOn {
        channel: 0,
        key: 60,
        velocity: 0,
    };
    let output = render::<96>(
        &mut sampler,
        &[
            sustain(0, 0, true),
            note_on(4, 60),
            note_on(8, 61),
            note_off(16, 61),
            off,
            sustain(24, 1, false),
            sustain(40, 0, false),
        ],
    );
    assert_eq!(output[3][0], 0.0);
    assert_eq!(output[4][0], 0.0625);
    assert_eq!(output[39][0], 0.75);
    assert_eq!(output[44][0], 0.5);
    assert_eq!(output[48][0], 0.25);
    assert_eq!(output[80][0], 0.25);
}

#[test]
fn choke_fades_older_notes_without_choking_layers_on_the_same_note() {
    let mut old = constant_zone(60, 0.5);
    let mut layer_a = constant_zone(61, -0.25);
    let mut layer_b = constant_zone(61, -0.375);
    for zone in [&mut old, &mut layer_a, &mut layer_b] {
        zone.choke_group = Some(9);
    }
    let mut sampler = Sampler::new(config(3), vec![old, layer_a, layer_b]).unwrap();
    let output = render::<80>(&mut sampler, &[note_on(0, 60), note_on(16, 61)]);
    assert_eq!(output[15][0], 0.5);
    assert_eq!(output[16][0], 0.421875);
    assert_eq!(output[32][0], -0.625);
}

#[test]
fn gated_loop_continues_through_release_at_the_trim_boundary() {
    let rate = 1_000;
    let samples: Arc<[f32]> = (0..32).map(|i| i as f32 / 32.0).collect();
    let mut zone = SamplerZone::new(samples, Channels::Mono, rate);
    zone.mode = TriggerMode::Gated;
    zone.trim = 2..10;
    zone.loop_points = Some(6..10);
    zone.envelope.release = Duration::from_millis(16);
    let mut sampler = Sampler::new(
        SamplerConfig {
            sample_rate: rate,
            ..config(1)
        },
        vec![zone],
    )
    .unwrap();
    let output = render::<42>(&mut sampler, &[note_on(0, 60), note_off(11, 60)]);
    assert_eq!(output[7][0], 9.0 / 32.0);
    assert_eq!(output[8][0], 6.0 / 32.0);
    assert_eq!(output[11][0], 9.0 / 32.0);
    assert_eq!(output[12][0], 6.0 / 32.0 * 15.0 / 16.0);
    assert_eq!(output[15][0], 9.0 / 32.0 * 0.75);
    assert_eq!(output[27][0], 0.0);
}

#[test]
fn release_during_a_start_ramp_does_not_rise() {
    let mut zone = constant_zone(60, 1.0);
    zone.mode = TriggerMode::Gated;
    zone.envelope.release = Duration::ZERO;
    let mut sampler = Sampler::new(config(1), vec![zone]).unwrap();
    let output = render::<20>(&mut sampler, &[note_on(0, 60), note_off(2, 60)]);
    assert_eq!(output[1][0], 0.25);
    assert_eq!(output[2][0], 0.25);
    assert!(output[2..].windows(2).all(|pair| pair[1][0] <= pair[0][0]));
    assert_eq!(output[10][0], 0.0);
}

#[test]
fn ahdsr_uses_output_frames_and_release_starts_at_the_current_level() {
    let mut zone = constant_zone(60, 1.0);
    zone.mode = TriggerMode::Gated;
    zone.envelope = Envelope {
        attack: Duration::from_millis(4),
        hold: Duration::from_millis(2),
        decay: Duration::from_millis(4),
        sustain: 0.5,
        release: Duration::from_millis(4),
        ..Envelope::default()
    };
    let mut sampler = Sampler::new(config(1), vec![zone]).unwrap();
    let output = render::<160>(&mut sampler, &[note_on(0, 60), note_off(96, 60)]);
    for (frame, expected) in [
        (16, 0.5),
        (32, 1.0),
        (40, 1.0),
        (64, 0.75),
        (80, 0.5),
        (96, 0.5),
        (112, 0.25),
        (128, 0.0),
    ] {
        assert_eq!(output[frame], [expected; 2]);
    }
}

#[test]
fn velocity_zone_pan_gain_and_tuning_use_prepared_controls() {
    let zone1 = constant_zone(60, 1.0);
    let mut zone2 = SamplerZone::new(
        (0..256).map(|i| i as f32 / 256.0).collect(),
        Channels::Mono,
        RATE / 2,
    );
    let mut zone1 = zone1;
    zone1.velocities = 65..=127;
    zone2.velocities = 1..=64;
    zone2.gain = 2.0;
    zone2.pan = 1.0;
    zone2.coarse_semitones = 11;
    zone2.fine_cents = 100.0;
    let mut sampler = Sampler::new(config(2), vec![zone1, zone2]).unwrap();
    let event = Event {
        offset: 0,
        message: Message::NoteOn {
            channel: 0,
            key: 60,
            velocity: 64,
        },
    };
    let output = render::<32>(&mut sampler, &[event]);
    let expected = (f64::from(9.0 / 256.0_f32) * 2.0 * (64.0_f64 / 127.0).powi(2)) as f32;
    assert_eq!(output[9], [0.0, expected]);
}

#[test]
fn block_partitions_up_to_8192_frames_are_bit_identical() {
    fn run(frames: usize, block: usize) -> Vec<[u32; 2]> {
        let source: Arc<[f32]> = (0..527)
            .map(|i| (f64::from(i) * 0.31).sin() as f32)
            .collect();
        let mut zone = SamplerZone::new(source, Channels::Mono, RATE);
        zone.mode = TriggerMode::Gated;
        zone.reverse = true;
        zone.fine_cents = 37.0;
        zone.trim = 2..481;
        zone.loop_points = Some(120..320);
        zone.envelope.release = Duration::from_millis(23);
        let events = [
            note_on(2, 60),
            note_on(14, 59),
            sustain(17, 0, true),
            note_off(20, 60),
            note_on(43, 61),
            note_on(43, 62),
            sustain(92, 0, false),
            note_off(193, 61),
            note_on(197, 60),
            note_off(200, 62),
            note_off(201, 60),
            note_on(8_191, 62),
            note_off(8_192, 62),
            note_on(8_193, 60),
            note_off(12_233, 60),
        ];
        let mut sampler = Sampler::new(config(3), vec![zone]).unwrap();
        let mut output = vec![[0.0; 2]; frames];
        let mut next = 0;
        let mut shifted = Vec::with_capacity(events.len());
        for (index, chunk) in output.chunks_mut(block).enumerate() {
            let start = index * block;
            shifted.clear();
            while let Some(event) = events
                .get(next)
                .filter(|event| event.offset < start + chunk.len())
            {
                shifted.push(Event {
                    offset: event.offset - start,
                    message: event.message,
                });
                next += 1;
            }
            sampler.process(chunk, &shifted).unwrap();
        }
        output
            .into_iter()
            .map(|frame| frame.map(f32::to_bits))
            .collect()
    }
    let short = run(231, 1);
    for block in 2..=8192 {
        assert_eq!(short, run(231, block), "short sequence, block {block}");
    }
    let long = run(16_501, 1);
    for block in [2, 3, 31, 64, 127, 256, 1024, 4093, 8191, 8192] {
        assert_eq!(long, run(16_501, block), "long sequence, block {block}");
    }
}

#[test]
fn malformed_events_leave_sampler_and_output_unchanged() {
    let mut sampler = Sampler::new(config(1), vec![constant_zone(60, 1.0)]).unwrap();
    let mut output = [[-100.0; 2]; 32];
    assert_eq!(
        sampler.process(&mut output, &[note_on(0, 60), note_off(32, 60)]),
        Err(ProcessError::InvalidOffset { event: 1 })
    );
    assert_eq!(
        sampler.process(&mut output, &[note_on(8, 60), note_off(0, 60)]),
        Err(ProcessError::InvalidOffset { event: 1 })
    );
    assert_eq!(
        sampler.process(&mut output, &[note_on(0, 60), sustain(8, 16, true)]),
        Err(ProcessError::InvalidMessage { event: 1 })
    );
    assert_eq!(output, [[-100.0; 2]; 32]);
    assert_eq!(render::<32>(&mut sampler, &[]), [[0.0; 2]; 32]);

    let mut invalid = constant_zone(60, 1.0);
    invalid.loop_points = Some(0..8);
    assert!(matches!(
        Sampler::new(config(1), vec![invalid]),
        Err(ConfigError::InvalidZone { index: 0, .. })
    ));
}

#[test]
fn invalid_sampler_options_and_zone_geometry_fail_preparation() {
    let defaults = SamplerConfig::default();
    assert_eq!(defaults.sample_rate, 48_000);
    assert_eq!(defaults.voice_count, 32);
    assert_eq!(defaults.interpolation, Interpolation::CubicHermite);
    assert_eq!(defaults.declick, Duration::from_millis(1));
    for invalid in [
        SamplerConfig {
            sample_rate: 0,
            ..defaults
        },
        SamplerConfig {
            voice_count: 0,
            ..defaults
        },
        SamplerConfig {
            declick: Duration::ZERO,
            ..defaults
        },
    ] {
        assert!(matches!(
            Sampler::new(invalid, Vec::new()),
            Err(ConfigError::InvalidConfig)
        ));
    }
    let changes: [fn(&mut SamplerZone); 7] = [
        |zone| zone.root_key = 128,
        |zone| zone.trim.end += 1,
        |zone| zone.sample_rate = 0,
        |zone| zone.gain = -0.1,
        |zone| zone.pan = 1.01,
        |zone| zone.envelope.sustain = f32::NAN,
        |zone| zone.loop_points = Some(1..256),
    ];
    for change in changes {
        let mut zone = constant_zone(60, 0.125);
        change(&mut zone);
        assert!(matches!(
            Sampler::new(defaults, vec![zone]),
            Err(ConfigError::InvalidZone { index: 0, .. })
        ));
    }
}

#[test]
fn interpolation_modes_use_the_expected_fractional_sample() {
    // A generated impulse with a fractional phase of 50.5 presents
    // [0, 0, 1, 0] to the four-point kernel.
    let mut impulse = vec![0.0; 256];
    impulse[51] = 1.0;
    let zone = SamplerZone::new(impulse.into(), Channels::Mono, RATE / 2);
    for (interpolation, midpoint) in [
        (Interpolation::Linear, 0.5),
        (Interpolation::CubicHermite, 0.5625),
    ] {
        let mut sampler = Sampler::new(
            SamplerConfig {
                interpolation,
                ..config(1)
            },
            vec![zone.clone()],
        )
        .unwrap();
        let output = render::<128>(&mut sampler, &[note_on(0, 60)]);
        assert_eq!(output[101], [midpoint; 2]);
        assert_eq!(output[102], [1.0; 2]);
    }
}
