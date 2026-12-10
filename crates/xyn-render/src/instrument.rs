use std::ops::Range;

use xyn_midi_sched::TempoMap;
use xyn_sampler::{Event, Message, Sampler, SamplerConfig, SamplerZone};

use crate::{Fade, Frame, timeline::fade_gain};

#[derive(Debug, Clone, Copy)]
pub struct MidiEvent {
    pub tick: u64,
    pub message: Message,
}

#[derive(Debug)]
pub struct Instrument {
    pub config: SamplerConfig,
    pub zones: Vec<SamplerZone>,
    /// Ordered by tick. Same-tick messages play in input order.
    pub events: Vec<MidiEvent>,
    pub fade_in: Option<Fade>,
    pub fade_out: Option<Fade>,
}

#[derive(Debug)]
pub(crate) struct InstrumentPlayer {
    sampler: Sampler,
    events: Vec<Event>,
    groups: Vec<(usize, Range<usize>)>,
    cursor: usize,
    length: usize,
    fade_in: Option<Fade>,
    fade_out: Option<Fade>,
}

impl InstrumentPlayer {
    /// Resolve E events in O(E log tempo points) time and O(E) space,
    /// plus sampler setup. The frame loop uses the preallocated lists.
    /// Length counts the source frames that reach the output, which is the
    /// render length less the master's compensated latency. Fades must fit
    /// inside it, and events at or after it are never heard.
    pub(crate) fn prepare(
        instrument: Instrument,
        tempo: &TempoMap,
        length: usize,
    ) -> Result<Self, String> {
        let Instrument {
            mut config,
            zones,
            events,
            fade_in,
            fade_out,
        } = instrument;
        if [fade_in, fade_out]
            .into_iter()
            .flatten()
            .any(|fade| fade.frames == 0 || fade.frames > length)
        {
            return Err("instrument fades must fit the programme after latency".into());
        }
        config.sample_rate = tempo.sample_rate();
        let sampler = Sampler::new(config, zones).map_err(|error| error.to_string())?;
        let mut scheduled = Vec::with_capacity(events.len());
        let mut groups: Vec<(usize, Range<usize>)> = Vec::new();
        let mut prior = 0;
        for MidiEvent { tick, message } in events {
            if tick < prior {
                return Err("MIDI events must be in tick order".into());
            }
            prior = tick;
            let valid = match message {
                Message::NoteOn {
                    channel,
                    key,
                    velocity,
                } => channel < 16 && key <= 127 && velocity <= 127,
                Message::NoteOff { channel, key } => channel < 16 && key <= 127,
                Message::Sustain { channel, .. } => channel < 16,
            };
            if !valid {
                return Err("invalid MIDI channel, key or velocity".into());
            }
            let frame = tempo.frame_at(tick).map_err(|error| error.to_string())?;
            let frame = usize::try_from(frame).map_err(|error| error.to_string())?;
            if frame >= length {
                continue;
            }
            let start = scheduled.len();
            scheduled.push(Event { offset: 0, message });
            if let Some((at, range)) = groups.last_mut()
                && *at == frame
            {
                range.end += 1;
            } else {
                groups.push((frame, start..start + 1));
            }
        }
        Ok(Self {
            sampler,
            groups,
            events: scheduled,
            cursor: 0,
            length,
            fade_in,
            fade_out,
        })
    }

    pub(crate) fn sample(&mut self, frame: usize) -> Frame {
        // Frames past the audible span reach the output after it ends.
        if frame >= self.length {
            return [0.0; 2];
        }
        let events = match self.groups.get(self.cursor) {
            Some((at, range)) if *at == frame => {
                self.cursor += 1;
                &self.events[range.clone()]
            }
            _ => &[],
        };
        let mut output = [0.0; 2];
        self.sampler
            .process(std::slice::from_mut(&mut output), events)
            .expect("validated sampler events");
        let fade =
            fade_gain(self.fade_in, frame) * fade_gain(self.fade_out, self.length - 1 - frame);
        output.map(|sample| sample * fade)
    }
}
