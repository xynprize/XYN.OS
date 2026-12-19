//! CLAP entry, port and lifecycle glue. Clack owns the raw ABI callbacks.
use std::{
    cell::{Cell, RefCell},
    ffi::CStr,
    sync::Mutex,
};

use clack_extensions::{
    audio_ports::{
        AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
        PluginAudioPortsImpl,
    },
    note_ports::{
        NoteDialect, NoteDialects, NotePortInfo, NotePortInfoWriter, PluginNotePorts,
        PluginNotePortsImpl,
    },
    state::{PluginState, PluginStateImpl},
};
use clack_plugin::events::event_types::MidiEvent;
use clack_plugin::stream::{InputStream, OutputStream};
use clack_plugin::{entry::prelude::*, prelude::*};
use xyn_sampler::{Message, Sampler};

use crate::state::State;

mod click;

struct SamplerPlugin;

pub struct BundleEntry(PluginFactoryWrapper<Factory>);

impl std::fmt::Debug for BundleEntry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BundleEntry")
            .finish_non_exhaustive()
    }
}

impl Entry for BundleEntry {
    fn new(_bundle_path: Option<&CStr>) -> Result<Self, EntryLoadError> {
        Ok(Self(PluginFactoryWrapper::new(Factory([
            SamplerPlugin::get_descriptor(),
            click::ClickPlugin::get_descriptor(),
        ]))))
    }

    fn declare_factories<'a>(&'a self, builder: &mut EntryFactories<'a>) {
        builder.register_factory(&self.0);
    }
}

struct Factory([PluginDescriptor; 2]);

impl PluginFactoryImpl for Factory {
    fn plugin_count(&self) -> u32 {
        self.0.len() as u32
    }

    fn plugin_descriptor(&self, index: u32) -> Option<&PluginDescriptor> {
        self.0.get(index as usize)
    }

    fn create_plugin<'a>(&'a self, host: HostInfo<'a>, id: &CStr) -> Option<PluginInstance<'a>> {
        let [sampler, click] = &self.0;
        if sampler.id() == Some(id) {
            Some(create::<SamplerPlugin>(host, sampler))
        } else if click.id() == Some(id) {
            Some(create::<click::ClickPlugin>(host, click))
        } else {
            None
        }
    }
}

fn create<'a, P: DefaultPluginFactory>(
    host: HostInfo<'a>,
    descriptor: &'a PluginDescriptor,
) -> PluginInstance<'a> {
    PluginInstance::new::<P>(host, descriptor, P::new_shared, P::new_main_thread)
}

// SAFETY: Clack generates the C entry and maintains its factory lifetime.
// This module exports the single CLAP entry symbol for this library.
clack_plugin::clack_export_entry!(BundleEntry);

struct Main<'a> {
    state: RefCell<State>,
    active_rate: Cell<Option<u32>>,
    shared: &'a Shared,
}

/// A sampler handed from the main thread to the audio thread, so a state load while active
/// takes effect at the next block without a host restart (some hosts, maolan-plugin-host among
/// them, activate before loading state and ignore `request_restart`).
enum Swap {
    Empty,
    /// Built by the main thread for the active rate; the audio thread takes it.
    Pending(Sampler),
    /// The audio thread's previous sampler, left here so the main thread frees it.
    Retired(#[allow(dead_code, reason = "held only to be dropped off the audio thread")] Sampler),
}

struct Shared {
    swap: Mutex<Swap>,
}

impl PluginShared<'_> for Shared {}

struct AudioThread<'a> {
    sampler: Sampler,
    scratch: Vec<[f32; 2]>,
    shared: &'a Shared,
}

impl AudioThread<'_> {
    /// O(1) and allocation free: the audio thread only tries the lock, and the sampler it
    /// replaces is freed later on the main thread.
    fn take_pending(&mut self) {
        let Ok(mut slot) = self.shared.swap.try_lock() else {
            return;
        };
        if let Swap::Pending(_) = &*slot
            && let Swap::Pending(next) = std::mem::replace(&mut *slot, Swap::Empty)
        {
            *slot = Swap::Retired(std::mem::replace(&mut self.sampler, next));
        }
    }
}

impl Plugin for SamplerPlugin {
    type AudioProcessor<'a> = AudioThread<'a>;
    type Shared<'a> = Shared;
    type MainThread<'a> = Main<'a>;

    fn declare_extensions(builder: &mut PluginExtensions<Self>, _shared: Option<&Shared>) {
        builder.register::<PluginAudioPorts>();
        builder.register::<PluginNotePorts>();
        builder.register::<PluginState>();
    }
}

impl DefaultPluginFactory for SamplerPlugin {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new("org.xynos.sampler", "Xyn Sampler").with_features([
            c"instrument",
            c"sampler",
            c"stereo",
        ])
    }

    fn new_shared<'a>(_host: HostSharedHandle<'a>) -> Result<Shared, PluginError> {
        Ok(Shared {
            swap: Mutex::new(Swap::Empty),
        })
    }

    fn new_main_thread<'a>(
        _host: HostMainThreadHandle<'a>,
        shared: &'a Shared,
    ) -> Result<Main<'a>, PluginError> {
        Ok(Main {
            state: RefCell::new(State::default()),
            active_rate: Cell::new(None),
            shared,
        })
    }
}

impl<'a> PluginMainThread<'a, Shared> for Main<'a> {}

impl PluginAudioPortsImpl for Main<'_> {
    fn count(&self, is_input: bool) -> u32 {
        u32::from(!is_input)
    }

    fn get(&self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        stereo_output(index, is_input, b"Stereo out", writer);
    }
}

fn stereo_output(index: u32, is_input: bool, name: &[u8], writer: &mut AudioPortInfoWriter) {
    if !is_input && index == 0 {
        writer.set(&AudioPortInfo {
            id: ClapId::new(0),
            name,
            channel_count: 2,
            flags: AudioPortFlags::IS_MAIN,
            port_type: Some(AudioPortType::STEREO),
            in_place_pair: None,
        });
    }
}

impl PluginNotePortsImpl for Main<'_> {
    fn count(&self, is_input: bool) -> u32 {
        u32::from(is_input)
    }

    fn get(&self, index: u32, is_input: bool, writer: &mut NotePortInfoWriter) {
        if is_input && index == 0 {
            writer.set(&NotePortInfo {
                id: ClapId::new(0),
                name: b"MIDI in",
                supported_dialects: NoteDialects::MIDI,
                preferred_dialect: Some(NoteDialect::Midi),
            });
        }
    }
}

impl PluginStateImpl for Main<'_> {
    fn save(&self, output: &mut OutputStream) -> Result<(), PluginError> {
        self.state.borrow().save(output)?;
        Ok(())
    }

    fn load(&self, input: &mut InputStream) -> Result<(), PluginError> {
        let rate = self.active_rate.get();
        let state = State::load(input, rate.unwrap_or(48_000))?;
        if let Some(rate) = rate {
            // Built here, off the audio thread; the processor takes it at its next block.
            let sampler = state.sampler(rate)?;
            *self
                .shared
                .swap
                .lock()
                .unwrap_or_else(|err| err.into_inner()) = Swap::Pending(sampler);
        }
        self.state.replace(state);
        Ok(())
    }
}

impl<'a> PluginAudioProcessor<'a, Shared, Main<'a>> for AudioThread<'a> {
    fn activate(
        _host: HostAudioProcessorHandle<'a>,
        main: &Main<'a>,
        shared: &'a Shared,
        config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        if !(1.0..=f64::from(u32::MAX)).contains(&config.sample_rate)
            || config.sample_rate.fract() != 0.0
            || config.max_frames_count == 0
        {
            return Err(PluginError::Message("invalid sampler activation"));
        }
        let rate = config.sample_rate as u32;
        let sampler = main.state.borrow().sampler(rate)?;
        let mut scratch = Vec::new();
        scratch.try_reserve_exact(config.max_frames_count as usize)?;
        scratch.resize(config.max_frames_count as usize, [0.0; 2]);
        main.active_rate.set(Some(rate));
        // A sampler left from an earlier activation was built for that one.
        *shared.swap.lock().unwrap_or_else(|err| err.into_inner()) = Swap::Empty;
        Ok(Self {
            sampler,
            scratch,
            shared,
        })
    }

    fn deactivate(self, main: &Main<'a>) {
        main.active_rate.set(None);
        *main
            .shared
            .swap
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = Swap::Empty;
    }

    fn reset(&mut self) {
        self.sampler.reset();
    }

    /// O(frames × voices + sampler event work), constant callback space.
    fn process(
        &mut self,
        _process: Process,
        mut audio: Audio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        self.take_pending();
        let frames = audio.frames_count() as usize;
        let buffer = self
            .scratch
            .get_mut(..frames)
            .ok_or(PluginError::Message("block exceeds activation size"))?;
        let mut port = audio
            .output_port(0)
            .ok_or(PluginError::Message("missing output"))?;
        let mut channels = port
            .channels()
            .map_err(|_| PluginError::Message("invalid output buffers"))?
            .into_f32()
            .ok_or(PluginError::Message("f32 output required"))?;
        if channels.channel_count() != 2 {
            return Err(PluginError::Message("stereo output required"));
        }

        let mut cursor = 0;
        for event in events.input.iter() {
            let Some(event) = event.as_event::<MidiEvent>() else {
                continue;
            };
            let offset = event.header().time() as usize;
            if event.port_index() != 0 || offset < cursor || offset >= frames {
                continue;
            }
            if let Some(message) = midi_message(event.data()) {
                self.sampler
                    .process(&mut buffer[cursor..offset], &[])
                    .map_err(|_| PluginError::Message("sampler render failed"))?;
                self.sampler
                    .send(message)
                    .map_err(|_| PluginError::Message("invalid MIDI message"))?;
                cursor = offset;
            }
        }
        self.sampler
            .process(&mut buffer[cursor..], &[])
            .map_err(|_| PluginError::Message("sampler render failed"))?;
        for (channel, output) in channels.iter_mut().enumerate() {
            for (sample, frame) in output.iter_mut().zip(buffer.iter()) {
                *sample = frame[channel];
            }
        }
        Ok(ProcessStatus::Continue)
    }
}

fn midi_message([status, first, second]: [u8; 3]) -> Option<Message> {
    if first > 127 || second > 127 {
        return None;
    }
    let channel = status & 0xf;
    match status & 0xf0 {
        0x90 => Some(Message::NoteOn {
            channel,
            key: first,
            velocity: second,
        }),
        0x80 => Some(Message::NoteOff {
            channel,
            key: first,
        }),
        0xb0 if first == 64 => Some(Message::Sustain {
            channel,
            down: second >= 64,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
