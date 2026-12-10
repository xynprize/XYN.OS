use crate::{
    Interpolation,
    filter::FilterState,
    modulation::EnvelopeFrames,
    zone::{LoopMode, PreparedZone},
};

#[derive(Debug, Default)]
pub(crate) struct Slot {
    pub(crate) voice: Option<Voice>,
    last: [f64; 2],
    tail: [f64; 2],
    tail_frames: u64,
}

impl Slot {
    pub(crate) fn stop(&mut self, declick: u64) {
        if self.voice.take().is_some() {
            // Preserve the last audible contribution, including any existing
            // tail. A repeated steal can never accumulate extra tails.
            self.tail = self.last;
            self.tail_frames = declick;
        }
    }

    pub(crate) fn rank(&self) -> (u8, u64, u64) {
        match self.voice.as_ref() {
            None => (0, 0, 0),
            Some(voice) => match &voice.gate {
                Gate::Released(release) => (1, release.at, voice.note),
                _ => (2, voice.note, 0),
            },
        }
    }

    pub(crate) fn next(
        &mut self,
        zones: &[PreparedZone],
        declick: u64,
        interpolation: Interpolation,
    ) -> [f64; 2] {
        let mut output = [0.0; 2];
        if let Some(voice) = &mut self.voice {
            let (frame, done) = voice.next(&zones[voice.zone], declick, interpolation);
            output = frame;
            if done {
                self.voice = None;
            }
        }
        if self.tail_frames != 0 {
            let tail_gain = self.tail_frames as f64 / declick as f64;
            for (out, tail) in output.iter_mut().zip(self.tail) {
                *out += tail * tail_gain;
            }
            self.tail_frames -= 1;
        }
        self.last = output;
        output
    }
}

#[derive(Debug)]
pub(crate) struct Voice {
    pub(crate) zone: usize,
    pub(crate) channel: u8,
    pub(crate) key: u8,
    pub(crate) note: u64,
    pub(crate) gate: Gate,
    age: u64,
    velocity: f64,
    phase: f64,
    wrapped: bool,
    /// 1 forward, -1 while a ping-pong loop runs backwards.
    direction: f64,
    filter: FilterState,
}

#[derive(Debug)]
pub(crate) enum Gate {
    Held,
    Sustained,
    Released(Release),
}

#[derive(Debug)]
pub(crate) struct Release {
    at: u64,
    /// Voice age when released, for the modulation envelopes.
    age: u64,
    elapsed: u64,
    frames: u64,
    level: f64,
    start_fade: f64,
}

impl Voice {
    pub(crate) fn new(
        zone: usize,
        channel: u8,
        key: u8,
        note: u64,
        velocity: u8,
        start: f64,
    ) -> Self {
        Self {
            zone,
            channel,
            key,
            note,
            gate: Gate::Held,
            age: 0,
            velocity: (f64::from(velocity) / 127.0).powi(2),
            phase: start,
            wrapped: false,
            direction: 1.0,
            filter: FilterState::default(),
        }
    }

    pub(crate) fn release(&mut self, zone: &PreparedZone, _declick: u64, clock: u64) {
        let declick_in = zone.declick_in;
        self.gate = Gate::Released(Release {
            at: clock,
            age: self.age,
            elapsed: 0,
            frames: zone.envelope.release.max(zone.declick_out),
            level: zone.envelope.level(self.age),
            start_fade: self.age.min(declick_in) as f64 / declick_in as f64,
        });
    }

    fn next(
        &mut self,
        zone: &PreparedZone,
        _declick: u64,
        interpolation: Interpolation,
    ) -> ([f64; 2], bool) {
        let modulation = &zone.modulation;
        let released_at = match &self.gate {
            Gate::Released(release) => Some(release.age),
            _ => None,
        };
        let ping_pong = zone.zone.loop_mode == LoopMode::PingPong;
        let active_loop = zone.loop_range.as_ref();
        let mut step = zone.steps[usize::from(self.key)];
        if let Some(pitch) = &modulation.pitch {
            let semitones = pitch.value(self.age, released_at) * modulation.pitch_range;
            step *= (semitones / 12.0).exp2();
        }
        let declick_out = zone.declick_out;
        let fade_out = if active_loop.is_some() {
            1.0
        } else {
            let remaining = (zone.frames as f64 - self.phase) / step;
            (remaining / declick_out as f64).clamp(0.0, 1.0)
        };
        let (level, fade_in, released) = match &mut self.gate {
            Gate::Released(release) => {
                let remaining = (release.frames - release.elapsed) as f64 / release.frames as f64;
                release.elapsed += 1;
                (
                    release.level * EnvelopeFrames::fall(remaining, zone.envelope.release_tension),
                    release.start_fade,
                    release.elapsed == release.frames,
                )
            }
            _ => (
                zone.envelope.level(self.age),
                self.age.saturating_add(1).min(zone.declick_in) as f64 / zone.declick_in as f64,
                false,
            ),
        };
        let interpolation_loop = if ping_pong { None } else { active_loop };
        let mut samples =
            zone.interpolate(self.phase, interpolation_loop, self.wrapped, interpolation);
        let filter = zone.zone.filter;
        if filter.kind != crate::FilterKind::Off {
            let x = modulation
                .mod_x
                .as_ref()
                .map_or(0.0, |m| m.value(self.age, released_at));
            let y = modulation
                .mod_y
                .as_ref()
                .map_or(0.0, |m| m.value(self.age, released_at));
            let cutoff = (f64::from(filter.cutoff) + x).clamp(0.0, 1.0);
            let resonance = (f64::from(filter.resonance) + y).clamp(0.0, 1.0);
            samples = self
                .filter
                .process(filter.kind, cutoff, resonance, zone.rate, samples);
        }
        let mut gain = self.velocity * level * fade_in.min(fade_out);
        if let Some(lfo) = &modulation.volume_lfo {
            // Tremolo: full level at the wave's top, 1 - |depth| at its bottom (the other way round for a
            // negative amount). Depth grows with the LFO's delay and attack, so the note starts at full level.
            let (wave, ramp) = lfo.parts(self.age);
            let depth = lfo.amount.abs() * ramp;
            gain *= 1.0 - depth * (1.0 - lfo.amount.signum() * wave) * 0.5;
        }
        let gains = match &modulation.pan {
            None => zone.gains,
            Some(pan) => {
                let pan =
                    (f64::from(zone.zone.pan) + pan.value(self.age, released_at)).clamp(-1.0, 1.0);
                let g = f64::from(zone.zone.gain);
                [g * (1.0 - pan.max(0.0)), g * (1.0 + pan.min(0.0))]
            }
        };
        let output = [samples[0] * gain * gains[0], samples[1] * gain * gains[1]];

        self.age = self.age.saturating_add(1);
        if let Some(points) = active_loop {
            let (start, end) = (points.start as f64, points.end as f64);
            if ping_pong {
                self.phase += step * self.direction;
                let last = (end - 1.0).max(start);
                if self.direction > 0.0 && self.phase > last {
                    self.phase = (2.0 * last - self.phase).max(start);
                    self.direction = -1.0;
                    self.wrapped = true;
                } else if self.direction < 0.0 && self.phase < start {
                    self.phase = (2.0 * start - self.phase).min(last);
                    self.direction = 1.0;
                }
            } else {
                self.phase += step;
                if self.phase >= end {
                    let offset = (self.phase - start).rem_euclid(end - start);
                    self.phase = start + offset;
                    self.wrapped = true;
                }
            }
        } else {
            self.phase += step;
        }
        (output, released || self.phase >= zone.frames as f64)
    }
}
