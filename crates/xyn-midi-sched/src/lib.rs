//! Sample-timestamped MIDI events for an audio callback at 960 PPQ.

mod tempo;

pub use tempo::{Meter, TempoMap, TempoPoint};

use std::{collections::VecDeque, fmt};

pub const PPQ: u16 = 960;
const KEYS: usize = 16 * 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    NoteOn {
        channel: u8,
        key: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        key: u8,
        velocity: u8,
    },
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
}

impl Message {
    fn valid(self) -> bool {
        let (channel, a, b) = match self {
            Self::NoteOn {
                channel,
                key,
                velocity,
            }
            | Self::NoteOff {
                channel,
                key,
                velocity,
            } => (channel, key, velocity),
            Self::ControlChange {
                channel,
                controller,
                value,
            } => (channel, controller, value),
        };
        channel < 16 && a < 128 && b < 128
    }

    fn note_off(self) -> bool {
        matches!(self, Self::NoteOff { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub tick: u64,
    pub message: Message,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScheduledEvent {
    pub offset: usize,
    pub message: Message,
}

impl Default for ScheduledEvent {
    fn default() -> Self {
        Self {
            offset: 0,
            message: Message::NoteOff {
                channel: 0,
                key: 0,
                velocity: 0,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopRegion {
    pub start_tick: u64,
    pub end_tick: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BlockReport {
    pub written: usize,
    pub dropped_note_ons: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidTempoMap,
    InvalidEvent,
    InvalidLoop,
    EventCapacity,
    FrameOverflow,
    NoncontiguousClock {
        expected: u64,
        actual: u64,
    },
    /// Caller can retry the same block with a larger output slice.
    InsufficientOutput {
        required: usize,
        available: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTempoMap => f.write_str("invalid tempo map"),
            Self::InvalidEvent => f.write_str("invalid MIDI data byte or channel"),
            Self::InvalidLoop => f.write_str("loop must span at least one sample"),
            Self::EventCapacity => f.write_str("input event capacity exceeded"),
            Self::FrameOverflow => f.write_str("sample position overflows u64"),
            Self::NoncontiguousClock { expected, actual } => {
                write!(f, "expected audio clock frame {expected}, got {actual}")
            }
            Self::InsufficientOutput {
                required,
                available,
            } => write!(
                f,
                "output needs {required} slots for controllers and releases, got {available}"
            ),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy)]
struct Timed {
    frame: u64,
    message: Message,
    id: usize,
    note_on: Option<usize>,
    end_frame: Option<u64>,
    ends_by_controller: bool,
}

#[derive(Debug, Clone, Copy)]
struct Sounding {
    id: usize,
    started: u64,
    channel: u8,
    key: u8,
}

#[derive(Debug, Clone, Copy)]
struct Bounds {
    start: u64,
    end: u64,
}

#[derive(Debug, Clone, Copy)]
struct Span {
    start: u64,
    end: u64,
    offset: usize,
    wrap_before: bool,
    wrap_after: bool,
}

// A span never straddles a wrap. A wrap at the exact end of the block
// belongs to the following block, where its release has offset zero.
#[derive(Clone, Copy)]
struct Spans {
    position: u64,
    remaining: usize,
    offset: usize,
    bounds: Option<Bounds>,
}

impl Iterator for Spans {
    type Item = Span;

    fn next(&mut self) -> Option<Span> {
        if self.remaining == 0 {
            return None;
        }
        let mut wrap_before = false;
        let frames = match self.bounds {
            Some(bounds) => {
                if self.position >= bounds.end {
                    self.position = bounds.start;
                    wrap_before = true;
                }
                (bounds.end - self.position).min(self.remaining as u64) as usize
            }
            None => self.remaining,
        };
        let start = self.position;
        let offset = self.offset;
        self.position += frames as u64;
        self.remaining -= frames;
        self.offset += frames;
        Some(Span {
            start,
            end: self.position,
            offset,
            wrap_before,
            wrap_after: self.remaining != 0,
        })
    }
}

// A note-off sent while a hold pedal is down may still leave audible
// voices. Transport flushes therefore release active hold pedals as well.
const HOLD_CONTROLLERS: [u8; 3] = [64, 66, 69];

#[derive(Clone, Copy, Debug, Default)]
struct Pedals {
    down: [u16; HOLD_CONTROLLERS.len()],
}

impl Pedals {
    fn apply(&mut self, message: Message) {
        if let Message::ControlChange {
            channel,
            controller,
            value,
        } = message
            && let Some(index) = HOLD_CONTROLLERS
                .iter()
                .position(|&number| number == controller)
        {
            let bit = 1 << channel;
            if value >= 64 {
                self.down[index] |= bit;
            } else {
                self.down[index] &= !bit;
            }
        }
    }

    fn release_count(self) -> usize {
        self.down
            .into_iter()
            .map(|mask| mask.count_ones() as usize)
            .sum()
    }
}

#[derive(Debug)]
pub struct Scheduler {
    tempo: TempoMap,
    events: Vec<Timed>,
    active: Vec<Sounding>,
    slots: Vec<Option<usize>>,
    playhead: u64,
    next_clock: Option<u64>,
    playing: bool,
    release_pending: bool,
    pedals: Pedals,
    bounds: Option<Bounds>,
    total_dropped: u64,
}

impl Scheduler {
    /// Allocate the schedule and active-note storage up to the given capacity.
    /// Time is `O(events * (log events + log tempo points))` and auxiliary
    /// storage is `O(events)`.
    pub fn new(tempo: TempoMap, mut events: Vec<Event>, capacity: usize) -> Result<Self, Error> {
        let count = events.len();
        if count > capacity {
            return Err(Error::EventCapacity);
        }
        events.sort_by_key(|event| event.tick);
        let mut timed = Vec::<Timed>::with_capacity(count);
        let mut pairing = vec![VecDeque::<usize>::new(); KEYS];
        for (id, event) in events.into_iter().enumerate() {
            if !event.message.valid() {
                return Err(Error::InvalidEvent);
            }
            let frame = tempo.frame_at(event.tick)?;
            let message = match event.message {
                Message::NoteOn {
                    channel,
                    key,
                    velocity: 0,
                } => Message::NoteOff {
                    channel,
                    key,
                    velocity: 0,
                },
                message => message,
            };
            let note_on = match message {
                Message::NoteOn { channel, key, .. } => {
                    pairing[usize::from(channel) * 128 + usize::from(key)].push_back(id);
                    None
                }
                Message::NoteOff { channel, key, .. } => {
                    let origin = pairing[usize::from(channel) * 128 + usize::from(key)].pop_front();
                    if let Some(origin) = origin {
                        timed[origin].end_frame = Some(frame);
                    }
                    origin
                }
                Message::ControlChange {
                    channel,
                    controller: 123,
                    ..
                } => {
                    let first = usize::from(channel) * 128;
                    for pending in &mut pairing[first..first + 128] {
                        for origin in pending.drain(..) {
                            timed[origin].end_frame = Some(frame);
                            timed[origin].ends_by_controller = true;
                        }
                    }
                    None
                }
                Message::ControlChange { .. } => None,
            };
            timed.push(Timed {
                frame,
                message,
                id,
                note_on,
                end_frame: None,
                ends_by_controller: false,
            });
        }
        // An interval quantized to zero samples has no sounding note.
        timed.retain(|event| event.end_frame != Some(event.frame));
        // Only starts ahead of a same-sample release need to move.
        // Keep the relative order of controllers and releases.
        for same_sample in timed.chunk_by_mut(|left, right| left.frame == right.frame) {
            if let Some(last_off) = same_sample
                .iter()
                .rposition(|event| event.message.note_off())
            {
                same_sample[..=last_off]
                    .sort_by_key(|event| matches!(event.message, Message::NoteOn { .. }));
            }
        }
        Ok(Self {
            tempo,
            events: timed,
            active: Vec::with_capacity(count),
            slots: vec![None; count],
            playhead: 0,
            next_clock: None,
            playing: false,
            release_pending: false,
            pedals: Pedals::default(),
            bounds: None,
            total_dropped: 0,
        })
    }

    pub fn play(&mut self) {
        self.playing = true;
    }

    /// Releases sounding notes at the next block's first sample.
    pub fn stop(&mut self) {
        self.playing = false;
        self.release_pending = true;
    }

    /// Move to a program frame. Releases sounding notes at the next block's
    /// first sample, then the event cursor is located in O(log events).
    pub fn seek(&mut self, frame: u64) {
        self.playhead = frame;
        self.release_pending = true;
    }

    pub fn seek_tick(&mut self, tick: u64) -> Result<(), Error> {
        self.seek(self.tempo.frame_at(tick)?);
        Ok(())
    }

    pub fn set_loop(&mut self, region: Option<LoopRegion>) -> Result<(), Error> {
        self.bounds = match region {
            Some(region) => {
                let start = self.tempo.frame_at(region.start_tick)?;
                let end = self.tempo.frame_at(region.end_tick)?;
                if start >= end {
                    return Err(Error::InvalidLoop);
                }
                Some(Bounds { start, end })
            }
            None => None,
        };
        Ok(())
    }

    pub fn playhead(&self) -> u64 {
        self.playhead
    }

    pub fn total_dropped_note_ons(&self) -> u64 {
        self.total_dropped
    }

    /// Emit to the caller's fixed buffer, returning its written prefix.
    /// `start_frame` is the contiguous audio clock. The transport playhead
    /// is controlled separately by play/stop/seek and the loop.
    ///
    /// O(spans * log(events + 1) + visited events + emitted releases)
    /// time, plus O(active notes) for preflight and per All Notes Off. Uses O(1) scratch memory. No allocation, locks or syscalls.
    /// An insufficient mandatory output buffer leaves the block untouched.
    pub fn process_block(
        &mut self,
        start_frame: u64,
        frames: usize,
        out: &mut [ScheduledEvent],
    ) -> Result<BlockReport, Error> {
        if let Some(expected) = self.next_clock
            && start_frame != expected
        {
            return Err(Error::NoncontiguousClock {
                expected,
                actual: start_frame,
            });
        }
        let next_clock = start_frame
            .checked_add(frames as u64)
            .ok_or(Error::FrameOverflow)?;
        if frames == 0 {
            return Ok(BlockReport::default());
        }
        if self.playing && self.bounds.is_none() {
            self.playhead
                .checked_add(frames as u64)
                .ok_or(Error::FrameOverflow)?;
        }
        let spans = Spans {
            position: self.playhead,
            remaining: if self.playing { frames } else { 0 },
            offset: 0,
            bounds: self.bounds,
        };
        let (required, mut pending_prior_releases) = self.mandatory_slots(spans);
        let mut budget = out
            .len()
            .checked_sub(required)
            .ok_or(Error::InsufficientOutput {
                required,
                available: out.len(),
            })?;
        let mut report = BlockReport::default();
        if self.release_pending {
            self.release_all(0, out, &mut report.written);
            self.release_pending = false;
        }
        for span in spans {
            if span.wrap_before {
                self.release_all(span.offset, out, &mut report.written);
                pending_prior_releases = 0;
            }
            for index in self.event_range(span) {
                let event = self.events[index];
                let offset = span.offset + (event.frame - span.start) as usize;
                match event.message {
                    Message::NoteOn { channel, key, .. } => {
                        // Reserve its own release slot if it will end in this block.
                        let end_in_span = event.end_frame.is_some_and(|end| end < span.end);
                        let ends_here = if end_in_span {
                            !event.ends_by_controller
                        } else {
                            span.wrap_after
                        };
                        let slots = 1 + usize::from(ends_here);
                        if budget < slots
                            || self.active.len().saturating_sub(pending_prior_releases) >= out.len()
                        {
                            report.dropped_note_ons += 1;
                            continue;
                        }
                        budget -= slots;
                        self.slots[event.id] = Some(self.active.len());
                        self.active.push(Sounding {
                            id: event.id,
                            started: event.frame,
                            channel,
                            key,
                        });
                    }
                    Message::NoteOff { .. } => {
                        if let Some(origin) = event.note_on {
                            let Some(note) = self.remove_sounding(origin) else {
                                continue;
                            };
                            if note.started < span.start {
                                pending_prior_releases = pending_prior_releases.saturating_sub(1);
                            }
                        }
                    }
                    Message::ControlChange {
                        channel,
                        controller,
                        ..
                    } => {
                        if controller == 123 {
                            pending_prior_releases = pending_prior_releases
                                .saturating_sub(self.clear_channel(channel, span.start));
                        }
                        self.pedals.apply(event.message);
                    }
                }
                emit(out, &mut report.written, offset, event.message);
            }
            self.playhead = span.end;
        }
        self.total_dropped = self
            .total_dropped
            .saturating_add(report.dropped_note_ons as u64);
        self.next_clock = Some(next_clock);
        Ok(report)
    }

    fn event_range(&self, span: Span) -> std::ops::Range<usize> {
        let start = self
            .events
            .partition_point(|event| event.frame < span.start);
        let end = self.events.partition_point(|event| event.frame < span.end);
        start..end
    }

    // Count mandatory emissions before mutating playback. A note that was
    // already sounding can require only one off. Count its scheduled off
    // on the first span, or reserve all sounding notes if that span wraps.
    fn mandatory_slots(&self, spans: Spans) -> (usize, usize) {
        let mut prior_releases = 0;
        let mut pedals = self.pedals;
        let mut required = if self.release_pending {
            self.active
                .len()
                .saturating_add(std::mem::take(&mut pedals).release_count())
        } else {
            0
        };
        for (index, span) in spans.enumerate() {
            let first = index == 0;
            let release_prior = self.release_pending || span.wrap_before || span.wrap_after;
            let mut clears = [None; 16];
            if first && !self.release_pending && !span.wrap_before {
                for position in self.event_range(span) {
                    if let Message::ControlChange {
                        channel,
                        controller: 123,
                        ..
                    } = self.events[position].message
                    {
                        clears[usize::from(channel)].get_or_insert(position);
                    }
                }
                // Each active note on a cleared channel earns one credit,
                // whether it first leaves by a scheduled off or by CC 123.
                prior_releases += self
                    .active
                    .iter()
                    .filter(|note| clears[usize::from(note.channel)].is_some())
                    .count();
            }
            if first && !self.release_pending && release_prior {
                required = required.saturating_add(
                    self.active
                        .iter()
                        .filter(|note| clears[usize::from(note.channel)].is_none())
                        .count(),
                );
            }
            if span.wrap_before {
                required = required.saturating_add(std::mem::take(&mut pedals).release_count());
            }
            for position in self.event_range(span) {
                let event = self.events[position];
                let mandatory = match event.message {
                    Message::NoteOn { .. } => false,
                    Message::NoteOff { channel, .. } => event.note_on.is_none_or(|origin| {
                        let clear = clears[usize::from(channel)];
                        let prior = first
                            && !self.release_pending
                            && !span.wrap_before
                            && self.slots[origin].is_some()
                            && clear.is_none_or(|clear| position < clear);
                        prior_releases += usize::from(prior && clear.is_none());
                        prior && (!release_prior || clear.is_some())
                    }),
                    Message::ControlChange { .. } => {
                        pedals.apply(event.message);
                        true
                    }
                };
                required = required.saturating_add(usize::from(mandatory));
            }
        }
        (required, prior_releases)
    }

    // O(active notes). Each removal updates the reverse slot index.
    fn clear_channel(&mut self, channel: u8, span_start: u64) -> usize {
        let mut index = 0;
        let mut cleared_prior = 0;
        while let Some(note) = self.active.get(index) {
            if note.channel == channel {
                cleared_prior += usize::from(note.started < span_start);
                self.remove_sounding(note.id);
            } else {
                index += 1;
            }
        }
        cleared_prior
    }

    fn remove_sounding(&mut self, id: usize) -> Option<Sounding> {
        let slot = self.slots[id].take()?;
        let note = self.active.swap_remove(slot);
        if let Some(other) = self.active.get(slot) {
            self.slots[other.id] = Some(slot);
        }
        Some(note)
    }

    fn release_all(&mut self, offset: usize, out: &mut [ScheduledEvent], written: &mut usize) {
        for note in self.active.drain(..) {
            self.slots[note.id] = None;
            let message = Message::NoteOff {
                channel: note.channel,
                key: note.key,
                velocity: 0,
            };
            emit(out, written, offset, message);
        }
        for (controller, mask) in HOLD_CONTROLLERS
            .into_iter()
            .zip(std::mem::take(&mut self.pedals).down)
        {
            for channel in 0..16 {
                if mask & (1 << channel) != 0 {
                    emit(
                        out,
                        written,
                        offset,
                        Message::ControlChange {
                            channel,
                            controller,
                            value: 0,
                        },
                    );
                }
            }
        }
    }
}

fn emit(out: &mut [ScheduledEvent], written: &mut usize, offset: usize, message: Message) {
    out[*written] = ScheduledEvent { offset, message };
    *written += 1;
}
