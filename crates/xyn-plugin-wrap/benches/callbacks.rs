use std::hint::black_box;

use clack_extensions::state::PluginState;
use clack_host::{
    events::{
        EventFlags, EventHeader,
        event_types::{MidiEvent, TransportEvent, TransportFlags},
        io::EventBuffer,
    },
    prelude::{HostInfo, PluginEntry, PluginInstance},
    process::{
        PluginAudioConfiguration,
        audio_buffers::{AudioPortBuffer, AudioPortBufferType, AudioPorts, InputAudioBuffers},
    },
    utils::{BeatTime, SecondsTime},
};
use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use serde_json::json;
use xyn_media::{WavEncoding, WavOptions, export_wav, hash_file};
use xyn_plugin_wrap::BundleEntry;

fn callbacks(criterion: &mut Criterion) {
    let fixture = tempfile::tempdir().unwrap();
    let asset = fixture.path().canonicalize().unwrap().join("tone.wav");
    let pcm: Vec<f32> = (0..1024)
        .map(|frame| 0.125 * (frame as f32 * std::f32::consts::TAU / 64.0).sin())
        .collect();
    export_wav(
        &asset,
        WavOptions::new(48_000, 1, WavEncoding::Float32),
        |writer| writer.write(&pcm),
    )
    .unwrap();
    let state = serde_json::to_vec(&json!({
        "version": 1,
        "zones": [{"asset": asset, "sha256": hash_file(&asset).unwrap().to_string()}]
    }))
    .unwrap();

    let entry = PluginEntry::load_from_clack::<BundleEntry>(c"Xyn.clap").unwrap();
    let host = HostInfo::new("Xyn benchmark", "Xyn", "", "1").unwrap();
    let downbeat = TransportEvent {
        header: EventHeader::new_core(0, EventFlags::empty()),
        flags: TransportFlags::HAS_BEATS_TIMELINE
            | TransportFlags::HAS_TEMPO
            | TransportFlags::HAS_TIME_SIGNATURE
            | TransportFlags::IS_PLAYING,
        song_pos_beats: BeatTime::from_bits(0),
        song_pos_seconds: SecondsTime::from_bits(0),
        tempo: 120.0,
        tempo_inc: 0.0,
        loop_start_beats: BeatTime::from_bits(0),
        loop_end_beats: BeatTime::from_bits(0),
        loop_start_seconds: SecondsTime::from_bits(0),
        loop_end_seconds: SecondsTime::from_bits(0),
        bar_start: BeatTime::from_bits(0),
        bar_number: 0,
        time_signature_numerator: 4,
        time_signature_denominator: 4,
    };

    let mut group = criterion.benchmark_group("cloud-only/clap-stereo-48000");
    for frames in [64, 128, 1024] {
        group.throughput(Throughput::Elements(frames as u64));
        for (name, id) in [
            ("sampler-note-on", c"org.xynos.sampler"),
            ("click-downbeat", c"org.xynos.click"),
        ] {
            let mut plugin = PluginInstance::<()>::new(|_| (), |_| (), &entry, id, &host).unwrap();
            let mut events = EventBuffer::new();
            let transport = if id == c"org.xynos.sampler" {
                let handle = plugin.plugin_handle();
                handle
                    .get_extension::<PluginState>()
                    .unwrap()
                    .load(&handle, &mut state.as_slice())
                    .unwrap();
                events.push(&MidiEvent::new(0, 0, [0x90, 60, 127]));
                None
            } else {
                Some(&downbeat)
            };
            let mut processor = plugin
                .activate(
                    |_, _| (),
                    PluginAudioConfiguration {
                        sample_rate: 48_000.0,
                        min_frames_count: frames as u32,
                        max_frames_count: frames as u32,
                    },
                )
                .unwrap()
                .start_processing()
                .unwrap();

            let mut samples = [vec![0.0; frames], vec![0.0; frames]];
            let mut ports = AudioPorts::with_capacity(2, 1);
            let mut outputs = ports.with_output_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_output_only(
                    samples.iter_mut().map(Vec::as_mut_slice),
                ),
            }]);
            let inputs = InputAudioBuffers::empty();
            let events = events.as_input();
            let mut output_events = EventBuffer::new();
            let mut sequence = 0;
            group.bench_function(BenchmarkId::new(name, frames), |bencher| {
                bencher.iter(|| {
                    // Repeat a note start or a seek to the downbeat in each block.
                    let status = processor
                        .process(
                            &inputs,
                            &mut outputs,
                            &events,
                            &mut output_events.as_output(),
                            Some(sequence),
                            transport,
                        )
                        .unwrap();
                    sequence += frames as u64;
                    black_box(status);
                });
            });
            plugin.deactivate(processor.stop_processing());
        }
    }
    group.finish();
}

criterion_group!(benches, callbacks);
criterion_main!(benches);
