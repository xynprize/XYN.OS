use std::sync::Arc;

use xyn_render::{
    Clip, Delay, Error, Fade, FadeCurve, Frame, Gain, PanLaw, Point, Polarity, RenderPlan, Send,
    Source, Tap, Track,
};

const SILENCE: Frame = [0.0, 0.0];

fn mono(plan: &mut RenderPlan, name: &str, samples: impl Into<Arc<[f32]>>) {
    plan.sources.insert(
        name.into(),
        Source {
            channels: 1,
            samples: samples.into(),
        },
    );
}

fn stereo(plan: &mut RenderPlan, name: &str, frames: &[Frame]) {
    plan.sources.insert(
        name.into(),
        Source {
            channels: 2,
            samples: frames.as_flattened().into(),
        },
    );
}

fn dry_track(id: &str, source: &str, start: usize, length: usize) -> Track {
    let mut track = Track::audio(id);
    track.pan = None;
    track.clips.push(Clip::new(source, start, length));
    track
}

fn send(target: &str, gain: f32, tap: Tap) -> Send {
    Send {
        target: target.into(),
        tap,
        gain,
    }
}

fn render(plan: RenderPlan) -> Vec<Frame> {
    let mut renderer = plan.prepare().unwrap();
    let mut output = Vec::new();
    loop {
        let block = renderer.next_block();
        if block.is_empty() {
            return output;
        }
        output.extend_from_slice(block);
    }
}

fn close(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn t10_three_unequal_paths_align_with_zero_sample_error() {
    let mut plan = RenderPlan::new(48_000, 1201, 64);
    mono(&mut plan, "impulse", [1.0]);
    for (id, delay, gain) in [
        ("fast", 0, 0.125),
        ("medium", 64, 0.25),
        ("slow", 1000, 0.5),
    ] {
        let mut track = dry_track(id, "impulse", 17, 1);
        track.inserts.push(Box::new(Gain(gain)));
        track.inserts.push(Box::new(Delay::new(delay)));
        if id == "medium" {
            track.output = Some("group".into());
        }
        plan.tracks.push(track);
    }
    plan.tracks.push(Track::bus("group"));

    let mut renderer = plan.prepare().unwrap();
    assert_eq!(renderer.latency_samples(), 1000);
    let mut index = 0;
    while let block @ [_, ..] = renderer.next_block() {
        for &frame in block {
            assert_eq!(
                frame,
                if index == 1017 {
                    [0.875, 0.875]
                } else {
                    SILENCE
                },
                "frame {index}"
            );
            index += 1;
        }
    }
    assert_eq!(index, 1201);
    assert!(renderer.next_block().is_empty());
}

fn mixed_plan(block_size: usize) -> RenderPlan {
    let mut plan = RenderPlan::new(48_000, 12_345, block_size);
    mono(
        &mut plan,
        "tone",
        (0..6000)
            .map(|n| ((n as f32 * 0.017).sin()) * 0.25)
            .collect::<Vec<_>>(),
    );
    let mut track = Track::audio("voice");
    track.clips.extend([
        Clip {
            fade_in: Some(Fade {
                frames: 301,
                curve: FadeCurve::Exponential,
            }),
            ..Clip::new("tone", 2, 5500)
        },
        Clip {
            source_offset: 3,
            fade_out: Some(Fade {
                frames: 91,
                curve: FadeCurve::Linear,
            }),
            ..Clip::new("tone", 4000, 5000)
        },
        Clip::new("tone", 4300, 100),
    ]);
    track.gain_automation = vec![
        Point {
            frame: 478,
            value: 0.5,
        },
        Point {
            frame: 7777,
            value: 0.125,
        },
    ];
    track.pan_automation = vec![
        Point {
            frame: 5,
            value: -0.75,
        },
        Point {
            frame: 5521,
            value: 1.0,
        },
    ];
    track.sends.push(send("echo", 0.125, Tap::PreFader));
    let mut echo = Track::bus("echo");
    echo.inserts.push(Box::new(Delay::new(127)));
    echo.inserts.push(Box::new(Polarity));
    let mut other = dry_track("bed", "tone", 3000, 3000);
    other.sends.push(send("echo", 0.25, Tap::PostFader));
    plan.master.inserts.push(Box::new(Delay::new(3)));
    plan.tracks.extend([echo, track, other]);
    plan
}

#[test]
fn t08_exact_render_length_and_block_size_invariance() {
    let expected = render(mixed_plan(1));
    assert_eq!(expected.len(), 12_345);
    assert!(expected.iter().flatten().any(|sample| sample.abs() > 0.05));
    assert!(expected.iter().flatten().all(|sample| sample.abs() < 1.0));
    for size in [64, 1000, 8192] {
        let actual = render(mixed_plan(size));
        assert_eq!(actual.len(), expected.len());
        assert!(
            actual
                .iter()
                .zip(&expected)
                .all(|(left, right)| left.map(f32::to_bits) == right.map(f32::to_bits)),
            "block size {size}"
        );
    }

    let mut renderer = RenderPlan::new(44_100, 101, 64).prepare().unwrap();
    assert_eq!(renderer.sample_rate(), 44_100);
    assert_eq!(renderer.length_frames(), 101);
    assert_eq!(renderer.next_block(), [SILENCE; 64]);
    assert_eq!(renderer.next_block(), [SILENCE; 37]);
    assert!(renderer.next_block().is_empty());
}

#[test]
fn explicit_fades_reach_zero_and_unity_with_the_expected_midpoints() {
    for (curve, midpoint) in [
        (FadeCurve::Linear, 0.5),
        (FadeCurve::EqualPower, std::f32::consts::FRAC_1_SQRT_2),
        (FadeCurve::Exponential, 0.2),
    ] {
        let mut plan = RenderPlan::new(48_000, 7, 4);
        mono(
            &mut plan,
            "constant",
            [10.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 10.0],
        );
        let mut clip = Clip::new("constant", 1, 6);
        clip.source_offset = 1;
        clip.gain = 0.5;
        clip.fade_in = Some(Fade { frames: 3, curve });
        clip.fade_out = clip.fade_in;
        let mut track = dry_track("test", "constant", 0, 1);
        track.clips = vec![clip];
        plan.tracks.push(track);
        let actual = render(plan);
        for (frame, want) in actual
            .iter()
            .zip([0.0, 0.0, midpoint, 1.0, 1.0, midpoint, 0.0])
        {
            close(frame[0], want, 1e-6);
            close(frame[1], want, 1e-6);
        }
    }
}

#[test]
fn centre_pan_is_equal_power_and_the_centre_gain_is_configurable() {
    let plan = |pan, centre| {
        let mut plan = RenderPlan::new(48_000, 1, 1);
        plan.pan_law = PanLaw { centre_db: centre };
        mono(&mut plan, "unit", [1.0]);
        let mut track = dry_track("t", "unit", 0, 1);
        track.pan = Some(pan);
        plan.tracks.push(track);
        plan
    };
    let default = PanLaw::default().centre_db;
    let [left, right] = render(plan(0.0, default))[0];
    close(20.0 * left.log10(), -3.01, 0.01);
    assert_eq!(left, right);
    close(left * left + right * right, 1.0, 1e-6);
    for pan in [-0.75, -0.3, 0.4, 0.9] {
        let [left, right] = render(plan(pan, default))[0];
        close(left * left + right * right, 1.0, 1e-6);
    }
    assert_eq!(render(plan(-1.0, default))[0], [1.0, 0.0]);
    assert_eq!(render(plan(1.0, default))[0], [0.0, 1.0]);
    let [left, right] = render(plan(0.0, 0.0))[0];
    close(left, 1.0, 1e-6);
    assert_eq!(left, right);
}

#[test]
fn sends_tap_before_or_after_the_fader_and_pan() {
    let plan = |tap| {
        let mut plan = RenderPlan::new(48_000, 1, 1);
        mono(&mut plan, "unit", [1.0]);
        let mut track = dry_track("track", "unit", 0, 1);
        track.gain = 0.5;
        track.pan = Some(-1.0);
        track.inserts.push(Box::new(Gain(0.5)));
        track.output = Some("silent bus".into());
        track.sends.push(send("wet", 0.5, tap));
        let mut silent = Track::bus("silent bus");
        silent.mute = true;
        plan.tracks.extend([track, silent, Track::bus("wet")]);
        plan
    };
    assert_eq!(render(plan(Tap::PreFader))[0], [0.25, 0.25]);
    assert_eq!(render(plan(Tap::PostFader))[0], [0.125, 0.0]);
}

#[test]
fn compensation_aligns_local_bus_clips_with_receives_and_master_inserts() {
    let mut plan = RenderPlan::new(48_000, 14, 5);
    mono(&mut plan, "impulse", [1.0]);
    let mut local = dry_track("bus", "impulse", 1, 1);
    local.inserts.push(Box::new(Delay::new(3)));
    let mut other = dry_track("source", "impulse", 1, 1);
    other.inserts.push(Box::new(Delay::new(4)));
    other.output = Some("bus".into());
    other.sends.push(send("bus", 0.5, Tap::PreFader));
    let direct = dry_track("direct", "impulse", 1, 1);
    plan.tracks.extend([other, local, direct]);
    plan.master.inserts.push(Box::new(Delay::new(2)));
    let mut expected = vec![SILENCE; 14];
    expected[10] = [3.5, 3.5];
    assert_eq!(render(plan), expected);
}

#[test]
fn mute_and_solo_gate_sources_without_muting_required_buses() {
    let plan = |solo: &str, mute: &str| {
        let mut plan = RenderPlan::new(48_000, 1, 1);
        for (id, level) in [("a", 0.125), ("b", 0.25), ("c", 0.5)] {
            mono(&mut plan, id, [level]);
            let mut track = dry_track(id, id, 0, 1);
            track.output = (id != "c").then(|| "bus".into());
            track.solo = solo == id;
            track.mute = mute == id;
            if id == "a" {
                track.sends.push(send("aux", 0.5, Tap::PreFader));
            }
            plan.tracks.push(track);
        }
        let mut bus = Track::bus("bus");
        bus.solo = solo == "bus";
        bus.mute = mute == "bus";
        plan.tracks.extend([bus, Track::bus("aux")]);
        plan
    };
    assert_eq!(render(plan("", ""))[0], [0.9375; 2]);
    assert_eq!(render(plan("", "a"))[0], [0.75; 2]);
    assert_eq!(render(plan("a", ""))[0], [0.1875; 2]);
    assert_eq!(render(plan("a", "bus"))[0], [0.0625; 2]);
    assert_eq!(render(plan("bus", ""))[0], [0.375; 2]);
}

#[test]
fn gain_and_pan_automation_ramps_follow_program_frames_through_latency() {
    let mut plan = RenderPlan::new(48_000, 9, 4);
    mono(&mut plan, "unit", [1.0; 7]);
    let mut track = dry_track("track", "unit", 0, 7);
    track.inserts.push(Box::new(Delay::new(2)));
    track.gain_automation = vec![
        Point {
            frame: 1,
            value: 0.0,
        },
        Point {
            frame: 3,
            value: 1.0,
        },
        Point {
            frame: 5,
            value: 0.0,
        },
    ];
    track.pan_automation = vec![
        Point {
            frame: 1,
            value: -1.0,
        },
        Point {
            frame: 5,
            value: 1.0,
        },
    ];
    plan.tracks.push(track);
    let output = render(plan);
    for i in [0, 1, 2, 3, 7, 8] {
        assert_eq!(output[i], SILENCE);
    }
    for (i, gain, pan) in [(4, 0.5_f32, -0.5_f32), (5, 1.0, 0.0), (6, 0.5, 0.5)] {
        close(output[i][0], gain * ((1.0 - pan) * 0.5).sqrt(), 1e-6);
        close(output[i][1], gain * ((1.0 + pan) * 0.5).sqrt(), 1e-6);
    }
}

#[test]
fn overlapping_clips_crossfade_and_a_contained_clip_returns_to_the_bed() {
    let plan = |bed: usize, start: usize, overlay: usize| {
        let mut plan = RenderPlan::new(48_000, 8, 3);
        stereo(&mut plan, "bed", &[[1.0, 0.0]; 8]);
        stereo(&mut plan, "over", &[[0.0, 1.0]; 8]);
        let mut track = dry_track("track", "bed", 0, bed);
        track.clips.insert(0, Clip::new("over", start, overlay)); // reverse chronological input
        plan.tracks.push(track);
        plan
    };

    let output = render(plan(5, 2, 5));
    assert_eq!(&output[..3], &[[1.0, 0.0]; 3]);
    close(output[3][0], std::f32::consts::FRAC_1_SQRT_2, 1e-6);
    close(output[3][1], std::f32::consts::FRAC_1_SQRT_2, 1e-6);
    assert_eq!(&output[4..7], &[[0.0, 1.0]; 3]);
    assert_eq!(output[7], SILENCE);

    let contained = render(plan(8, 1, 5));
    assert_eq!(contained[1], [1.0, 0.0]);
    assert_eq!(contained[3], [0.0, 1.0]);
    assert_eq!(contained[5], [1.0, 0.0]);
}

#[test]
fn cycle_error_names_the_closed_route() {
    let mut plan = RenderPlan::new(48_000, 64, 4);
    let mut a = Track::bus("a");
    a.output = Some("b".into());
    let mut b = Track::bus("b");
    b.sends.push(send("a", 0.1, Tap::PreFader));
    plan.tracks.extend([b, a]);
    assert_eq!(
        plan.prepare().unwrap_err(),
        Error::Cycle(vec!["a".into(), "b".into(), "a".into()])
    );
}

#[test]
fn summing_uses_track_id_order_even_when_topology_and_insertion_order_differ() {
    let plan = |reverse: bool| {
        let mut plan = RenderPlan::new(48_000, 1, 1);
        for (id, level) in [("a", 1e20), ("b", -1e20), ("c", 1.0)] {
            mono(&mut plan, id, [level]);
            plan.tracks.push(dry_track(id, id, 0, 1));
        }
        if reverse {
            plan.tracks.reverse();
        }
        plan
    };
    assert_eq!(render(plan(false)), [[1.0; 2]]);
    assert_eq!(render(plan(true)), [[1.0; 2]]);
}

#[test]
fn source_storage_is_shared_and_bad_plan_data_is_rejected() {
    let mut plan = RenderPlan::new(48_000, 1, 1);
    let samples: Arc<[f32]> = [1.0, 2.0].into();
    mono(&mut plan, "shared", samples.clone());
    plan.tracks.push(dry_track("one", "shared", 0, 1));
    plan.tracks.push(dry_track("two", "shared", 0, 1));
    let mut renderer = plan.prepare().unwrap();
    assert_eq!(Arc::strong_count(&samples), 3);
    assert_eq!(renderer.next_block(), [[2.0; 2]]);

    let mut plan = RenderPlan::new(48_000, 1, 1);
    mono(&mut plan, "shared", samples);
    let mut bad = dry_track("bad", "shared", 0, 1);
    bad.clips[0].source_offset = usize::MAX;
    plan.tracks.push(bad);
    assert!(matches!(plan.prepare(), Err(Error::InvalidClip { .. })));
    assert!(matches!(
        RenderPlan::new(48_000, 1, 8193).prepare(),
        Err(Error::InvalidPlan(_))
    ));
}

#[test]
fn block_processing_allocates_and_frees_nothing_even_across_clip_changes() {
    let mut renderer = mixed_plan(64).prepare().unwrap();
    let usage = allocation_counter::measure(|| {
        while let block @ [_, ..] = renderer.next_block() {
            std::hint::black_box(block);
        }
        std::hint::black_box(renderer.next_block());
    });
    assert_eq!(usage.count_total, 0, "{usage:?}");
    assert_eq!(usage.count_current, 0, "{usage:?}");
    assert_eq!(usage.bytes_total, 0, "{usage:?}");
    assert_eq!(usage.bytes_current, 0, "{usage:?}");
}

#[test]
fn monitor_click_is_separate_from_bounce() {
    use xyn_sampler::click::{BarTempo, Config, Metronome, Start};

    let mut monitor = Metronome::new(
        Config {
            sample_rate: 48_000,
            level: 0.5,
            start: Start::Playback { bar: 0 },
        },
        &[BarTempo {
            bar: 0,
            beats_per_bar: 4,
            bpm: 120.0,
        }],
    )
    .unwrap();
    let frames = 128;
    let mut click = vec![SILENCE; frames];
    assert_eq!(monitor.process(&mut click), None);
    assert_eq!(click[0], [0.5; 2]);
    let bounced = render(RenderPlan::new(48_000, frames, 64));
    assert_eq!(bounced, vec![SILENCE; frames]);
}

/// The strip's input stage, as the live engine (patched Maolan) applies it: polarity, swap, then
/// `side *= 1 - separation`, all before the inserts, the fader and the pan.
#[test]
fn phase_swap_and_separation_shape_the_image_before_the_fader() {
    let image = |phase_invert: bool, swap_lr: bool, stereo_separation: f32| {
        let mut plan = RenderPlan::new(48_000, 1, 1);
        stereo(&mut plan, "s", &[[0.8, 0.2]]);
        let mut track = dry_track("a", "s", 0, 1);
        track.gain = 0.5;
        track.phase_invert = phase_invert;
        track.swap_lr = swap_lr;
        track.stereo_separation = stereo_separation;
        plan.tracks.push(track);
        render(plan)[0]
    };
    let check = |actual: Frame, expected: Frame| {
        close(actual[0], expected[0], 1e-6);
        close(actual[1], expected[1], 1e-6);
    };
    // Neutral: mid 0.5, side 0.3, times the 0.5 fader.
    check(image(false, false, 0.0), [0.4, 0.1]);
    check(image(true, false, 0.0), [-0.4, -0.1]);
    check(image(false, true, 0.0), [0.1, 0.4]);
    // 1 folds to mono, -1 doubles the side, 0.5 halves it.
    check(image(false, false, 1.0), [0.25, 0.25]);
    check(image(false, false, -1.0), [0.55, -0.05]);
    check(image(false, false, 0.5), [0.325, 0.175]);
    // Swap comes before separation, phase before both.
    check(image(true, true, 0.5), [-0.175, -0.325]);
}

#[test]
fn separation_outside_minus_one_to_one_is_refused() {
    for separation in [1.5, -1.01, f32::NAN] {
        let mut plan = RenderPlan::new(48_000, 1, 1);
        stereo(&mut plan, "s", &[[0.8, 0.2]]);
        let mut track = dry_track("a", "s", 0, 1);
        track.stereo_separation = separation;
        plan.tracks.push(track);
        assert!(matches!(
            plan.prepare(),
            Err(Error::InvalidTrack {
                reason: "expected stereo separation in [-1, 1]",
                ..
            })
        ));
    }
}
