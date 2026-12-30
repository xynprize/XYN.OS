//! The playlist: one row for each track, in the mixer's order with the master last, and the project's clips on a
//! timeline of bars, as `design/preview/layout.html` draws it. A pattern clip shows its steps or notes, an audio clip
//! its file's name. The ruler over the rows moves the playhead; a press on an empty part of a track's row
//! places a pattern there (`Mixer::place`).
//!
//! Like [`crate::paint`], this turns state into plain shapes and says what a point is on, with no toolkit in it.

use serde_json::Value;
use xyn_protocol::{TICKS_PER_BEAT, TempoMap};

use crate::mixer::{Kind, Mixer, Strip};
use crate::paint::{Anchor, Colour, Design, Face, Rect, Shape};

/// The track header's columns, as the tokens size them (`size.trackHeader`): the tag, then INSERTS and SENDS.
pub const TAG: f32 = 140.0;
pub const INSERTS: f32 = 160.0;
pub const SENDS: f32 = 80.0;
/// The whole track header.
pub const HEAD: f32 = TAG + INSERTS + SENDS;
/// An insert or send slot's height (`size.trackSlot`), and the gap between slots.
const SLOT: f32 = 16.0;
const SLOT_GAP: f32 = 2.0;
/// The bar numbers over the timeline.
pub const RULER: f32 = 22.0;
/// One track's row: the mockup's "small" row height.
pub const ROW: f32 = 36.0;
/// One bar of 4/4 at the playlist's one zoom.
pub const BAR_WIDTH: f32 = 80.0;
/// The row under the tracks that adds one.
pub const ADD: f32 = 28.0;
/// The fewest bars the timeline shows.
const LEAST_BARS: u32 = 32;

/// A clip on the timeline, in ticks (960 to a quarter note).
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// The row: an index into [`Arrangement::rows`].
    pub row: usize,
    pub start: u64,
    pub length: u64,
    pub name: String,
    /// Marks inside the clip, as shares of its length and height: (from, to, height from the foot).
    pub marks: Vec<(f32, f32, f32)>,
    pub audio: bool,
}

/// The transport as the session last reported it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transport {
    pub playing: bool,
    pub recording: bool,
    pub position: u64,
    pub bpm: f32,
    /// In pattern mode, the pattern's length in ticks: the engine loops it from 0, so the playhead wraps there.
    /// 0 in song mode.
    pub wrap: u64,
}

/// The length in ticks of the pattern pattern mode loops, from the session's `playMode`; 0 in song mode.
fn pattern_loop(project: &Value) -> u64 {
    let mode = &project["playMode"];
    if mode["mode"].as_str() != Some("pattern") {
        return 0;
    }
    let steps = mode["patternId"]
        .as_str()
        .and_then(|id| project["patterns"][id]["steps"].as_array())
        .map_or(1, |steps| steps.len().max(1));
    steps as u64 * u64::from(TICKS_PER_BEAT / 4)
}

impl Transport {
    pub fn of(project: &Value) -> Self {
        let transport = &project["transport"];
        let mode = transport["mode"].as_str().unwrap_or("stopped");
        let tempo = project["tempoMap"][0]["microsPerQuarter"]
            .as_f64()
            .map_or(120.0, |micros| 60_000_000.0 / micros);
        let wrap = pattern_loop(project);
        Self {
            playing: mode == "playing" || mode == "recording",
            recording: mode == "recording",
            position: transport["positionTicks"].as_u64().unwrap_or(0),
            // A pattern's loop is timed from the project's tempo map, as the engine times it.
            bpm: if wrap > 0 {
                tempo
            } else {
                transport["bpm"].as_f64().unwrap_or(tempo)
            } as f32,
            wrap,
        }
    }

    /// Where the playhead is `seconds` after this was reported: it runs on at the tempo while playing.
    pub fn at(&self, seconds: f32) -> f64 {
        let run = if self.playing {
            f64::from(seconds) * f64::from(self.bpm) / 60.0 * f64::from(TICKS_PER_BEAT)
        } else {
            0.0
        };
        let at = self.position as f64 + run;
        if self.wrap > 0 {
            at % self.wrap as f64
        } else {
            at
        }
    }

    /// The playhead as the mockup's counter writes it: bar, beat and tick in the beat, `001:01:000`, the bar and beat
    /// counted from 1, with beats of `beat_ticks`.
    pub fn clock(ticks: f64, beats_per_bar: u32, beat_ticks: u32) -> String {
        let unit = u64::from(beat_ticks.max(1));
        let ticks = ticks.max(0.0) as u64;
        let (beats, rest) = (ticks / unit, ticks % unit);
        let per = u64::from(beats_per_bar.max(1));
        format!("{:03}:{:02}:{:03}", beats / per + 1, beats % per + 1, rest)
    }

    /// The playhead's place in bars and beats, counted from 1 as a DAW's counter shows it, with beats of
    /// `beat_ticks` (960 for a quarter, 480 for an eighth).
    pub fn counter(ticks: f64, beats_per_bar: u32, beat_ticks: u32) -> String {
        let beats = (ticks / f64::from(beat_ticks.max(1))).max(0.0) as u64;
        let per = u64::from(beats_per_bar.max(1));
        format!("{}.{}", beats / per + 1, beats % per + 1)
    }
}

/// What the playlist shows: its rows (strips of the mixer), its clips, and how long the timeline is.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrangement {
    /// Indexes into [`Mixer::strips`], in the playlist's order.
    pub rows: Vec<usize>,
    pub blocks: Vec<Block>,
    pub bars: u32,
    /// The project's opening meter: beats in a bar, and ticks in a beat (the meter's denominator). Later meter
    /// changes are not drawn yet.
    pub beats_per_bar: u32,
    pub beat_ticks: u32,
    /// The session's markers: tick and name, in order.
    pub markers: Vec<(u32, String)>,
    /// The session's loop: start and end ticks, and whether it is on.
    pub loop_region: Option<(u32, u32, bool)>,
    /// How far it is zoomed across (1 is the mockup's 80 pixels a bar); the shell sets it.
    pub zoom: f32,
}

impl Arrangement {
    pub fn of(mixer: &Mixer) -> Self {
        let project = mixer.project();
        let strips = mixer.strips();
        let mut rows: Vec<usize> = (0..strips.len())
            .filter(|&index| strips[index].look.kind != Kind::Master)
            .collect();
        rows.extend((0..strips.len()).filter(|&index| strips[index].look.kind == Kind::Master));
        let row_of = |track: &str| rows.iter().position(|&index| strips[index].id == track);
        let beats_per_bar = project["tempoMap"][0]["numerator"]
            .as_u64()
            .map_or(4, |beats| beats.clamp(1, 32) as u32);
        let beat_ticks = project["tempoMap"][0]["denominator"]
            .as_u64()
            .filter(|unit| matches!(unit, 1 | 2 | 4 | 8 | 16 | 32))
            .map_or(TICKS_PER_BEAT, |unit| TICKS_PER_BEAT * 4 / unit as u32);
        // Audio clips sit at sample positions: their ticks follow every tempo change, as the session's do.
        let tempo: TempoMap =
            serde_json::from_value(project["tempoMap"].clone()).unwrap_or_default();
        let mut blocks = Vec::new();
        if let Some(clips) = project["clips"].as_object() {
            for clip in clips.values() {
                let Some(row) = clip["trackId"].as_str().and_then(row_of) else {
                    continue;
                };
                let pattern = &project["patterns"][clip["patternId"].as_str().unwrap_or_default()];
                let (natural, marks) = pattern_marks(pattern);
                let offset = clip["offsetTicks"].as_u64().unwrap_or(0);
                let length = clip["lengthTicks"]
                    .as_u64()
                    .unwrap_or_else(|| natural.saturating_sub(offset))
                    .max(1);
                blocks.push(Block {
                    row,
                    start: clip["startTick"].as_u64().unwrap_or(0),
                    length,
                    name: pattern["name"].as_str().unwrap_or("Pattern").to_owned(),
                    marks: shifted(&marks, natural, offset, length),
                    audio: false,
                });
            }
        }
        if let Some(clips) = project["audioClips"].as_object() {
            for clip in clips.values() {
                let Some(row) = clip["trackId"].as_str().and_then(row_of) else {
                    continue;
                };
                let asset = &project["assets"][clip["assetSha256"].as_str().unwrap_or_default()];
                let (start, length) = audio_ticks(
                    &tempo,
                    asset["sampleRate"].as_u64().unwrap_or(48_000) as u32,
                    clip["startSample"].as_u64().unwrap_or(0),
                    clip["lengthSamples"].as_u64().unwrap_or(0),
                );
                let name = asset["path"]
                    .as_str()
                    .and_then(|path| path.rsplit('/').next())
                    .unwrap_or("Audio");
                blocks.push(Block {
                    row,
                    start,
                    length,
                    name: name.to_owned(),
                    marks: Vec::new(),
                    audio: true,
                });
            }
        }
        blocks.sort_by_key(|block| (block.row, block.start));
        let bar = u64::from(beat_ticks * beats_per_bar);
        let end = blocks
            .iter()
            .map(|block| block.start + block.length)
            .max()
            .unwrap_or(0);
        // The markers and the loop count too, so that scrolling reaches them past the last clip.
        let marked = project["markers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|marker| marker["tick"].as_u64())
            .chain(project["loop"]["endTick"].as_u64())
            .max()
            .unwrap_or(0);
        let end = end.max(marked);
        let bars = (end.div_ceil(bar) as u32 + 8).max(LEAST_BARS);
        let mut markers: Vec<(u32, String)> = project["markers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|marker| {
                Some((
                    u32::try_from(marker["tick"].as_u64()?).ok()?,
                    marker["name"].as_str()?.to_owned(),
                ))
            })
            .collect();
        markers.sort();
        let held = &project["loop"];
        let loop_region = held["startTick"]
            .as_u64()
            .zip(held["endTick"].as_u64())
            .map(|(start, end)| {
                (
                    start as u32,
                    end as u32,
                    held["enabled"].as_bool().unwrap_or(false),
                )
            });
        Self {
            rows,
            blocks,
            bars,
            beats_per_bar,
            beat_ticks,
            markers,
            loop_region,
            zoom: 1.0,
        }
    }

    /// A bar's width at the zoom.
    pub fn bar_width(&self) -> f32 {
        BAR_WIDTH * self.zoom
    }

    /// The tick at a point across the view, at the zoom; for keeping the pointer's place as the zoom changes.
    pub fn tick_at(&self, view: View, x: f32) -> f64 {
        f64::from(x + view.left - HEAD) / f64::from(self.bar_width()) * self.bar_ticks()
    }

    /// Ticks in one bar of the opening meter.
    pub fn bar_ticks(&self) -> f64 {
        f64::from(self.beat_ticks * self.beats_per_bar)
    }

    fn x_of(&self, ticks: f64) -> f32 {
        HEAD + (ticks / self.bar_ticks()) as f32 * self.bar_width()
    }

    /// How large the whole playlist is, before scrolling.
    pub fn size(&self) -> (f32, f32) {
        (
            HEAD + self.bars as f32 * self.bar_width(),
            RULER + self.rows.len() as f32 * ROW + ADD,
        )
    }
}

/// Where an audio clip of `length` samples from `start` falls in ticks, through every tempo change: its start and
/// its length (at least 1).
fn audio_ticks(tempo: &TempoMap, rate: u32, start: u64, length: u64) -> (u64, u64) {
    let ticks = |samples: u64| {
        tempo
            .sample_to_tick(samples, rate)
            .map_or(u64::from(u32::MAX), u64::from)
    };
    let from = ticks(start);
    (
        from,
        ticks(start.saturating_add(length))
            .saturating_sub(from)
            .max(1),
    )
}

/// How long a pattern plays when nothing shortens it, and the marks of its steps and notes.
fn pattern_marks(pattern: &Value) -> (u64, Vec<(f32, f32, f32)>) {
    let step = u64::from(TICKS_PER_BEAT / 4);
    let steps = pattern["steps"].as_array().map_or(&[][..], Vec::as_slice);
    let notes = pattern["notes"].as_array().map_or(&[][..], Vec::as_slice);
    // As the session counts it: the steps alone, which the notes must fit in.
    let natural = (steps.len() as u64 * step).max(step);
    let span = natural as f32;
    let mut marks = Vec::new();
    for (index, velocity) in steps.iter().enumerate() {
        let velocity = velocity.as_u64().unwrap_or(0);
        if velocity > 0 {
            let from = (index as u64 * step) as f32 / span;
            marks.push((
                from,
                from + step as f32 * 0.45 / span,
                0.25 + 0.5 * velocity as f32 / 127.0,
            ));
        }
    }
    let pitches = notes.iter().filter_map(|note| note["pitch"].as_u64());
    let (low, high) = pitches.fold((u64::MAX, 0), |(low, high), pitch| {
        (low.min(pitch), high.max(pitch))
    });
    for note in notes {
        let start = note["startTick"].as_u64().unwrap_or(0) as f32;
        let length = note["lengthTicks"].as_u64().unwrap_or(0) as f32;
        let pitch = note["pitch"].as_u64().unwrap_or(60);
        let height = if high > low {
            0.15 + 0.7 * (pitch - low) as f32 / (high - low) as f32
        } else {
            0.5
        };
        marks.push((start / span, (start + length) / span, height));
    }
    (natural, marks)
}

/// The marks of a pattern as they fall in a clip that starts `offset` ticks into it and plays `length` ticks,
/// the pattern repeating if the clip is longer.
fn shifted(
    marks: &[(f32, f32, f32)],
    natural: u64,
    offset: u64,
    length: u64,
) -> Vec<(f32, f32, f32)> {
    let (natural, length) = (natural.max(1) as f32, length as f32);
    let mut out = Vec::new();
    let mut lap = 0.0;
    while lap * natural < offset as f32 + length && lap < 64.0 {
        for &(from, to, height) in marks {
            let start = (lap + from) * natural - offset as f32;
            let end = (lap + to) * natural - offset as f32;
            if end > 0.0 && start < length {
                out.push((start.max(0.0) / length, end.min(length) / length, height));
            }
        }
        lap += 1.0;
    }
    out
}

/// What a point in the playlist is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    /// The ruler, at this tick.
    Seek(u64),
    /// A track's light, arm key, or the rest of its header; by strip.
    Light(usize),
    Arm(usize),
    Select(usize),
    /// An empty part of a track's row, at the start tick of the bar pressed; by strip.
    Place(usize, u64),
    /// A clip; by strip.
    Clip(usize),
    /// The row that adds a track.
    Add,
}

/// The playlist as it is scrolled: how far, and how large the view is.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct View {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl View {
    /// Keeps the scroll inside the playlist.
    pub fn clamped(self, arrangement: &Arrangement) -> Self {
        let (wide, high) = arrangement.size();
        Self {
            left: self.left.clamp(0.0, (wide - self.width).max(0.0)),
            top: self.top.clamp(0.0, (high - self.height).max(0.0)),
            ..self
        }
    }
}

/// The middles of a header's light and arm key, across, and of its second line, down from the row's top.
pub const LIGHT_AT: f32 = 21.0;
pub const ARM_AT: f32 = 41.0;
pub const KEYS_AT: f32 = 26.0;
const DOT: f32 = 5.0;
/// A small key on the header's second line, as `.btn.compact` (14 px).
const KEY: f32 = 14.0;

impl Arrangement {
    /// What is under a point of the view.
    pub fn spot(&self, mixer: &Mixer, view: View, x: f32, y: f32) -> Option<Spot> {
        let strips = mixer.strips();
        if y < RULER {
            if x < HEAD {
                return None;
            }
            let ticks =
                f64::from(x + view.left - HEAD) / f64::from(self.bar_width()) * self.bar_ticks();
            // The ruler lands on beats.
            let beat = f64::from(self.beat_ticks);
            return Some(Spot::Seek(((ticks / beat).round() * beat).max(0.0) as u64));
        }
        let down = y - RULER + view.top;
        let row = (down / ROW) as usize;
        if row >= self.rows.len() {
            return (row == self.rows.len() && x < HEAD).then_some(Spot::Add);
        }
        let strip = self.rows[row];
        let keys = row as f32 * ROW + KEYS_AT;
        if x < HEAD {
            let near = |at: f32| {
                (x - at).abs() <= KEY / 2.0 + 1.0 && (down - keys).abs() <= KEY / 2.0 + 1.0
            };
            if near(LIGHT_AT) {
                return Some(Spot::Light(strip));
            }
            if near(ARM_AT) && records(&strips[strip]) {
                return Some(Spot::Arm(strip));
            }
            return Some(Spot::Select(strip));
        }
        let ticks =
            f64::from(x + view.left - HEAD) / f64::from(self.bar_width()) * self.bar_ticks();
        let on_clip = self.blocks.iter().any(|block| {
            block.row == row
                && ticks >= block.start as f64
                && ticks < (block.start + block.length) as f64
        });
        if on_clip {
            return Some(Spot::Clip(strip));
        }
        let bar = (ticks / self.bar_ticks()).floor();
        Some(Spot::Place(strip, (bar * self.bar_ticks()) as u64))
    }

    /// Everything except the playhead, in the view's own coordinates.
    pub fn still(&self, mixer: &Mixer, view: View) -> Vec<Shape> {
        let design = Design::get();
        let strips = mixer.strips();
        let mut out = Vec::with_capacity(64 + self.blocks.len() * 8);
        let fill =
            |out: &mut Vec<Shape>, x: f32, y: f32, w: f32, h: f32, radius: f32, colour: Colour| {
                if w > 0.0 && h > 0.0 {
                    out.push(Shape::Fill {
                        rect: Rect::new(x, y, w, h),
                        radius,
                        colour,
                    });
                }
            };
        let text = |out: &mut Vec<Shape>,
                    words: &str,
                    face: Face,
                    size: f32,
                    colour: Colour,
                    at: (f32, f32),
                    anchor: Anchor| {
            out.push(Shape::Text {
                text: words.to_owned(),
                face,
                size,
                colour,
                at,
                anchor,
                up: false,
            });
        };
        // The timeline's ground as the mockup's lanes: every second run of four bars a shade lighter, a line under
        // each row, a dark line at each bar and a fainter one at each beat, down to the foot of the view.
        fill(
            &mut out,
            HEAD,
            RULER,
            view.width - HEAD,
            view.height - RULER,
            0.0,
            design.grid_lane,
        );
        let first_bar = (view.left / self.bar_width()) as u32;
        let last_bar = ((view.left + view.width - HEAD) / self.bar_width()).ceil() as u32;
        for bar in first_bar..=last_bar {
            let x = HEAD + bar as f32 * self.bar_width() - view.left;
            if bar % 8 >= 4 {
                let left = x.max(HEAD);
                fill(
                    &mut out,
                    left,
                    RULER,
                    x + self.bar_width() - left,
                    view.height - RULER,
                    0.0,
                    design.grid_bar_alt,
                );
            }
        }
        for (row, &strip) in self.rows.iter().enumerate() {
            let top = RULER + row as f32 * ROW - view.top;
            if top + ROW < RULER || top > view.height {
                continue;
            }
            if strip == mixer.selected() {
                fill(
                    &mut out,
                    HEAD,
                    top,
                    view.width - HEAD,
                    ROW,
                    0.0,
                    Colour::rgba(design.select.r, design.select.g, design.select.b, 22),
                );
            }
        }
        let mut line = RULER + ROW - 1.0 - view.top.rem_euclid(ROW);
        while line < view.height {
            if line >= RULER {
                fill(
                    &mut out,
                    HEAD,
                    line,
                    view.width - HEAD,
                    1.0,
                    0.0,
                    design.grid_beat,
                );
            }
            line += ROW;
        }
        let rows_foot = view.height;
        for bar in first_bar..=last_bar {
            let x = HEAD + bar as f32 * self.bar_width() - view.left;
            for beat in 1..self.beats_per_bar {
                let x = x + beat as f32 * self.bar_width() / self.beats_per_bar as f32;
                if x >= HEAD {
                    fill(
                        &mut out,
                        x,
                        RULER,
                        1.0,
                        rows_foot - RULER,
                        0.0,
                        design.grid_sub,
                    );
                }
            }
            if x >= HEAD {
                fill(
                    &mut out,
                    x,
                    RULER,
                    1.0,
                    rows_foot - RULER,
                    0.0,
                    design.grid_bar,
                );
            }
        }
        // The clips.
        for block in &self.blocks {
            let top = RULER + block.row as f32 * ROW - view.top + 1.0;
            let left = self.x_of(block.start as f64) - view.left;
            let wide = (block.length as f64 / self.bar_ticks()) as f32 * self.bar_width();
            if left + wide < HEAD || left > view.width || top + ROW < RULER || top > view.height {
                continue;
            }
            let strip = &strips[self.rows[block.row]];
            let tint = design.track(strip.look.colour);
            let (left, wide) = if left < HEAD {
                (HEAD, wide - (HEAD - left))
            } else {
                (left, wide)
            };
            let high = ROW - 3.0;
            let muted = strip.held.muted;
            let body = if muted {
                tint.dimmed(0.25)
            } else {
                tint.dimmed(0.45)
            };
            fill(
                &mut out,
                left,
                top,
                wide - 1.0,
                high,
                2.0,
                if muted { tint.dimmed(0.4) } else { tint },
            );
            fill(
                &mut out,
                left + 1.0,
                top + 12.0,
                wide - 3.0,
                high - 13.0,
                1.0,
                body,
            );
            text(
                &mut out,
                &block.name,
                Face::Label600,
                10.0,
                design.on_accent,
                (left + 4.0, top + 6.0),
                Anchor::Start,
            );
            let inner = (left + 2.0, top + 14.0, wide - 5.0, high - 17.0);
            let ink = if muted { tint.dimmed(0.6) } else { tint };
            for &(from, to, height) in &block.marks {
                let x = inner.0 + from * inner.2;
                let w = ((to - from) * inner.2).max(2.0);
                let y = inner.1 + (1.0 - height) * (inner.3 - 4.0);
                fill(&mut out, x, y, w, 4.0, 1.0, ink);
            }
            // An audio clip shows no wave yet: the session reports no peaks of the file, and the shell draws none it
            // did not read.
        }
        // The ruler: a raised strip with a dark line at each bar and its number, the session's markers along its
        // foot and its loop along its top.
        fill(
            &mut out,
            HEAD,
            0.0,
            view.width - HEAD,
            RULER,
            0.0,
            design.raised,
        );
        fill(
            &mut out,
            HEAD,
            RULER - 1.0,
            view.width - HEAD,
            1.0,
            0.0,
            design.border,
        );
        for bar in first_bar..=last_bar {
            let x = HEAD + bar as f32 * self.bar_width() - view.left;
            if x < HEAD {
                continue;
            }
            fill(&mut out, x, 0.0, 1.0, RULER - 1.0, 0.0, design.grid_bar);
            text(
                &mut out,
                &(bar + 1).to_string(),
                Face::Mono400,
                10.0,
                design.text_secondary,
                (x + 5.0, 7.5),
                Anchor::Start,
            );
        }
        const MARKS: [&str; 5] = ["sky", "amber", "teal", "violet", "pink"];
        for (index, marker) in self.markers.iter().enumerate() {
            let x = self.x_of(f64::from(marker.0)) - view.left;
            let wide = marker.1.chars().count() as f32 * 5.4 + 8.0;
            if x < HEAD || x > view.width {
                continue;
            }
            fill(
                &mut out,
                x,
                RULER - 9.0,
                wide,
                9.0,
                2.0,
                design.track(MARKS[index % MARKS.len()]),
            );
            text(
                &mut out,
                &marker.1,
                Face::Label600,
                8.5,
                design.on_accent,
                (x + 4.0, RULER - 4.5),
                Anchor::Start,
            );
        }
        if let Some((start, end, enabled)) = self.loop_region {
            let left = (self.x_of(f64::from(start)) - view.left).max(HEAD);
            let right = (self.x_of(f64::from(end)) - view.left).min(view.width);
            let colour = if enabled {
                design.select
            } else {
                design.select.dimmed(0.4)
            };
            fill(&mut out, left, 0.0, right - left, 4.0, 2.0, colour);
        }
        // The track headers, over everything that scrolls under them: each is the track's strip laid along its row
        // (docs/design/08-tracks.md), a tag in the track's colour, then its plug-ins and its sends.
        self.headers(&mut out, mixer, view);
        // Words are not cut at the view's edge by every renderer: a row half out of the view leaves its words out
        // rather than write them over what lies below.
        out.retain(|shape| match shape {
            Shape::Text { at, size, .. } => at.1 + size * 0.6 <= view.height,
            _ => true,
        });
        out
    }
}

impl Arrangement {
    /// The moving layer ends at the track headers, which cover the timeline.
    pub fn playhead(&self, view: View, ticks: f64) -> Vec<Shape> {
        let x = self.x_of(ticks) - view.left;
        if x < HEAD || x > view.width {
            return Vec::new();
        }
        let colour = Design::get().accent;
        let left = (x - 0.5).max(HEAD);
        vec![
            Shape::Fill {
                rect: Rect::new(left, 0.0, x + 1.0 - left, view.height),
                radius: 0.0,
                colour,
            },
            Shape::Triangle {
                points: [((x - 5.0).max(HEAD), 0.0), (x + 5.0, 0.0), (x, 7.0)],
                colour,
            },
        ]
    }

    fn headers(&self, out: &mut Vec<Shape>, mixer: &Mixer, view: View) {
        let design = Design::get();
        let strips = mixer.strips();
        let mut pen = Pen { out, design };
        pen.fill(0.0, 0.0, HEAD, view.height, 0.0, design.panel);
        pen.fill(0.0, 0.0, HEAD, RULER, 0.0, design.chassis);
        for (words, x) in [
            ("TRACK", 8.0),
            ("INSERTS", TAG + 6.0),
            ("SENDS", TAG + INSERTS + 6.0),
        ] {
            pen.text(
                words,
                Face::Label600,
                10.0,
                design.text_secondary,
                (x, RULER / 2.0),
                Anchor::Start,
            );
        }
        for x in [TAG, TAG + INSERTS] {
            pen.fill(x, 0.0, 1.0, RULER, 0.0, design.border);
        }
        pen.fill(0.0, RULER - 1.0, HEAD, 1.0, 0.0, design.border);
        for (row, &index) in self.rows.iter().enumerate() {
            let top = RULER + row as f32 * ROW - view.top;
            if top + ROW < RULER || top > view.height {
                continue;
            }
            let strip = &strips[index];
            let selected = index == mixer.selected();
            pen.row(strip, strips, top, selected);
        }
        let add = RULER + self.rows.len() as f32 * ROW - view.top;
        if add < view.height {
            pen.fill(8.0, add + 6.0, 16.0, 16.0, 3.0, design.control);
            pen.text(
                "+",
                Face::Label700,
                12.0,
                design.text,
                (16.0, add + 14.0),
                Anchor::Middle,
            );
            pen.text(
                "Add track",
                Face::Label600,
                12.0,
                design.text,
                (32.0, add + ADD / 2.0),
                Anchor::Start,
            );
        }
        pen.fill(HEAD - 1.0, 0.0, 1.0, view.height, 0.0, design.border);
    }
}

/// Draws a track header's parts into a list of shapes.
struct Pen<'a> {
    out: &'a mut Vec<Shape>,
    design: &'a Design,
}

impl Pen<'_> {
    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, colour: Colour) {
        if w > 0.0 && h > 0.0 {
            self.out.push(Shape::Fill {
                rect: Rect::new(x, y, w, h),
                radius,
                colour,
            });
        }
    }

    fn text(
        &mut self,
        words: &str,
        face: Face,
        size: f32,
        colour: Colour,
        at: (f32, f32),
        anchor: Anchor,
    ) {
        self.out.push(Shape::Text {
            text: words.to_owned(),
            face,
            size,
            colour,
            at,
            anchor,
            up: false,
        });
    }

    /// A raised key with a bevel: a slot, or a small key on the tag.
    fn key(&mut self, x: f32, y: f32, w: f32, h: f32, face: Colour) {
        let design = self.design;
        self.fill(x, y, w, h, 3.0, design.border);
        self.fill(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 2.0, face);
        self.fill(x + 2.0, y + 1.0, w - 4.0, 1.0, 0.0, design.bevel_light);
        self.fill(x + 2.0, y + h - 2.0, w - 4.0, 1.0, 0.0, design.bevel_dark);
    }

    /// A sunk socket, as the next free slot and every display are drawn.
    fn socket(&mut self, x: f32, y: f32, w: f32, h: f32, words: &str) {
        let design = self.design;
        self.fill(x, y, w, h, 3.0, design.border);
        self.fill(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 2.0, design.well);
        self.fill(
            x + 1.0,
            y + 1.0,
            w - 2.0,
            1.0,
            0.0,
            Colour::rgba(0, 0, 0, 128),
        );
        self.text(
            words,
            Face::Label600,
            11.0,
            design.text_muted,
            (x + w / 2.0, y + h / 2.0),
            Anchor::Middle,
        );
    }

    fn row(&mut self, strip: &Strip, strips: &[Strip], top: f32, selected: bool) {
        let design = self.design;
        let muted = strip.held.muted;
        let tint = design.track(strip.look.colour);
        // The row's ground and its line under it.
        self.fill(
            0.0,
            top,
            HEAD,
            ROW,
            0.0,
            if selected {
                design.select.dimmed(0.3)
            } else {
                design.panel
            },
        );
        // The tag: the track's colour, a sheen at its top, a bevel line, and a line on its right.
        let tag = if muted {
            tint.dimmed(0.5)
        } else {
            tint.dimmed(0.78)
        };
        self.fill(0.0, top, TAG, ROW - 1.0, 0.0, tag);
        self.fill(0.0, top, TAG, 10.0, 0.0, Colour::rgba(255, 255, 255, 18));
        self.fill(0.0, top, TAG, 1.0, 0.0, design.bevel_light);
        self.fill(TAG - 1.0, top, 1.0, ROW, 0.0, design.border);
        // First line: the number on a sunk plate, then the name.
        self.fill(6.0, top + 3.0, 24.0, 14.0, 3.0, design.border);
        self.fill(7.0, top + 4.0, 22.0, 12.0, 2.0, design.well);
        self.text(
            &strip.look.number,
            Face::Mono400,
            10.0,
            design.text,
            (18.0, top + 10.0),
            Anchor::Middle,
        );
        let name_colour = if muted {
            design.text_muted
        } else {
            design.text
        };
        let name = fit(&strip.held.name, TAG - 35.0 - 18.0, 12.0);
        self.text(
            &name,
            Face::Label600,
            12.0,
            Colour::rgba(0, 0, 0, 128),
            (35.0, top + 11.0),
            Anchor::Start,
        );
        self.text(
            &name,
            Face::Label600,
            12.0,
            name_colour,
            (35.0, top + 10.0),
            Anchor::Start,
        );
        // Second line: the light (lit = unmuted) and, on a track that records, the arm key.
        let keys = top + KEYS_AT;
        self.out.push(Shape::Disc {
            centre: (LIGHT_AT, keys),
            radius: DOT - 1.0,
            colour: design.well,
        });
        self.out.push(Shape::Disc {
            centre: (LIGHT_AT, keys),
            radius: DOT - 2.0,
            colour: if muted { design.well } else { design.play },
        });
        if records(strip) {
            self.key(
                ARM_AT - KEY / 2.0,
                keys - KEY / 2.0,
                KEY,
                KEY,
                design.control,
            );
            self.out.push(Shape::Disc {
                centre: (ARM_AT, keys),
                radius: 3.5,
                colour: if strip.held.armed {
                    design.record
                } else {
                    design.record.dimmed(0.4)
                },
            });
        }
        // The meter's two wells at the tag's right. The engine reports no levels yet, so they stay empty.
        for x in [TAG - 13.0, TAG - 9.0] {
            self.fill(x, top + 4.0, 3.0, ROW - 9.0, 0.0, design.well);
        }
        // INSERTS: two slots across and two lines; the next free slot is a socket with a plus, and a chain longer
        // than the row shows ends in a count of the rest.
        let inserts = &strip.held.inserts;
        let wide = INSERTS / 2.0 - 4.0;
        let cells = 4;
        let shown = if inserts.len() > cells {
            cells - 1
        } else {
            inserts.len()
        };
        let used = if inserts.len() > cells {
            cells
        } else {
            cells.min(shown + 1)
        };
        for cell in 0..used {
            let x = TAG + 3.0 + (cell % 2) as f32 * (wide + 2.0);
            let y = top + 1.0 + (cell / 2) as f32 * (SLOT + SLOT_GAP);
            match inserts.get(cell) {
                Some(insert) if cell < shown => {
                    self.slot(x, y, wide, insert, strip.look.effects_held)
                }
                _ if inserts.len() > shown => {
                    self.socket(x, y, wide, SLOT, &format!("+{}", inserts.len() - shown));
                }
                _ => self.socket(x, y, wide, SLOT, "+"),
            }
        }
        self.fill(TAG + INSERTS - 1.0, top, 1.0, ROW, 0.0, design.border);
        // SENDS: the bus's colour, its name and the level in dB; then a socket for the next.
        if !matches!(strip.look.kind, Kind::Master) {
            let x = TAG + INSERTS + 3.0;
            let wide = SENDS - 6.0;
            for (line, send) in strip.held.sends.iter().take(2).enumerate() {
                let y = top + 1.0 + line as f32 * (SLOT + SLOT_GAP);
                let target = strips.iter().find(|other| other.id == send.target);
                self.key(x, y, wide, SLOT, design.control);
                let mark =
                    target.map_or(design.text_muted, |target| design.track(target.look.colour));
                self.fill(x + 3.0, y + 3.0, 3.0, 10.0, 1.0, mark);
                let name = fit(
                    target.map_or("?", |target| target.held.name.as_str()),
                    wide - 36.0,
                    11.0,
                );
                self.text(
                    &name,
                    Face::Label600,
                    11.0,
                    design.text,
                    (x + 9.0, y + SLOT / 2.0),
                    Anchor::Start,
                );
                self.fill(
                    x + wide - 26.0,
                    y + 2.0,
                    24.0,
                    SLOT - 4.0,
                    0.0,
                    design.control,
                );
                self.text(
                    &format!("{:.0}", send.gain_db),
                    Face::Mono400,
                    9.0,
                    design.text_secondary,
                    (x + wide - 3.0, y + SLOT / 2.0),
                    Anchor::End,
                );
            }
            if strip.held.sends.len() < 2 {
                let y = top + 1.0 + strip.held.sends.len() as f32 * (SLOT + SLOT_GAP);
                self.socket(x, y, wide, SLOT, "+");
            }
        }
        self.fill(0.0, top + ROW - 1.0, HEAD, 1.0, 0.0, design.border);
        if selected {
            for (x, y, w, h) in [
                (0.0, top, HEAD, 1.0),
                (0.0, top + ROW - 1.0, HEAD, 1.0),
                (0.0, top, 1.0, ROW),
                (HEAD - 1.0, top, 1.0, ROW),
            ] {
                self.fill(x, y, w, h, 0.0, design.select);
            }
        }
    }

    /// One plug-in: a raised key with its light and its name. A bypassed one has its light out and its name
    /// dimmed; with the track's effects off every plug-in is struck through.
    fn slot(&mut self, x: f32, y: f32, wide: f32, insert: &crate::mixer::Insert, held: bool) {
        let design = self.design;
        self.key(x, y, wide, SLOT, design.control);
        let on = !insert.bypassed && !held;
        self.out.push(Shape::Disc {
            centre: (x + 7.0, y + SLOT / 2.0),
            radius: 3.0,
            colour: if on { design.play } else { design.well },
        });
        let ink = if on { design.text } else { design.text_muted };
        self.text(
            &fit(&insert.name, wide - 16.0, 11.0),
            Face::Label600,
            11.0,
            ink,
            (x + 13.0, y + SLOT / 2.0),
            Anchor::Start,
        );
        if held {
            self.fill(
                x + 13.0,
                y + SLOT / 2.0,
                wide - 17.0,
                1.0,
                0.0,
                design.text_secondary,
            );
        }
    }
}

/// A name cut to fit a width, with an ellipsis, by the width of the label face's letters (about half their size).
/// The canvas does not clip text, so a long name would run over its neighbour.
pub fn fit(name: &str, width: f32, size: f32) -> String {
    let most = (width / (size * 0.5)).floor().max(1.0) as usize;
    if name.chars().count() <= most {
        return name.to_owned();
    }
    let mut cut: String = name.chars().take(most.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

fn records(strip: &Strip) -> bool {
    matches!(strip.look.kind, Kind::Instrument | Kind::Audio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_and_a_loop_past_the_last_clip_can_be_scrolled_to() {
        let mut desk = crate::desk::Desk::new();
        let bar = u64::from(TICKS_PER_BEAT) * 4;
        for (command, args) in [
            (
                "marker.add",
                serde_json::json!({"markerId": crate::mixer::new_id(), "tick": 60 * bar, "name": "Outro"}),
            ),
            (
                "loop.set",
                serde_json::json!({"startTick": 61 * bar, "endTick": 70 * bar, "enabled": true}),
            ),
        ] {
            assert_eq!(
                desk.send(command, args).status,
                xyn_protocol::Status::Applied
            );
        }
        let mixer = Mixer::attach(desk).expect("the session opens");
        let arrangement = Arrangement::of(&mixer);
        assert!(arrangement.bars >= 70, "{} bars", arrangement.bars);
        assert_eq!(arrangement.markers, [(60 * bar as u32, "Outro".to_owned())]);
    }

    #[test]
    fn the_rows_are_the_mixer_tracks_with_the_master_last() {
        let mixer = Mixer::demo_without_clips();
        let arrangement = Arrangement::of(&mixer);
        let names: Vec<&str> = arrangement
            .rows
            .iter()
            .map(|&index| mixer.strips()[index].held.name.as_str())
            .collect();
        assert_eq!(names.len(), mixer.strips().len());
        assert_eq!(names[..3], ["Drums", "Kick", "Clap"]);
        assert_eq!(names.last(), Some(&"Master"));
        assert!(arrangement.blocks.is_empty());
        assert_eq!(arrangement.bars, LEAST_BARS);
    }

    #[test]
    fn a_clip_longer_than_its_pattern_repeats_it_and_an_offset_shifts_it() {
        // Two marks in a one-bar pattern, at the start and the middle.
        let marks = [(0.0, 0.1, 0.5), (0.5, 0.6, 0.5)];
        let bar = 3840;
        assert_eq!(
            shifted(&marks, bar, 0, 2 * bar),
            [
                (0.0, 0.05, 0.5),
                (0.25, 0.3, 0.5),
                (0.5, 0.55, 0.5),
                (0.75, 0.8, 0.5)
            ]
        );
        // Half a bar in, for half a bar: only the second mark, now at the start.
        assert_eq!(shifted(&marks, bar, bar / 2, bar / 2), [(0.0, 0.2, 0.5)]);
    }

    #[test]
    fn audio_clips_follow_every_tempo_change() {
        // 120 to a quarter for the first bar, then 60: three seconds in is a bar and a half of a bar at 60.
        let tempo: TempoMap = serde_json::from_value(serde_json::json!([
            {"tick": 0, "microsPerQuarter": 500_000, "numerator": 4, "denominator": 4},
            {"tick": 3840, "microsPerQuarter": 1_000_000, "numerator": 4, "denominator": 4},
        ]))
        .unwrap();
        assert_eq!(audio_ticks(&tempo, 48_000, 3 * 48_000, 48_000), (4800, 960));
        // A clip across the change: one second at 120 (1920 ticks) and one at 60 (960).
        assert_eq!(
            audio_ticks(&tempo, 48_000, 48_000, 2 * 48_000),
            (1920, 2880)
        );
    }

    #[test]
    fn a_pattern_lasts_its_steps() {
        // Eight steps with one note in the second half: half a bar, as the session counts it.
        let pattern = serde_json::json!({
            "steps": [0, 0, 0, 0, 0, 0, 0, 0],
            "notes": [{"startTick": 960, "lengthTicks": 240, "pitch": 60, "velocity": 100}],
        });
        let (natural, marks) = pattern_marks(&pattern);
        assert_eq!(natural, 1920);
        assert_eq!(marks, [(0.5, 0.625, 0.5)]);
    }

    #[test]
    fn the_clock_writes_bar_beat_and_tick() {
        assert_eq!(Transport::clock(0.0, 4, 960), "001:01:000");
        assert_eq!(
            Transport::clock(8.0 * 3840.0 + 960.0 + 48.0, 4, 960),
            "009:02:048"
        );
        assert_eq!(Transport::clock(3.0 * 480.0, 3, 480), "002:01:000");
    }

    #[test]
    fn the_counter_and_the_playhead_follow_the_tempo() {
        assert_eq!(Transport::counter(0.0, 4, 960), "1.1");
        assert_eq!(Transport::counter(5.0 * 960.0, 4, 960), "2.2");
        // 6/8: six eighths to a bar.
        assert_eq!(Transport::counter(7.0 * 480.0, 6, 480), "2.2");
        let playing = Transport {
            playing: true,
            recording: false,
            position: 960,
            bpm: 120.0,
            wrap: 0,
        };
        // Two beats a second at 120.
        assert_eq!(playing.at(1.0), 960.0 * 3.0);
        // Looping a one-bar pattern, the playhead comes back round to the bar's start.
        // In pattern mode the loop is timed from the tempo map, as the engine times it.
        let project = serde_json::json!({
            "tempoMap": [{"microsPerQuarter": 666_667}],
            "transport": {"mode": "playing", "positionTicks": 0, "bpm": 120.0},
            "playMode": {"mode": "pattern", "patternId": "p", "trackId": "t"},
            "patterns": {"p": {"steps": vec![0; 16]}},
        });
        let pattern = Transport::of(&project);
        assert_eq!((pattern.wrap, pattern.bpm.round()), (3840, 90.0));
        let looping = Transport {
            wrap: 3840,
            ..playing
        };
        assert_eq!(looping.at(2.0), 960.0 + 3840.0 - 3840.0);
        assert_eq!(looping.at(1.5), 960.0 + 2880.0 - 3840.0);
        let stopped = Transport {
            playing: false,
            ..playing
        };
        assert_eq!(stopped.at(1.0), 960.0);
    }
}
