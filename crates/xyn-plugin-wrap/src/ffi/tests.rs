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
