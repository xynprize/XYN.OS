//! The channel-sampler features: start offset, ping-pong loops, declick
//! modes, envelope delay and tension, modulation targets and the filter.

use std::{sync::Arc, time::Duration};

use xyn_sampler::{
    Channels, Declick, Envelope, Event, FilterKind, Lfo, LfoShape, LoopMode, Message, ModEnvelope,
    Sampler, SamplerConfig, SamplerZone, TriggerMode,
};

const RATE: u32 = 8_000;

fn config() -> SamplerConfig {
    SamplerConfig {
        sample_rate: RATE,
        voice_count: 4,
        ..SamplerConfig::default()
    }
}

fn on(offset: usize) -> Event {
    Event {
        offset,
        message: Message::NoteOn {
            channel: 0,
            key: 60,
            velocity: 127,
        },
    }
}

fn off(offset: usize) -> Event {
    Event {
        offset,
        message: Message::NoteOff {
            channel: 0,
            key: 60,
        },
    }
}

fn ramp(frames: usize) -> Arc<[f32]> {
    (0..frames)
        .map(|i| i as f32 / frames as f32)
        .collect::<Vec<_>>()
        .into()
}

fn run(zone: SamplerZone, frames: usize, events: &[Event]) -> Vec<[f32; 2]> {
    let mut sampler = Sampler::new(config(), vec![zone]).unwrap();
    let mut out = vec![[0.0; 2]; frames];
    sampler.process(&mut out, events).unwrap();
    out
}

#[test]
fn start_offset_skips_into_the_sample() {
    let mut zone = SamplerZone::new(ramp(1000), Channels::Mono, RATE);
    zone.start_offset = 0.5;
    zone.declick = Declick::Off;
    let out = run(zone, 4, &[on(0)]);
    assert_eq!(out[0][0], 0.5);
    assert_eq!(out[1][0], 0.501);
}

#[test]
fn transient_declick_keeps_the_attack_and_generic_fades_it() {
    let pcm: Arc<[f32]> = vec![1.0; 400].into();
    let mut zone = SamplerZone::new(pcm, Channels::Mono, RATE);
    zone.declick = Declick::Transient;
    assert_eq!(run(zone.clone(), 2, &[on(0)])[0][0], 1.0);
    zone.declick = Declick::Generic;
    assert!(run(zone, 2, &[on(0)])[0][0] < 0.2);
}

#[test]
fn ping_pong_bounces_between_the_loop_points() {
    let mut zone = SamplerZone::new(ramp(100), Channels::Mono, RATE);
    zone.mode = TriggerMode::Gated;
    zone.loop_points = Some(10..20);
    zone.loop_mode = LoopMode::PingPong;
    zone.declick = Declick::Off;
    let out = run(zone, 40, &[on(0)]);
    let read: Vec<i32> = out.iter().map(|f| (f[0] * 100.0).round() as i32).collect();
    assert_eq!(&read[17..23], &[17, 18, 19, 18, 17, 16]);
    assert_eq!(&read[26..31], &[12, 11, 10, 11, 12]);
}

#[test]
fn envelope_delay_and_tension_shape_the_level() {
    let pcm: Arc<[f32]> = vec![1.0; 4000].into();
    let mut zone = SamplerZone::new(pcm, Channels::Mono, RATE);
    zone.declick = Declick::Off;
    zone.envelope = Envelope {
        delay: Duration::from_millis(1),
        attack: Duration::from_millis(10),
        attack_tension: 1.0,
        ..Envelope::default()
    };
    let out = run(zone, 100, &[on(0)]);
    assert_eq!(out[7][0], 0.0, "silent during the delay");
    // 40 of 80 attack frames: a straight line gives 0.5, tension 1 gives 0.5^4.
    assert!((out[8 + 40][0] - 0.0625).abs() < 1e-6, "{}", out[48][0]);
}

fn period(signal: &[f32]) -> f64 {
    let crossings: Vec<usize> = (1..signal.len())
        .filter(|i| signal[i - 1] < 0.0 && signal[*i] >= 0.0)
        .collect();
    (crossings[crossings.len() - 1] - crossings[0]) as f64 / (crossings.len() - 1) as f64
}

fn sine(frames: usize, period: f64) -> Arc<[f32]> {
    (0..frames)
        .map(|i| (std::f64::consts::TAU * i as f64 / period).sin() as f32)
        .collect::<Vec<_>>()
        .into()
}

#[test]
fn pitch_envelope_raises_the_note_by_its_range() {
    let mut zone = SamplerZone::new(sine(8000, 40.0), Channels::Mono, RATE);
    zone.modulation.pitch.envelope = ModEnvelope {
        enabled: true,
        amount: 1.0,
        shape: Envelope::default(),
    };
    zone.modulation.pitch_range_semitones = 12.0;
    let out = run(zone, 2000, &[on(0)]);
    let left: Vec<f32> = out.iter().map(|f| f[0]).collect();
    let p = period(&left[100..1900]);
    assert!(
        (p - 20.0).abs() < 0.2,
        "an octave up halves the period: {p}"
    );
}

#[test]
fn pan_lfo_moves_the_sound_between_sides() {
    let pcm: Arc<[f32]> = vec![1.0; 8000].into();
    let mut zone = SamplerZone::new(pcm, Channels::Mono, RATE);
    zone.modulation.pan.lfo = Lfo {
        enabled: true,
        amount: 1.0,
        shape: LfoShape::Pulse,
        rate_hz: 10.0,
        ..Lfo::default()
    };
    let out = run(zone, 800, &[on(0)]);
    // First half cycle panned right, the second left.
    assert_eq!(out[100], [0.0, 1.0]);
    assert_eq!(out[500], [1.0, 0.0]);
}

#[test]
fn volume_lfo_is_a_tremolo_that_never_exceeds_full_level() {
    let pcm: Arc<[f32]> = vec![1.0; 8000].into();
    let mut zone = SamplerZone::new(pcm, Channels::Mono, RATE);
    zone.modulation.volume_lfo = Lfo {
        enabled: true,
        amount: 0.5,
        shape: LfoShape::Pulse,
        rate_hz: 10.0,
        ..Lfo::default()
    };
    let out = run(zone, 800, &[on(0)]);
    assert_eq!(out[100][0], 1.0);
    assert_eq!(out[500][0], 0.5);
}

#[test]
fn negative_tremolo_dips_at_the_wave_top_and_fades_in_with_the_attack() {
    let pcm: Arc<[f32]> = vec![1.0; 8000].into();
    let mut zone = SamplerZone::new(pcm, Channels::Mono, RATE);
    zone.modulation.volume_lfo = Lfo {
        enabled: true,
        amount: -0.5,
        shape: LfoShape::Pulse,
        rate_hz: 10.0,
        ..Lfo::default()
    };
    let out = run(zone.clone(), 800, &[on(0)]);
    assert_eq!(out[100][0], 0.5, "the top of the wave dips");
    assert_eq!(out[500][0], 1.0);
    zone.modulation.volume_lfo.delay = Duration::from_millis(100);
    let out = run(zone, 800, &[on(0)]);
    assert_eq!(out[100][0], 1.0, "full level during the delay");
}

#[test]
fn filter_cutoff_follows_mod_x() {
    let render = |x_amount: f32| {
        let mut zone = SamplerZone::new(sine(8000, 4.0), Channels::Mono, RATE);
        zone.filter.kind = FilterKind::LowPass24;
        zone.filter.cutoff = 0.3;
        if x_amount != 0.0 {
            zone.modulation.mod_x.envelope = ModEnvelope {
                enabled: true,
                amount: x_amount,
                shape: Envelope::default(),
            };
        }
        let out = run(zone, 2000, &[on(0)]);
        out[1000..].iter().fold(0.0f32, |p, f| p.max(f[0].abs()))
    };
    // 2 kHz against a ~158 Hz cutoff is gone; mod X opens it fully.
    assert!(render(0.0) < 0.01);
    assert!(render(0.7) > 0.9);
}

#[test]
fn mod_envelopes_keep_releasing_after_note_off() {
    let pcm: Arc<[f32]> = vec![1.0; 8000].into();
    let mut zone = SamplerZone::new(pcm, Channels::Mono, RATE);
    zone.mode = TriggerMode::Gated;
    zone.envelope.release = Duration::from_millis(100);
    zone.modulation.pan.envelope = ModEnvelope {
        enabled: true,
        amount: 1.0,
        shape: Envelope {
            release: Duration::from_millis(50),
            ..Envelope::default()
        },
    };
    let out = run(zone, 1000, &[on(0), off(100)]);
    assert_eq!(out[50][0], 0.0, "held: fully right");
    assert!(out[100 + 200][0] > 0.0, "released: drifting back to centre");
    assert!(out[100 + 500][0] > 0.0 && out[100 + 500][0] < 0.5);
}

#[test]
fn bad_feature_values_are_refused() {
    let base = SamplerZone::new(ramp(100), Channels::Mono, RATE);
    let mut zone = base.clone();
    zone.start_offset = 1.0;
    assert!(Sampler::new(config(), vec![zone]).is_err());
    let mut zone = base.clone();
    zone.loop_mode = LoopMode::PingPong;
    assert!(
        Sampler::new(config(), vec![zone]).is_err(),
        "ping-pong without loop"
    );
    let mut zone = base.clone();
    zone.filter.cutoff = 1.5;
    assert!(Sampler::new(config(), vec![zone]).is_err());
    let mut zone = base;
    zone.envelope.decay_tension = 2.0;
    assert!(Sampler::new(config(), vec![zone]).is_err());
}

#[test]
fn modulated_voices_allocate_nothing_while_playing() {
    let mut zone = SamplerZone::new(sine(8000, 40.0), Channels::Mono, RATE);
    zone.mode = TriggerMode::Gated;
    zone.loop_points = Some(100..4000);
    zone.loop_mode = LoopMode::PingPong;
    zone.filter.kind = FilterKind::LowPass;
    zone.modulation.pitch.lfo = Lfo {
        enabled: true,
        amount: 0.1,
        ..Lfo::default()
    };
    zone.modulation.mod_x.envelope.enabled = true;
    zone.modulation.mod_x.envelope.amount = -0.5;
    let mut sampler = Sampler::new(config(), vec![zone]).unwrap();
    let mut out = vec![[0.0; 2]; 512];
    let counts = allocation_counter::measure(|| {
        for _ in 0..8 {
            sampler.process(&mut out, &[on(0), off(300)]).unwrap();
        }
    });
    assert_eq!(counts.count_total, 0);
}
