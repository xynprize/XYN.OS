use std::{env, io::Cursor};

use clack_extensions::state::PluginState;
use clack_host::{
    events::{event_types::MidiEvent, io::EventBuffer},
    prelude::{HostInfo, PluginEntry, PluginInstance},
    process::{
        PluginAudioConfiguration,
        audio_buffers::{AudioPortBuffer, AudioPortBufferType, AudioPorts, InputAudioBuffers},
    },
};
use serde_json::json;
use xyn_media::{WavEncoding, WavOptions, export_wav, hash_file};
use xyn_render::{Instrument, MidiEvent as RenderEvent, RenderPlan, Track};
use xyn_sampler::{Channels, Message, SamplerConfig, SamplerZone, TriggerMode};

use super::clap_entry;

const FRAMES: usize = 128;
const NOTE_FRAME: usize = 25;

fn instance(entry: &PluginEntry) -> PluginInstance<()> {
    let info = HostInfo::new("Xyn test", "Xyn", "", "1").unwrap();
    PluginInstance::new(|_| (), |_| (), entry, c"org.xynos.sampler", &info).unwrap()
}

fn load(plugin: &mut PluginInstance<()>, bytes: &[u8]) -> bool {
    let handle = plugin.plugin_handle();
    handle
        .get_extension::<PluginState>()
        .unwrap()
        .load(&handle, &mut Cursor::new(bytes))
        .is_ok()
}

fn save(plugin: &mut PluginInstance<()>) -> Vec<u8> {
    let handle = plugin.plugin_handle();
    let mut result = Vec::new();
    handle
        .get_extension::<PluginState>()
        .unwrap()
        .save(&handle, &mut result)
        .unwrap();
    result
}

fn render(plugin: &mut PluginInstance<()>, measure: bool) -> [[f32; FRAMES]; 2] {
    let mut processor = plugin
        .activate(
            |_, _| (),
            PluginAudioConfiguration {
                sample_rate: 48_000.0,
                min_frames_count: 1,
                max_frames_count: FRAMES as u32,
            },
        )
        .unwrap()
        .start_processing()
        .unwrap();
    let mut channels = [[0.0; FRAMES]; 2];
    let mut outputs = AudioPorts::with_capacity(2, 1);
    let mut output = outputs.with_output_buffers([AudioPortBuffer {
        latency: 0,
        channels: AudioPortBufferType::f32_output_only(
            channels.iter_mut().map(|c| c.as_mut_slice()),
        ),
    }]);
    let mut input_events = EventBuffer::new();
    input_events.push(&MidiEvent::new(NOTE_FRAME as u32, 0, [0x90, 60, 127]));
    input_events.push(&MidiEvent::new(100, 0, [0x80, 60, 0]));
    let input = input_events.as_input();
    let mut output_events = EventBuffer::new();
    let mut process = || {
        processor
            .process(
                &InputAudioBuffers::empty(),
                &mut output,
                &input,
                &mut output_events.as_output(),
                Some(0),
                None,
            )
            .unwrap();
    };
    if measure {
        let usage = allocation_counter::measure(process);
        assert_eq!(
            (
                usage.count_total,
                usage.count_current,
                usage.bytes_total,
                usage.bytes_current
            ),
            (0, 0, 0, 0),
            "{usage:?}"
        );
    } else {
        process();
    }
    plugin.deactivate(processor.stop_processing());
    channels
}

fn parity_and_state(entry: &PluginEntry, measure: bool) {
    let dir = tempfile::tempdir().unwrap();
    let asset = dir.path().canonicalize().unwrap().join("tone.wav");
    let pcm: Vec<f32> = (0..512)
        .map(|i| (i as f32 * std::f32::consts::TAU * 440.0 / 48_000.0).sin() * 0.5)
        .collect();
    export_wav(
        &asset,
        WavOptions::new(48_000, 1, WavEncoding::Float32),
        |writer| writer.write(&pcm),
    )
    .unwrap();
    let state = serde_json::to_vec(&json!({
        "version": 1,
        "zones": [{"asset": asset, "sha256": hash_file(&asset).unwrap().to_string(), "gated": true}]
    }))
    .unwrap();

    let mut plugin = instance(entry);
    assert!(load(&mut plugin, &state));
    let saved = save(&mut plugin);
    assert!(!load(&mut plugin, br#"{"version":2,"zones":[]}"#));
    let mut wrong_hash: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    wrong_hash["zones"][0]["sha256"] = "0".repeat(64).into();
    assert!(!load(
        &mut plugin,
        &serde_json::to_vec(&wrong_hash).unwrap()
    ));
    assert_eq!(
        save(&mut plugin),
        saved,
        "failed state load must preserve state"
    );
    let actual = render(&mut plugin, measure);
    assert!(actual[0][..NOTE_FRAME].iter().all(|&x| x == 0.0));
    assert!(actual[0][NOTE_FRAME..].iter().any(|x| x.abs() > 0.05));

    let mut fresh = instance(entry);
    assert!(load(&mut fresh, &saved));
    assert_eq!(render(&mut fresh, false), actual);

    let mut plan = RenderPlan::new(48_000, FRAMES, FRAMES);
    plan.tracks.push(Track::bus("sampler"));
    let mut zone = SamplerZone::new(pcm.into(), Channels::Mono, 48_000);
    zone.mode = TriggerMode::Gated;
    plan.instruments.insert(
        "sampler".into(),
        Instrument {
            config: SamplerConfig::default(),
            zones: vec![zone],
            events: vec![
                RenderEvent {
                    tick: 1,
                    message: Message::NoteOn {
                        channel: 0,
                        key: 60,
                        velocity: 127,
                    },
                },
                RenderEvent {
                    tick: 4,
                    message: Message::NoteOff {
                        channel: 0,
                        key: 60,
                    },
                },
            ],
            fade_in: None,
            fade_out: None,
        },
    );
    let mut reference = plan.prepare().unwrap();
    for (index, expected) in reference.next_block().iter().enumerate() {
        for (channel, samples) in actual.iter().enumerate() {
            assert!(
                (samples[index] - expected[channel]).abs() <= 1e-6,
                "frame {index}, channel {channel}: {} != {}",
                samples[index],
                expected[channel]
            );
        }
    }
}

#[test]
fn linked_clap_callbacks_match_render_without_allocating() {
    // SAFETY: The descriptor is the statically linked Clack export of this crate.
    let entry = unsafe { PluginEntry::load_from_raw(&clap_entry, c"xyn-sampler.clap") }.unwrap();
    parity_and_state(&entry, true);
}

#[test]
fn built_dynamic_plugin_matches_render_and_reloads_state() {
    let name = format!(
        "{}xyn_plugin_wrap{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    );
    let library = env::current_exe().unwrap().parent().unwrap().join(name);
    // SAFETY: Only the cdylib built by Cargo for this crate is loaded.
    let entry = unsafe { PluginEntry::load(library) }.unwrap();
    parity_and_state(&entry, false);
}

mod click {
    use super::*;
    use clack_extensions::render::{PluginRender, RenderMode};
    use clack_host::{
        events::{
            EventFlags, EventHeader, Pckn,
            event_types::{ParamValueEvent, TransportEvent, TransportFlags},
        },
        utils::{BeatTime, ClapId, SecondsTime},
    };

    fn instance(entry: &PluginEntry) -> PluginInstance<()> {
        let info = HostInfo::new("Xyn test", "Xyn", "", "1").unwrap();
        PluginInstance::new(|_| (), |_| (), entry, c"org.xynos.click", &info).unwrap()
    }

    fn transport(frame: u32, position: f64, tempo: f64) -> TransportEvent {
        TransportEvent {
            header: EventHeader::new_core(frame, EventFlags::empty()),
            flags: TransportFlags::HAS_BEATS_TIMELINE
                | TransportFlags::HAS_TEMPO
                | TransportFlags::HAS_TIME_SIGNATURE
                | TransportFlags::IS_PLAYING,
            song_pos_beats: BeatTime::from_float(position),
            song_pos_seconds: SecondsTime::from_bits(0),
            tempo,
            tempo_inc: 0.0,
            loop_start_beats: BeatTime::from_bits(0),
            loop_end_beats: BeatTime::from_bits(0),
            loop_start_seconds: SecondsTime::from_bits(0),
            loop_end_seconds: SecondsTime::from_bits(0),
            bar_start: BeatTime::from_bits(0),
            bar_number: 0,
            time_signature_numerator: 4,
            time_signature_denominator: 4,
        }
    }

    fn render(
        plugin: &mut PluginInstance<()>,
        frames: usize,
        blocks: &[(usize, TransportEvent)],
        events: &EventBuffer,
    ) -> Vec<f32> {
        let mut processor = plugin
            .activate(
                |_, _| (),
                PluginAudioConfiguration {
                    sample_rate: 48_000.0,
                    min_frames_count: 1,
                    max_frames_count: frames as u32,
                },
            )
            .unwrap()
            .start_processing()
            .unwrap();
        let [mut left, mut right] = [vec![f32::NAN; frames], vec![f32::NAN; frames]];
        let mut outputs = AudioPorts::with_capacity(2, 1);
        let mut output_events = EventBuffer::new();
        let empty = EventBuffer::new();
        let mut start = 0;
        for (i, &(end, transport)) in blocks.iter().enumerate() {
            let mut output = outputs.with_output_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_output_only([
                    &mut left[start..end],
                    &mut right[start..end],
                ]),
            }]);
            let input = if i == 0 { events } else { &empty }.as_input();
            let usage = allocation_counter::measure(|| {
                processor
                    .process(
                        &InputAudioBuffers::empty(),
                        &mut output,
                        &input,
                        &mut output_events.as_output(),
                        Some(start as u64),
                        Some(&transport),
                    )
                    .unwrap();
            });
            assert_eq!(usage.count_total, 0, "{usage:?}");
            assert_eq!(usage.bytes_total, 0, "{usage:?}");
            assert_eq!(usage.count_current, 0, "{usage:?}");
            assert_eq!(usage.bytes_current, 0, "{usage:?}");
            start = end;
        }
        assert_eq!(start, frames);
        plugin.deactivate(processor.stop_processing());
        assert_eq!(left, right);
        left
    }

    fn onsets(samples: &[f32]) -> Vec<(usize, f32)> {
        samples
            .iter()
            .enumerate()
            .filter_map(|(i, &sample)| {
                (sample != 0.0 && (i == 0 || samples[i - 1] == 0.0)).then_some((i, sample))
            })
            .collect()
    }

    fn entry() -> PluginEntry {
        // SAFETY: This is the statically linked Clack export of this crate.
        unsafe { PluginEntry::load_from_raw(&clap_entry, c"xyn-studio.clap") }.unwrap()
    }

    #[test]
    fn follows_host_grid_at_exact_frames_without_allocations() {
        let entry = entry();
        let mut plugin = instance(&entry);
        let frames = 96_001;
        let blocks = (0..frames)
            .step_by(512)
            .map(|start| {
                let position = start as f64 / 24_000.0;
                let mut event = transport(0, position, 120.0);
                event.bar_number = (position / 4.0).floor() as i32;
                event.bar_start = BeatTime::from_float(f64::from(event.bar_number) * 4.0);
                ((start + 512).min(frames), event)
            })
            .collect::<Vec<_>>();
        let samples = render(&mut plugin, frames, &blocks, &EventBuffer::new());
        assert_eq!(
            onsets(&samples),
            [
                (0, 0.5),
                (24_000, 0.25),
                (48_000, 0.25),
                (72_000, 0.25),
                (96_000, 0.5)
            ]
        );
    }

    #[test]
    fn tempo_event_moves_next_click_and_eighth_note_meter_sets_grid() {
        let entry = entry();
        let mut plugin = instance(&entry);
        let mut events = EventBuffer::new();
        let mut first = transport(0, 0.0, 120.0);
        first.time_signature_numerator = 3;
        first.time_signature_denominator = 8;
        let mut change = transport(6_000, 0.25, 60.0);
        change.time_signature_numerator = 3;
        change.time_signature_denominator = 8;
        events.push(&change);
        let samples = render(&mut plugin, 66_001, &[(66_001, first)], &events);
        assert_eq!(
            onsets(&samples),
            [(0, 0.5), (18_000, 0.25), (42_000, 0.25), (66_000, 0.5)]
        );
    }

    #[test]
    fn seek_uses_host_position_and_stop_cuts_the_tone() {
        let entry = entry();
        let mut plugin = instance(&entry);
        let mut events = EventBuffer::new();
        events.push(&transport(128, 2.0, 120.0));
        let mut stop = transport(256, 2.0 + 128.0 / 24_000.0, 120.0);
        stop.flags.remove(TransportFlags::IS_PLAYING);
        events.push(&stop);
        let samples = render(
            &mut plugin,
            384,
            &[(384, transport(0, 0.5, 120.0))],
            &events,
        );
        assert_eq!(onsets(&samples), [(128, 0.25)]);
        assert!(samples[256..].iter().all(|&sample| sample == 0.0));
    }

    #[test]
    fn count_in_ends_at_host_record_boundary_and_offline_render_is_silent() {
        let entry = entry();
        let mut plugin = instance(&entry);
        assert_eq!(save(&mut plugin), [1, 1]);
        assert!(!load(&mut plugin, &[1, 9]));
        assert_eq!(save(&mut plugin), [1, 1]);
        let mut events = EventBuffer::new();
        events.push(&ParamValueEvent::new(
            0,
            ClapId::new(0),
            Pckn::match_all(),
            2.0,
        ));
        events.push(&ParamValueEvent::new(
            0,
            ClapId::new(1),
            Pckn::match_all(),
            5.0,
        ));
        let mut first = transport(0, 2.0, 120.0);
        first.flags.insert(TransportFlags::IS_WITHIN_PRE_ROLL);
        first.bar_start = first.song_pos_beats;
        first.bar_number = 2;
        first.time_signature_numerator = 1;
        let mut record = transport(72_000, 5.0, 120.0);
        record.bar_number = 5;
        record.bar_start = record.song_pos_beats;
        record.flags.insert(TransportFlags::IS_RECORDING);
        record.time_signature_numerator = 1;
        events.push(&record);
        let samples = render(&mut plugin, 72_001, &[(72_001, first)], &events);
        assert_eq!(
            onsets(&samples),
            [(24_000, 0.5), (48_000, 0.5), (72_000, 0.5)]
        );

        let mut fresh = instance(&entry);
        assert!(load(&mut fresh, &save(&mut plugin)));
        assert_eq!(save(&mut fresh), [1, 2]);
        let handle = fresh.plugin_handle();
        handle
            .get_extension::<PluginRender>()
            .unwrap()
            .set(&handle, RenderMode::Offline)
            .unwrap();
        let samples = render(
            &mut fresh,
            128,
            &[(128, transport(0, 0.0, 120.0))],
            &EventBuffer::new(),
        );
        assert!(samples.iter().all(|&sample| sample == 0.0));
    }

    #[test]
    fn generic_preroll_keeps_clicking_and_truncates_stepped_count_in() {
        let entry = entry();
        let mut plugin = instance(&entry);
        let mut first = transport(0, 9.0, 120.0);
        first.flags.insert(TransportFlags::IS_WITHIN_PRE_ROLL);
        first.bar_start = first.song_pos_beats;
        first.bar_number = 9;
        first.time_signature_numerator = 1;
        let mut events = EventBuffer::new();
        events.push(&ParamValueEvent::new(
            0,
            ClapId::new(0),
            Pckn::match_all(),
            1.75,
        ));
        let samples = render(&mut plugin, 48_001, &[(48_001, first)], &events);
        assert_eq!(onsets(&samples), [(0, 0.5), (24_000, 0.5), (48_000, 0.5)]);
        assert_eq!(save(&mut plugin), [1, 1]);
        let mut events = EventBuffer::new();
        events.push(&ParamValueEvent::new(
            0,
            ClapId::new(0),
            Pckn::match_all(),
            0.75,
        ));
        let samples = render(&mut plugin, 128, &[(128, first)], &events);
        assert!(onsets(&samples).is_empty());
    }

    #[test]
    fn small_tempo_ramp_correction_keeps_boundary_beats_and_tone() {
        let entry = entry();
        let mut plugin = instance(&entry);
        let mut ramp = transport(0, 1.0 - 127.5 / 24_000.0, 120.0);
        ramp.tempo_inc = 0.000_001;
        let corrected = transport(0, 1.0 + 1.0 / 24_000.0, 120.000_128);
        let tail = transport(0, 1.0 + 9.5 / 24_000.0, 120.000_128);
        let samples = render(
            &mut plugin,
            160,
            &[(128, ramp), (136, corrected), (160, tail)],
            &EventBuffer::new(),
        );
        assert_eq!(onsets(&samples), [(128, 0.25)]);
        assert_ne!(samples[136], 0.0);
    }

    #[test]
    fn realtime_export_fixture_routes_monitor_port_away_from_programme() {
        use clack_extensions::audio_ports::{AudioPortInfoBuffer, PluginAudioPorts};
        let entry = entry();
        let mut plugin = instance(&entry);
        let handle = plugin.plugin_handle();
        let ports = handle.get_extension::<PluginAudioPorts>().unwrap();
        let mut info = AudioPortInfoBuffer::new();
        let is_monitor = ports.get(&handle, 0, false, &mut info).unwrap().name == b"Monitor out";
        let samples = render(
            &mut plugin,
            128,
            &[(128, transport(0, 0.0, 120.0))],
            &EventBuffer::new(),
        );
        assert_eq!(samples[0], 0.5, "render mode is realtime");
        let mut programme = [0.125; 128];
        let mut monitor = programme;
        for (&click, destination) in samples.iter().zip(if is_monitor {
            &mut monitor
        } else {
            &mut programme
        }) {
            *destination += click;
        }
        assert_eq!(monitor[0], 0.625);
        assert_eq!(programme, [0.125; 128]);
    }
}

/// Hosts such as maolan-plugin-host activate the plug-in first and load its state after, and
/// ignore `request_restart`. The new sound must still play from the next block, without
/// allocating on the audio thread.
#[test]
fn a_state_load_while_active_plays_from_the_next_block() {
    let dir = tempfile::tempdir().unwrap();
    let asset = dir.path().canonicalize().unwrap().join("tone.wav");
    let pcm: Vec<f32> = (0..512)
        .map(|i| (i as f32 * std::f32::consts::TAU * 440.0 / 48_000.0).sin() * 0.5)
        .collect();
    export_wav(
        &asset,
        WavOptions::new(48_000, 1, WavEncoding::Float32),
        |writer| writer.write(&pcm),
    )
    .unwrap();
    let hash = hash_file(&asset).unwrap().to_string();
    let state = |keys: [u8; 2]| {
        serde_json::to_vec(&json!({
            "version": 1,
            "zones": [{"asset": asset, "sha256": hash, "gated": true, "keys": keys}]
        }))
        .unwrap()
    };

    // SAFETY: The descriptor is the statically linked Clack export of this crate.
    let entry = unsafe { PluginEntry::load_from_raw(&clap_entry, c"xyn-sampler.clap") }.unwrap();
    let mut plugin = instance(&entry);
    let mut processor = plugin
        .activate(
            |_, _| (),
            PluginAudioConfiguration {
                sample_rate: 48_000.0,
                min_frames_count: 1,
                max_frames_count: FRAMES as u32,
            },
        )
        .unwrap()
        .start_processing()
        .unwrap();
    let block = |processor: &mut clack_host::process::StartedPluginAudioProcessor<()>,
                 measure: bool| {
        let mut channels = [[0.0_f32; FRAMES]; 2];
        let mut outputs = AudioPorts::with_capacity(2, 1);
        let mut output = outputs.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only(
                channels.iter_mut().map(|c| c.as_mut_slice()),
            ),
        }]);
        let mut events = EventBuffer::new();
        events.push(&MidiEvent::new(NOTE_FRAME as u32, 0, [0x90, 60, 127]));
        events.push(&MidiEvent::new(100, 0, [0x80, 60, 0]));
        let input = events.as_input();
        let mut output_events = EventBuffer::new();
        let mut run = || {
            processor
                .process(
                    &InputAudioBuffers::empty(),
                    &mut output,
                    &input,
                    &mut output_events.as_output(),
                    Some(0),
                    None,
                )
                .unwrap();
        };
        if measure {
            let usage = allocation_counter::measure(&mut run);
            assert_eq!((usage.count_total, usage.bytes_total), (0, 0), "{usage:?}");
        } else {
            run();
        }
        channels[0].iter().any(|x| x.abs() > 0.05)
    };

    assert!(!block(&mut processor, false), "no zones: silent");
    assert!(load(&mut plugin, &state([0, 127])));
    assert!(block(&mut processor, true), "the loaded zone plays at once");
    assert!(load(&mut plugin, &state([61, 127])));
    assert!(
        !block(&mut processor, true),
        "key 60 is outside the new zone"
    );
    assert!(!load(&mut plugin, br#"{"version":2,"zones":[]}"#));
    assert!(
        !block(&mut processor, false),
        "a failed load changes nothing"
    );
    plugin.deactivate(processor.stop_processing());
}
