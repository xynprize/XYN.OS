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

/// The track header column.
pub const HEAD: f32 = 196.0;
/// The bar numbers over the timeline.
pub const RULER: f32 = 22.0;
/// One track's row: the mockup's "small" row height.
pub const ROW: f32 = 36.0;
/// One bar of 4/4 at the playlist's one zoom.
pub const BAR_WIDTH: f32 = 64.0;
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
}

impl Transport {
    pub fn of(project: &Value) -> Self {
        let transport = &project["transport"];
        let mode = transport["mode"].as_str().unwrap_or("stopped");
        let tempo = project["tempoMap"][0]["microsPerQuarter"]
            .as_f64()
            .map_or(120.0, |micros| 60_000_000.0 / micros);
        Self {
            playing: mode == "playing" || mode == "recording",
            recording: mode == "recording",
            position: transport["positionTicks"].as_u64().unwrap_or(0),
            bpm: transport["bpm"].as_f64().unwrap_or(tempo) as f32,
        }
    }

    /// Where the playhead is `seconds` after this was reported: it runs on at the tempo while playing.
    pub fn at(&self, seconds: f32) -> f64 {
        let run = if self.playing {
            f64::from(seconds) * f64::from(self.bpm) / 60.0 * f64::from(TICKS_PER_BEAT)
        } else {
            0.0
        };
        self.position as f64 + run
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
        let bars = (end.div_ceil(bar) as u32 + 8).max(LEAST_BARS);
        Self {
            rows,
            blocks,
            bars,
            beats_per_bar,
            beat_ticks,
        }
    }

    /// Ticks in one bar of the opening meter.
    pub fn bar_ticks(&self) -> f64 {
        f64::from(self.beat_ticks * self.beats_per_bar)
    }

    fn x_of(&self, ticks: f64) -> f32 {
        HEAD + (ticks / self.bar_ticks()) as f32 * BAR_WIDTH
    }

    /// How large the whole playlist is, before scrolling.
    pub fn size(&self) -> (f32, f32) {
        (
            HEAD + self.bars as f32 * BAR_WIDTH,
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

const LIGHT_AT: f32 = 34.0;
const ARM_AT: f32 = 50.0;
const DOT: f32 = 5.0;

impl Arrangement {
    /// What is under a point of the view.
    pub fn spot(&self, mixer: &Mixer, view: View, x: f32, y: f32) -> Option<Spot> {
        let strips = mixer.strips();
        if y < RULER {
            if x < HEAD {
                return None;
            }
            let ticks = f64::from(x + view.left - HEAD) / f64::from(BAR_WIDTH) * self.bar_ticks();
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
        let middle = row as f32 * ROW + ROW / 2.0;
        if x < HEAD {
            let near =
                |at: f32| (x - at).abs() <= DOT + 3.0 && (down - (middle + 7.0)).abs() <= DOT + 3.0;
            if near(LIGHT_AT) {
                return Some(Spot::Light(strip));
            }
            if near(ARM_AT) && records(&strips[strip]) {
                return Some(Spot::Arm(strip));
            }
            return Some(Spot::Select(strip));
        }
        let ticks = f64::from(x + view.left - HEAD) / f64::from(BAR_WIDTH) * self.bar_ticks();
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

    /// The playlist's shapes in the view's own coordinates, with the playhead at `playhead` ticks.
    pub fn shapes(&self, mixer: &Mixer, view: View, playhead: f64) -> Vec<Shape> {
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
        // The timeline's ground, its rows, and the lines of bars and beats.
        fill(
            &mut out,
            HEAD,
            RULER,
            view.width - HEAD,
            view.height - RULER,
            0.0,
            design.base,
        );
        let first_bar = (view.left / BAR_WIDTH) as u32;
        let last_bar = (((view.left + view.width - HEAD) / BAR_WIDTH).ceil() as u32).min(self.bars);
        for (row, &strip) in self.rows.iter().enumerate() {
            let top = RULER + row as f32 * ROW - view.top;
            if top + ROW < RULER || top > view.height {
                continue;
            }
            if row % 2 == 1 {
                fill(
                    &mut out,
                    HEAD,
                    top,
                    view.width - HEAD,
                    ROW,
                    0.0,
                    design.well,
                );
            }
            if strip == mixer.selected() {
                fill(
                    &mut out,
                    HEAD,
                    top,
                    view.width - HEAD,
                    ROW,
                    0.0,
                    design.select.dimmed(0.18),
                );
            }
        }
        let rows_foot = (RULER + self.rows.len() as f32 * ROW - view.top).min(view.height);
        for bar in first_bar..=last_bar {
            let x = HEAD + bar as f32 * BAR_WIDTH - view.left;
            if x < HEAD {
                continue;
            }
            fill(
                &mut out,
                x,
                RULER,
                1.0,
                rows_foot - RULER,
                0.0,
                design.border,
            );
            for beat in 1..self.beats_per_bar {
                let x = x + beat as f32 * BAR_WIDTH / self.beats_per_bar as f32;
                fill(
                    &mut out,
                    x,
                    RULER,
                    1.0,
                    rows_foot - RULER,
                    0.0,
                    design.raised,
                );
            }
        }
        // The clips.
        for block in &self.blocks {
            let top = RULER + block.row as f32 * ROW - view.top + 1.0;
            let left = self.x_of(block.start as f64) - view.left;
            let wide = (block.length as f64 / self.bar_ticks()) as f32 * BAR_WIDTH;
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
            let high = ROW - 2.0;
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
            if block.audio {
                // A wave of the clip's own length; the file's samples are not read here.
                let mut x = inner.0;
                while x < inner.0 + inner.2 {
                    let swing = ((x * 0.37).sin() * 0.5 + 0.5) * inner.3 * 0.8;
                    fill(
                        &mut out,
                        x,
                        inner.1 + (inner.3 - swing) / 2.0,
                        1.0,
                        swing.max(1.0),
                        0.0,
                        ink,
                    );
                    x += 2.0;
                }
            }
        }
        // The ruler: bar numbers over the timeline.
        fill(
            &mut out,
            HEAD,
            0.0,
            view.width - HEAD,
            RULER,
            0.0,
            design.chassis,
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
            let x = HEAD + bar as f32 * BAR_WIDTH - view.left;
            if x < HEAD {
                continue;
            }
            fill(&mut out, x, 12.0, 1.0, RULER - 12.0, 0.0, design.text_muted);
            text(
                &mut out,
                &(bar + 1).to_string(),
                Face::Mono400,
                10.0,
                design.text_secondary,
                (x + 4.0, 8.0),
                Anchor::Start,
            );
        }
        // The playhead.
        let x = self.x_of(playhead) - view.left;
        if x >= HEAD && x <= view.width {
            fill(&mut out, x - 0.5, 0.0, 1.5, rows_foot, 0.0, design.accent);
            out.push(Shape::Triangle {
                points: [(x - 5.0, 0.0), (x + 5.0, 0.0), (x, 7.0)],
                colour: design.accent,
            });
        }
        // The track headers, over everything that scrolls under them.
        fill(&mut out, 0.0, 0.0, HEAD, view.height, 0.0, design.chassis);
        text(
            &mut out,
            "TRACK",
            Face::Label600,
            10.0,
            design.text_secondary,
            (8.0, RULER / 2.0),
            Anchor::Start,
        );
        fill(&mut out, 0.0, RULER - 1.0, HEAD, 1.0, 0.0, design.border);
        for (row, &index) in self.rows.iter().enumerate() {
            let top = RULER + row as f32 * ROW - view.top;
            if top + ROW < RULER || top > view.height {
                continue;
            }
            let strip = &strips[index];
            let tint = design.track(strip.look.colour);
            let selected = index == mixer.selected();
            fill(
                &mut out,
                0.0,
                top + 1.0,
                HEAD - 2.0,
                ROW - 2.0,
                2.0,
                if selected {
                    design.hover
                } else {
                    design.raised
                },
            );
            fill(&mut out, 0.0, top + 1.0, 4.0, ROW - 2.0, 0.0, tint);
            fill(
                &mut out,
                9.0,
                top + 4.0,
                32.0,
                14.0,
                2.0,
                if selected { design.select } else { design.well },
            );
            text(
                &mut out,
                &strip.look.number,
                Face::Mono600,
                10.0,
                if selected {
                    design.on_accent
                } else {
                    design.text
                },
                (25.0, top + 11.0),
                Anchor::Middle,
            );
            text(
                &mut out,
                &strip.held.name,
                Face::Label600,
                12.0,
                if strip.held.muted {
                    design.text_muted
                } else {
                    design.text
                },
                (48.0, top + 11.0),
                Anchor::Start,
            );
            let dots = top + ROW / 2.0 + 7.0;
            out.push(Shape::Disc {
                centre: (LIGHT_AT, dots),
                radius: DOT - 1.0,
                colour: if strip.held.muted {
                    design.well
                } else {
                    design.play
                },
            });
            if records(strip) {
                out.push(Shape::Disc {
                    centre: (ARM_AT, dots),
                    radius: DOT - 1.0,
                    colour: if strip.held.armed {
                        design.record
                    } else {
                        design.record.dimmed(0.35)
                    },
                });
            }
            text(
                &mut out,
                &crate::mixer::db_text(strip.held.gain_db),
                Face::Mono400,
                9.0,
                design.text_secondary,
                (HEAD - 10.0, dots),
                Anchor::End,
            );
        }
        let add = RULER + self.rows.len() as f32 * ROW - view.top;
        if add < view.height {
            text(
                &mut out,
                "+  Add track",
                Face::Label600,
                12.0,
                design.text_secondary,
                (12.0, add + ADD / 2.0),
                Anchor::Start,
            );
        }
        fill(
            &mut out,
            HEAD - 1.0,
            0.0,
            1.0,
            view.height,
            0.0,
            design.border,
        );
        out
    }
}

fn records(strip: &Strip) -> bool {
    matches!(strip.look.kind, Kind::Instrument | Kind::Audio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_are_the_mixer_tracks_with_the_master_last() {
        let mixer = Mixer::demo();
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
        };
        // Two beats a second at 120.
        assert_eq!(playing.at(1.0), 960.0 * 3.0);
        let stopped = Transport {
            playing: false,
            ..playing
        };
        assert_eq!(stopped.at(1.0), 960.0);
    }
}
