//! Standard MIDI Files at 960 PPQ, independent of the project model.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use midly::num::{u4, u7, u15, u24, u28};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};

pub const PPQ: u16 = 960;
pub const MAX_TRACKS: usize = 128;
pub const MAX_EVENTS: usize = 1_000_000;
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_DELTA: u64 = (1 << 28) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Note {
    pub start: u64,
    pub length: u64,
    pub channel: u8,
    pub pitch: u8,
    pub velocity: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tempo {
    pub tick: u64,
    pub micros_per_quarter: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meter {
    pub tick: u64,
    pub numerator: u8,
    /// The denominator is 2 raised to this power.
    pub denominator_power: u8,
    pub clocks_per_click: u8,
    pub thirty_seconds_per_quarter: u8,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Track {
    pub notes: Vec<Note>,
    pub tempos: Vec<Tempo>,
    pub meters: Vec<Meter>,
    /// Explicit end in 960 PPQ ticks. None derives the end from the last event.
    pub end_tick: Option<u64>,
}

#[derive(Debug)]
pub enum Error {
    Truncated(&'static str),
    Malformed(&'static str),
    Syntax(midly::Error),
    Unsupported(&'static str),
    Limit(&'static str),
    UnrepresentableOverlap,
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated(reason) => write!(f, "truncated MIDI file: {reason}"),
            Self::Malformed(reason) => write!(f, "malformed MIDI file: {reason}"),
            Self::Syntax(error) => write!(f, "malformed MIDI file: {error}"),
            Self::Unsupported(reason) => write!(f, "unsupported MIDI file: {reason}"),
            Self::Limit(reason) => write!(f, "MIDI file limit: {reason}"),
            Self::UnrepresentableOverlap => {
                f.write_str("same-pitch note lengths cannot be encoded in FIFO order")
            }
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Syntax(error) => Some(error),
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

fn check_chunks(mut bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Limit("encoded byte count"));
    }
    if bytes.len() < 4 {
        return Err(Error::Truncated("header marker"));
    }
    if &bytes[..4] != b"MThd" {
        return Err(Error::Unsupported("expected an SMF header"));
    }
    while !bytes.is_empty() {
        let Some((header, rest)) = bytes.split_first_chunk::<8>() else {
            return Err(Error::Truncated("chunk header"));
        };
        let size = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
        bytes = rest.get(size..).ok_or(Error::Truncated("chunk payload"))?;
    }
    Ok(())
}

fn scale(tick: u64, ppq: u64) -> u64 {
    // The global event limit bounds the accumulated 28-bit deltas.
    (tick * u64::from(PPQ) + ppq / 2) / ppq
}

/// Parse type 0 or type 1 in O(bytes + events log events) time. Start and
/// end ticks are rounded independently to the nearest 960 PPQ tick, ties up.
/// Overlapping same-channel, same-pitch notes pair FIFO. Orphan note-offs
/// are ignored and pending notes end at the track's end-of-track tick.
pub fn read(bytes: &[u8]) -> Result<Vec<Track>, Error> {
    check_chunks(bytes)?;
    let (header, tracks) = midly::parse(bytes).map_err(Error::Syntax)?;
    if header.format == Format::Sequential {
        return Err(Error::Unsupported("SMF type 2"));
    }
    let declared = tracks.size_hint().0;
    if declared == 0 || (header.format == Format::SingleTrack && declared != 1) {
        return Err(Error::Malformed("invalid declared track count"));
    }
    if declared > MAX_TRACKS {
        return Err(Error::Limit("track count"));
    }
    let Timing::Metrical(ppq) = header.timing else {
        return Err(Error::Unsupported("SMPTE time division"));
    };
    let ppq = u64::from(ppq.as_int());
    if ppq == 0 {
        return Err(Error::Malformed("zero ticks per quarter note"));
    }

    let mut result = Vec::with_capacity(declared);
    let mut count = 0;
    for events in tracks {
        if result.len() == declared {
            return Err(Error::Malformed("more tracks than declared"));
        }
        let mut events = events.map_err(Error::Syntax)?;
        let mut track = Track::default();
        let mut pending = BTreeMap::<(u8, u8), VecDeque<Note>>::new();
        let mut position = 0;
        let mut ended = false;
        for event in &mut events {
            count += 1;
            if count > MAX_EVENTS {
                return Err(Error::Limit("event count"));
            }
            let event = event.map_err(Error::Syntax)?;
            position += u64::from(event.delta.as_int());
            let tick = scale(position, ppq);
            match event.kind {
                TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::NoteOn { key, vel },
                } if vel.as_int() != 0 => {
                    let (channel, pitch) = (channel.as_int(), key.as_int());
                    pending
                        .entry((channel, pitch))
                        .or_default()
                        .push_back(Note {
                            start: tick,
                            length: 0,
                            channel,
                            pitch,
                            velocity: vel.as_int(),
                        });
                }
                TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::NoteOff { key, .. } | MidiMessage::NoteOn { key, .. },
                } => {
                    if let Some(mut note) = pending
                        .get_mut(&(channel.as_int(), key.as_int()))
                        .and_then(VecDeque::pop_front)
                    {
                        note.length = tick - note.start;
                        track.notes.push(note);
                    }
                }
                TrackEventKind::Meta(MetaMessage::Tempo(value)) => {
                    let micros_per_quarter = value.as_int();
                    if micros_per_quarter == 0 {
                        return Err(Error::Malformed("zero tempo period"));
                    }
                    track.tempos.push(Tempo {
                        tick,
                        micros_per_quarter,
                    });
                }
                TrackEventKind::Meta(MetaMessage::TimeSignature(
                    numerator,
                    denominator_power,
                    clocks_per_click,
                    thirty_seconds_per_quarter,
                )) => {
                    if numerator == 0 {
                        return Err(Error::Malformed("zero meter numerator"));
                    }
                    track.meters.push(Meter {
                        tick,
                        numerator,
                        denominator_power,
                        clocks_per_click,
                        thirty_seconds_per_quarter,
                    });
                }
                TrackEventKind::Meta(MetaMessage::Unknown(0x51 | 0x58, _)) => {
                    return Err(Error::Malformed("short tempo or meter payload"));
                }
                TrackEventKind::Meta(MetaMessage::EndOfTrack) => {
                    for mut note in pending.into_values().flatten() {
                        note.length = tick - note.start;
                        track.notes.push(note);
                    }
                    track.end_tick = Some(tick);
                    ended = true;
                    break;
                }
                _ => {}
            }
        }
        if !ended {
            return Err(Error::Truncated("missing end-of-track event"));
        }
        if !events.unread().is_empty() {
            return Err(Error::Malformed("event data after end-of-track"));
        }
        track.notes.sort_unstable();
        result.push(track);
    }
    if result.len() != declared {
        return Err(Error::Truncated("missing declared track"));
    }
    Ok(result)
}

fn event(
    tick: u64,
    order: u8,
    kind: TrackEventKind<'static>,
) -> (u64, u8, TrackEventKind<'static>) {
    (tick, order, kind)
}

fn encode_track(track: &Track) -> Result<midly::Track<'static>, Error> {
    let mut events = Vec::new();
    for &tempo in &track.tempos {
        if !(1..=0xff_ffff).contains(&tempo.micros_per_quarter) {
            return Err(Error::Malformed("tempo period outside 24-bit range"));
        }
        events.push(event(
            tempo.tick,
            0,
            TrackEventKind::Meta(MetaMessage::Tempo(u24::new(tempo.micros_per_quarter))),
        ));
    }
    for &meter in &track.meters {
        if meter.numerator == 0 {
            return Err(Error::Malformed("zero meter numerator"));
        }
        events.push(event(
            meter.tick,
            0,
            TrackEventKind::Meta(MetaMessage::TimeSignature(
                meter.numerator,
                meter.denominator_power,
                meter.clocks_per_click,
                meter.thirty_seconds_per_quarter,
            )),
        ));
    }

    let mut notes = track.notes.clone();
    notes.sort_unstable();
    let mut last_end = BTreeMap::new();
    for note in notes {
        if note.channel >= 16 || note.pitch >= 128 || !(1..=127).contains(&note.velocity) {
            return Err(Error::Malformed(
                "note channel, pitch or velocity outside MIDI range",
            ));
        }
        let end = note
            .start
            .checked_add(note.length)
            .ok_or(Error::Limit("note end tick"))?;
        if last_end
            .insert((note.channel, note.pitch), end)
            .is_some_and(|earlier| earlier > end)
        {
            return Err(Error::UnrepresentableOverlap);
        }
        let message = |message| TrackEventKind::Midi {
            channel: u4::new(note.channel),
            message,
        };
        let key = u7::new(note.pitch);
        let zero = note.length == 0;
        events.push(event(
            note.start,
            if zero { 2 } else { 3 },
            message(MidiMessage::NoteOn {
                key,
                vel: u7::new(note.velocity),
            }),
        ));
        events.push(event(
            end,
            if zero { 2 } else { 1 },
            message(MidiMessage::NoteOff {
                key,
                vel: u7::new(0),
            }),
        ));
    }
    // Stable order keeps zero-length note-on/off pairs together.
    events.sort_by_key(|&(tick, order, _)| (tick, order));
    let mut current = 0;
    let mut encoded = Vec::with_capacity(events.len() + 1);
    for (tick, _, kind) in events {
        let delta = tick - current;
        if delta > MAX_DELTA {
            return Err(Error::Limit("delta exceeds four-byte VLQ"));
        }
        encoded.push(TrackEvent {
            delta: u28::new(delta as u32),
            kind,
        });
        current = tick;
    }
    let delta = track
        .end_tick
        .unwrap_or(current)
        .checked_sub(current)
        .ok_or(Error::Malformed("track end precedes an event"))?;
    if delta > MAX_DELTA {
        return Err(Error::Limit("delta exceeds four-byte VLQ"));
    }
    encoded.push(TrackEvent {
        delta: u28::new(delta as u32),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    Ok(encoded)
}

/// Write the neutral tracks as type 1 at 960 PPQ in O(events log events)
/// time. Same-pitch nested intervals that cannot preserve FIFO pairing
/// are rejected rather than silently changing their lengths.
pub fn write(tracks: &[Track]) -> Result<Vec<u8>, Error> {
    if tracks.is_empty() || tracks.len() > MAX_TRACKS {
        return Err(Error::Limit("track count"));
    }
    let mut events = tracks.len();
    for track in tracks {
        events = events
            .saturating_add(track.notes.len().saturating_mul(2))
            .saturating_add(track.tempos.len())
            .saturating_add(track.meters.len());
        if events > MAX_EVENTS {
            return Err(Error::Limit("event count"));
        }
    }
    let midi = Smf {
        header: Header::new(Format::Parallel, Timing::Metrical(u15::new(PPQ))),
        tracks: tracks.iter().map(encode_track).collect::<Result<_, _>>()?,
    };
    let mut bytes = Vec::new();
    midi.write_std(&mut bytes).map_err(Error::Io)?;
    if bytes.len() > MAX_BYTES {
        return Err(Error::Limit("encoded byte count"));
    }
    Ok(bytes)
}
