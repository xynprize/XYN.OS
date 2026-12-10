use std::{
    ffi::CStr,
    fmt::Write as _,
    io::{Read as _, Write as _},
    sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering::Relaxed},
};

use clack_extensions::{
    audio_ports::{AudioPortInfoWriter, PluginAudioPorts, PluginAudioPortsImpl},
    params::{
        ParamDisplayWriter, ParamInfo, ParamInfoFlags, ParamInfoWriter, PluginAudioProcessorParams,
        PluginMainThreadParams, PluginParams,
    },
    render::{PluginRender, PluginRenderImpl, RenderMode},
    state::{PluginState, PluginStateImpl},
};
use clack_plugin::{
    entry::DefaultPluginFactory,
    events::{
        UnknownEvent,
        event_types::{ParamValueEvent, TransportEvent, TransportFlags},
        io::{InputEvents, OutputEvents},
    },
    prelude::*,
    stream::{InputStream, OutputStream},
    utils::Cookie,
};
use xyn_sampler::click::ClickVoice;

use super::stereo_output;

const COUNT_IN: ClapId = ClapId::new(0);
const RECORD_BAR: ClapId = ClapId::new(1);
const UNSCHEDULED: i64 = i32::MIN as i64 - 1;
const DEFAULT_BARS: u32 = 1;
const MAX_BARS: u32 = 8;
// Accommodate host fixed-point rounding and incremental floating-point phase.
const BEAT_EPSILON: f64 = 1e-8;

pub(super) struct ClickPlugin;

pub(super) struct Settings {
    bars: AtomicU32,
    offline: AtomicBool,
    record_bar: AtomicI64,
}

pub(super) struct Main<'a>(&'a Settings);

pub(super) struct AudioThread<'a> {
    settings: &'a Settings,
    beats_per_bpm_sample: f64,
    voice: ClickVoice,
    grid: Option<Grid>,
    pre_roll: bool,
}

impl Plugin for ClickPlugin {
    type Shared<'a> = Settings;
    type MainThread<'a> = Main<'a>;
    type AudioProcessor<'a> = AudioThread<'a>;

    fn declare_extensions(builder: &mut PluginExtensions<Self>, _shared: Option<&Settings>) {
        builder.register::<PluginAudioPorts>();
        builder.register::<PluginParams>();
        builder.register::<PluginRender>();
        builder.register::<PluginState>();
    }
}

impl DefaultPluginFactory for ClickPlugin {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new("org.xynos.click", "Xyn Click").with_features([
            c"instrument",
            c"utility",
            c"stereo",
        ])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<Settings, PluginError> {
        Ok(Settings {
            bars: AtomicU32::new(DEFAULT_BARS),
            offline: AtomicBool::new(false),
            record_bar: AtomicI64::new(UNSCHEDULED),
        })
    }

    fn new_main_thread<'a>(
        _host: HostMainThreadHandle<'a>,
        shared: &'a Settings,
    ) -> Result<Main<'a>, PluginError> {
        Ok(Main(shared))
    }
}

impl PluginShared<'_> for Settings {}
impl<'a> PluginMainThread<'a, Settings> for Main<'a> {}

impl PluginAudioPortsImpl for Main<'_> {
    fn count(&self, is_input: bool) -> u32 {
        u32::from(!is_input)
    }

    fn get(&self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        stereo_output(index, is_input, b"Monitor out", writer);
    }
}

impl PluginRenderImpl for Main<'_> {
    fn has_hard_realtime_requirement(&self) -> bool {
        false
    }

    fn set(&self, mode: RenderMode) -> Result<(), PluginError> {
        self.0.offline.store(mode == RenderMode::Offline, Relaxed);
        Ok(())
    }
}

impl PluginStateImpl for Main<'_> {
    fn save(&self, output: &mut OutputStream) -> Result<(), PluginError> {
        output.write_all(&[1, self.0.bars.load(Relaxed) as u8])?;
        Ok(())
    }

    fn load(&self, input: &mut InputStream) -> Result<(), PluginError> {
        let mut bytes = [0; 2];
        input.read_exact(&mut bytes)?;
        let [1, bars] = bytes else {
            return Err(PluginError::Message("invalid click state version"));
        };
        if u32::from(bars) > MAX_BARS {
            return Err(PluginError::Message("invalid click count-in"));
        }
        self.0.bars.store(u32::from(bars), Relaxed);
        Ok(())
    }
}

fn count_in_value(value: f64) -> Option<u32> {
    (0.0..=f64::from(MAX_BARS))
        .contains(&value)
        .then_some(value as u32)
}

fn record_bar_value(value: f64) -> Option<i64> {
    (UNSCHEDULED as f64..=f64::from(i32::MAX))
        .contains(&value)
        .then_some(value as i64)
}

impl Settings {
    fn apply(&self, event: &UnknownEvent) {
        let Some(event) = event.as_event::<ParamValueEvent>() else {
            return;
        };
        match event.param_id() {
            Some(COUNT_IN) => {
                if let Some(value) = count_in_value(event.value()) {
                    self.bars.store(value, Relaxed);
                }
            }
            Some(RECORD_BAR) => {
                if let Some(value) = record_bar_value(event.value()) {
                    self.record_bar.store(value, Relaxed);
                }
            }
            _ => {}
        }
    }

    fn flush(&self, input: &InputEvents) {
        for event in input.iter() {
            self.apply(event);
        }
    }
}

impl PluginMainThreadParams for Main<'_> {
    fn count(&self) -> u32 {
        2
    }

    fn get_info(&self, index: u32, writer: &mut ParamInfoWriter) {
        if index == 0 {
            writer.set(&ParamInfo {
                id: COUNT_IN,
                flags: ParamInfoFlags::IS_STEPPED | ParamInfoFlags::IS_AUTOMATABLE,
                cookie: Cookie::empty(),
                name: b"Count-in bars",
                module: b"",
                min_value: 0.0,
                max_value: f64::from(MAX_BARS),
                default_value: f64::from(DEFAULT_BARS),
            });
        } else if index == 1 {
            writer.set(&ParamInfo {
                id: RECORD_BAR,
                flags: ParamInfoFlags::IS_STEPPED | ParamInfoFlags::IS_HIDDEN,
                cookie: Cookie::empty(),
                name: b"Record start bar",
                module: b"",
                min_value: UNSCHEDULED as f64,
                max_value: f64::from(i32::MAX),
                default_value: UNSCHEDULED as f64,
            });
        }
    }

    fn get_value(&self, id: ClapId) -> Option<f64> {
        match id {
            COUNT_IN => Some(f64::from(self.0.bars.load(Relaxed))),
            RECORD_BAR => Some(self.0.record_bar.load(Relaxed) as f64),
            _ => None,
        }
    }

    fn value_to_text(
        &self,
        id: ClapId,
        value: f64,
        writer: &mut ParamDisplayWriter,
    ) -> std::fmt::Result {
        let value = match id {
            COUNT_IN => count_in_value(value).map(i64::from),
            RECORD_BAR => record_bar_value(value),
            _ => None,
        }
        .ok_or(std::fmt::Error)?;
        write!(writer, "{value}")
    }

    fn text_to_value(&self, id: ClapId, text: &CStr) -> Option<f64> {
        let value = text.to_str().ok()?.parse().ok()?;
        match id {
            COUNT_IN => count_in_value(value).map(f64::from),
            RECORD_BAR => record_bar_value(value).map(|bar| bar as f64),
            _ => None,
        }
    }

    fn flush(&self, input: &InputEvents, _output: &mut OutputEvents) {
        self.0.flush(input);
    }
}

impl PluginAudioProcessorParams for AudioThread<'_> {
    fn flush(&mut self, input: &InputEvents, _output: &mut OutputEvents) {
        self.settings.flush(input);
    }
}

#[derive(Clone, Copy)]
struct Grid {
    position: f64,
    previous: Option<f64>,
    bar_start: f64,
    bar: i64,
    beats_per_bar: i64,
    beat: f64,
    tempo: f64,
    tempo_inc: f64,
}

impl Grid {
    fn from_event(event: &TransportEvent) -> Option<Self> {
        let required = TransportFlags::HAS_BEATS_TIMELINE
            | TransportFlags::HAS_TEMPO
            | TransportFlags::HAS_TIME_SIGNATURE;
        let running = TransportFlags::IS_PLAYING | TransportFlags::IS_WITHIN_PRE_ROLL;
        if !event.flags.contains(required)
            || !event.flags.intersects(running)
            || !event.time_signature_denominator.is_power_of_two()
            || event.time_signature_numerator == 0
            || !event.tempo.is_finite()
            || event.tempo <= 0.0
            || !event.tempo_inc.is_finite()
        {
            return None;
        }

        let position = event.song_pos_beats.to_float();
        Some(Self {
            position,
            previous: None,
            bar_start: event.bar_start.to_float(),
            bar: i64::from(event.bar_number),
            beats_per_bar: i64::from(event.time_signature_numerator),
            beat: 4.0 / f64::from(event.time_signature_denominator),
            tempo: event.tempo,
            tempo_inc: event.tempo_inc,
        })
    }

    fn beat_index(self, position: f64) -> i64 {
        ((position - self.bar_start + BEAT_EPSILON) / self.beat).floor() as i64
    }
}

impl AudioThread<'_> {
    fn transport(&mut self, transport: Option<&TransportEvent>) {
        let Some((event, mut grid)) =
            transport.and_then(|event| Some((event, Grid::from_event(event)?)))
        else {
            self.grid = None;
            self.pre_roll = false;
            self.voice.reset();
            return;
        };
        if let Some(previous) = self.grid
            && (previous.position - grid.position).abs()
                <= (2.0 * previous.tempo.max(grid.tempo) * self.beats_per_bpm_sample)
                    .min(grid.beat / 8.0)
                    + BEAT_EPSILON
        {
            grid.previous = previous.previous;
        } else {
            self.voice.reset();
        }
        self.pre_roll = event.flags.contains(TransportFlags::IS_WITHIN_PRE_ROLL);
        self.grid = Some(grid);
    }

    fn sample(&mut self, bars: u32, record_bar: i64, offline: bool) -> f32 {
        let Some(grid) = self.grid.as_mut() else {
            return 0.0;
        };
        if !grid.tempo.is_finite() || grid.tempo <= 0.0 || !grid.position.is_finite() {
            self.transport(None);
            return 0.0;
        }
        let beat = grid.beat_index(grid.position);
        let bar = grid.bar.saturating_add(beat.div_euclid(grid.beats_per_bar));
        // Generic CLAP reports pre-roll but no destination. In that
        // case the host chooses its duration, and zero still mutes it.
        let audible = !offline
            && (!self.pre_roll
                || (bars != 0
                    && (record_bar == UNSCHEDULED
                        || (record_bar - i64::from(bars)..record_bar).contains(&bar))));
        let crossed_beat = grid.previous.map_or_else(
            || (grid.position - grid.bar_start - beat as f64 * grid.beat).abs() <= BEAT_EPSILON,
            |previous| beat > grid.beat_index(previous),
        );
        if !audible {
            self.voice.reset();
        } else if crossed_beat {
            self.voice.trigger(beat.rem_euclid(grid.beats_per_bar) == 0);
        }
        // Keep the last crossed phase until a small backward correction catches up.
        grid.previous = Some(
            grid.previous
                .map_or(grid.position, |prior| prior.max(grid.position)),
        );
        grid.position += grid.tempo * self.beats_per_bpm_sample;
        grid.tempo += grid.tempo_inc;
        self.voice.next_sample()
    }
}

impl<'a> PluginAudioProcessor<'a, Settings, Main<'a>> for AudioThread<'a> {
    fn activate(
        _host: HostAudioProcessorHandle<'a>,
        _main: &Main<'a>,
        settings: &'a Settings,
        config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        if !(1.0..=f64::from(u32::MAX)).contains(&config.sample_rate)
            || config.sample_rate.fract() != 0.0
            || config.max_frames_count == 0
        {
            return Err(PluginError::Message("invalid click activation"));
        }
        let voice = ClickVoice::new(config.sample_rate as u32, 0.5)?;
        Ok(Self {
            settings,
            voice,
            beats_per_bpm_sample: (60.0 * config.sample_rate).recip(),
            grid: None,
            pre_roll: false,
        })
    }

    fn reset(&mut self) {
        self.transport(None);
    }

    // O(frames + events) time and constant callback space.
    fn process(
        &mut self,
        process: Process,
        mut audio: Audio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        let mut port = audio
            .output_port(0)
            .ok_or(PluginError::Message("missing click output"))?;
        let mut channels = port
            .channels()
            .map_err(|_| PluginError::Message("invalid click output buffers"))?
            .into_f32()
            .ok_or(PluginError::Message("f32 click output required"))?;
        if channels.channel_count() != 2 {
            return Err(PluginError::Message("stereo click output required"));
        }
        let (mut left, mut right) = channels.split_at_mut(1);
        let left = left
            .channel_mut(0)
            .ok_or(PluginError::Message("missing left channel"))?;
        let right = right
            .channel_mut(0)
            .ok_or(PluginError::Message("missing right channel"))?;

        self.transport(process.transport);
        let offline = self.settings.offline.load(Relaxed);
        let mut bars = self.settings.bars.load(Relaxed);
        let mut record_bar = self.settings.record_bar.load(Relaxed);
        let mut input = events.input.iter().peekable();
        for (frame, (left, right)) in left.iter_mut().zip(right).enumerate() {
            while let Some(event) = input.next_if(|event| event.header().time() as usize <= frame) {
                if let Some(transport) = event.as_event::<TransportEvent>() {
                    self.transport(Some(transport));
                } else {
                    self.settings.apply(event);
                    bars = self.settings.bars.load(Relaxed);
                    record_bar = self.settings.record_bar.load(Relaxed);
                }
            }
            let sample = self.sample(bars, record_bar, offline);
            *left = sample;
            *right = sample;
        }
        Ok(ProcessStatus::Continue)
    }
}
