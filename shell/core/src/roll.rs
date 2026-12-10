//! The piano roll: the notes of the pattern the channel rack has chosen, on a grid of pitches and beats, with
//! their velocities in a lane under them, as `design/preview/pianoroll.html` draws it. Every edit is a note
//! command of the control API (`note.add`, `note.move`, `note.resize`, `note.remove`, `note.setVelocity`,
//! `note.transpose`); what is drawn is what the session holds afterwards, and nothing else.
//!
//! A pattern lasts its steps, and its notes must fit in them, so a note drawn or moved past the end lengthens the
//! pattern by whole bars in the same transaction. A row with no pattern yet gets one with its first note
//! ([`crate::rack::make_pattern`]).
//!
//! Like [`crate::playlist`], this turns state into plain shapes and says what a point is on, with no toolkit in it.

use serde_json::json;
use xyn_protocol::{MAX_PATTERN_STEPS, TICKS_PER_BEAT};

use crate::mixer::{Mixer, Refusal, new_id};
use crate::paint::{Anchor, Colour, Design, Face, Rect, Shape};
use crate::rack::{Ink, Key, Made, Pattern, Rack, STEP_TICKS, bar_steps, make_pattern};

/// The window's own bar: name, pattern, tools and snap.
pub const TOOLBAR: f32 = 30.0;
/// Bar and beat numbers over the grid.
pub const RULER: f32 = 20.0;
/// The keyboard down the left.
pub const KEYS: f32 = 64.0;
/// One semitone.
pub const KEY_H: f32 = 12.0;
/// One beat (a quarter note).
pub const BEAT: f32 = 80.0;
/// The velocity lane under the grid, with its own label line.
pub const LANE: f32 = 76.0;
const LANE_LABEL: f32 = 18.0;
/// Where a press counts as on a note's right edge, which resizes it.
const EDGE: f32 = 6.0;
/// The velocity a new note has.
pub const VELOCITY: u8 = 100;

const NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// A pitch as a keyboard names it, with C4 the middle C (60).
pub fn pitch_name(pitch: u8) -> String {
    format!(
        "{}{}",
        NAMES[usize::from(pitch % 12)],
        i32::from(pitch / 12) - 1
    )
}

fn black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// The grid a press lands on, as the toolbar names it, and its ticks.
pub const SNAPS: [(&str, u32); 6] = [
    ("1/4 beat", TICKS_PER_BEAT / 4),
    ("1/2 beat", TICKS_PER_BEAT / 2),
    ("Beat", TICKS_PER_BEAT),
    ("Bar", TICKS_PER_BEAT * 4),
    ("1/8 beat", TICKS_PER_BEAT / 8),
    ("None", 1),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// A press on the grid adds a note; on a note, a drag moves it, or from its right edge resizes it.
    #[default]
    Draw,
    /// A press on a note removes it.
    Delete,
}

/// What the piano roll keeps between edits: its tool, its snap, the selected note and the length a new note
/// gets (the last one drawn or resized, as FL Studio does).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roll {
    pub tool: Tool,
    pub snap: usize,
    pub selected: Option<String>,
    pub length: u32,
}

impl Default for Roll {
    fn default() -> Self {
        Self {
            tool: Tool::Draw,
            snap: 0,
            selected: None,
            length: TICKS_PER_BEAT / 4,
        }
    }
}

/// What a press or a key asks of the piano roll. Notes are named by their place in the pattern's list, as drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Add {
        tick: u32,
        pitch: u8,
    },
    Remove(usize),
    Select(usize),
    Move {
        note: usize,
        ticks: i32,
        pitch: i16,
    },
    Resize {
        note: usize,
        length: u32,
    },
    Velocity {
        note: usize,
        velocity: u8,
    },
    /// The selected note, up or down.
    Transpose(i16),
    RemoveSelected,
    Tool(Tool),
    /// The next snap.
    Snap,
}

/// What a point of the piano roll is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spot {
    Tool(Tool),
    Snap,
    /// A note, and whether on its right edge.
    Note(usize, bool),
    /// The grid, at the snapped tick and the pitch.
    Grid(u32, u8),
    /// The velocity lane, nearest a note's start, at a velocity.
    Velocity(usize, u8),
}

/// The piano roll as it is scrolled: by pixels sideways and down, and how large the view is.
pub type View = crate::playlist::View;

/// A drag in progress, to draw the note where it would go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drag {
    pub note: usize,
    pub edge: bool,
    pub dx: f32,
    pub dy: f32,
}

/// What the toolbar's keys stand at, from the left, and how wide each is.
const TOOL_KEYS: [(Tool, &str, f32); 2] =
    [(Tool::Draw, "Draw", 46.0), (Tool::Delete, "Delete", 52.0)];
const TOOLS_X: f32 = 360.0;
const SNAP_X: f32 = TOOLS_X + 112.0;
const SNAP_W: f32 = 86.0;

/// What the piano roll shows: the chosen row's pattern, if it has one, and the track's colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub pattern: Option<Pattern>,
    pub colour: Option<&'static str>,
    pub title: String,
    /// The bar of the opening meter, in ticks.
    pub bar: u32,
    /// How far it is zoomed across and down (1 is the mockup's size); the shell sets it.
    pub zoom: (f32, f32),
}

impl Sheet {
    /// A beat's width at the zoom across.
    pub fn beat(&self) -> f32 {
        BEAT * self.zoom.0
    }

    /// A key's height at the zoom down.
    pub fn key_h(&self) -> f32 {
        KEY_H * self.zoom.1
    }

    /// How wide a note this long is drawn, at the zoom.
    pub fn shown_width(&self, length: u32) -> f32 {
        (length as f32 / TICKS_PER_BEAT as f32 * self.beat()).max(MIN_NOTE)
    }

    /// Where a drag puts a note, at the zoom (`dragged`).
    pub fn dragged(&self, note: &crate::rack::Note, drag: Drag, snap: u32) -> (u32, u32, u8) {
        let scale = Drag {
            dx: drag.dx / self.zoom.0,
            dy: drag.dy / self.zoom.1,
            ..drag
        };
        dragged(note, scale, snap)
    }

    pub fn of(mixer: &Mixer, rack: &Rack) -> Self {
        let line = rack.focus.and_then(|line| rack.lines.get(line));
        let bar = bar_steps(mixer.project()) as u32 * STEP_TICKS as u32;
        Self {
            pattern: line.and_then(|line| line.pattern.clone()),
            colour: line
                .and_then(|line| line.strip)
                .map(|index| mixer.strips()[index].look.colour),
            title: rack.focus_words(mixer),
            bar,
            zoom: (1.0, 1.0),
        }
    }

    /// How long the grid is in ticks: the pattern and one bar past it, where a note may still be drawn.
    pub fn ticks(&self) -> u32 {
        let pattern = self.pattern.as_ref().map_or(0, |p| p.ticks() as u32);
        pattern.div_ceil(self.bar).max(1) * self.bar + self.bar
    }

    /// How large the grid is, before scrolling: its width past the keys, and its height of 128 pitches.
    pub fn size(&self) -> (f32, f32) {
        (
            KEYS + self.ticks() as f32 / TICKS_PER_BEAT as f32 * self.beat(),
            128.0 * self.key_h(),
        )
    }

    /// Where to scroll to first: the notes' middle pitch, or C4 when there are none, in the middle of the view.
    pub fn first_top(&self, view: View) -> f32 {
        let pitches: Vec<u8> = self
            .pattern
            .iter()
            .flat_map(|p| p.notes.iter().map(|n| n.pitch))
            .collect();
        let middle = if pitches.is_empty() {
            60.0
        } else {
            pitches.iter().map(|&p| f32::from(p)).sum::<f32>() / pitches.len() as f32
        };
        let grid = view.height - TOOLBAR - RULER - LANE;
        ((127.0 - middle) * self.key_h() - grid / 2.0).max(0.0)
    }

    /// Keeps the scroll inside the grid.
    pub fn clamped(&self, view: View) -> View {
        let (wide, high) = self.size();
        let grid = (view.height - TOOLBAR - RULER - LANE).max(0.0);
        View {
            left: view.left.clamp(0.0, (wide - view.width).max(0.0)),
            top: view.top.clamp(0.0, (high - grid).max(0.0)),
            ..view
        }
    }

    fn x_of(&self, view: View, tick: f32) -> f32 {
        KEYS + tick / TICKS_PER_BEAT as f32 * self.beat() - view.left
    }

    fn y_of(&self, view: View, pitch: u8) -> f32 {
        TOOLBAR + RULER + f32::from(127 - pitch) * self.key_h() - view.top
    }

    fn notes(&self) -> &[crate::rack::Note] {
        self.pattern.as_ref().map_or(&[], |p| p.notes.as_slice())
    }

    /// What is under a point of the view.
    pub fn spot(&self, roll: &Roll, view: View, x: f32, y: f32) -> Option<Spot> {
        if y < TOOLBAR {
            let mut left = TOOLS_X;
            for (tool, _, wide) in TOOL_KEYS {
                if x >= left && x < left + wide {
                    return Some(Spot::Tool(tool));
                }
                left += wide + 6.0;
            }
            return (SNAP_X..SNAP_X + SNAP_W).contains(&x).then_some(Spot::Snap);
        }
        if x < KEYS || y < TOOLBAR + RULER {
            return None;
        }
        let lane_top = view.height - LANE;
        if y >= lane_top {
            if y < lane_top + LANE_LABEL {
                return None;
            }
            // The stems within a few pixels of the point. Notes that start together share a place: the
            // selected one among them is meant, or else the one whose handle is nearest the point.
            let notes = self.notes();
            let floor = lane_top + LANE - 4.0;
            let tall = LANE - LANE_LABEL - 8.0;
            let near = (0..notes.len())
                .filter(|&index| (self.x_of(view, notes[index].start as f32) - x).abs() <= 6.0)
                .min_by(|&a, &b| {
                    let rank = |index: usize| {
                        let note = &notes[index];
                        let chosen = roll.selected.as_deref() == Some(note.id.as_str());
                        let handle = floor - f32::from(note.velocity) / 127.0 * tall;
                        (
                            !chosen,
                            (self.x_of(view, note.start as f32) - x).abs().round(),
                            (handle - y).abs(),
                        )
                    };
                    let (a, b) = (rank(a), rank(b));
                    a.0.cmp(&b.0)
                        .then(a.1.total_cmp(&b.1))
                        .then(a.2.total_cmp(&b.2))
                })?;
            let share = (floor - y) / tall;
            let velocity = (share.clamp(0.0, 1.0) * 127.0).round().max(1.0) as u8;
            return Some(Spot::Velocity(near, velocity));
        }
        let tick = ((x - KEYS + view.left) / self.beat() * TICKS_PER_BEAT as f32).max(0.0);
        // Below the last key, when the keys are zoomed small enough to leave room, is no pitch.
        let row = ((y - TOOLBAR - RULER + view.top) / self.key_h()).floor() as i32;
        if !(0..=127).contains(&row) {
            return None;
        }
        let pitch = (127 - row) as u8;
        // The last note drawn is on top, so it is found first.
        for (index, note) in self.notes().iter().enumerate().rev() {
            let from = note.start as f32;
            let to = from + self.shown_width(note.length) / self.beat() * TICKS_PER_BEAT as f32;
            if note.pitch == pitch && tick >= from && tick < to {
                // A narrow note keeps most of itself for moving: the edge is a third of it at most.
                let (left, right) = (self.x_of(view, from), self.x_of(view, to));
                return Some(Spot::Note(
                    index,
                    right - x <= EDGE.min((right - left) / 3.0),
                ));
            }
        }
        let snap = SNAPS[roll.snap].1;
        let snapped = (tick as u32 / snap) * snap;
        (snapped < self.ticks()).then_some(Spot::Grid(snapped, pitch))
    }

    /// The piano roll's shapes in the view's own coordinates, with a note being dragged drawn where it would go.
    pub fn shapes(&self, roll: &Roll, view: View, drag: Option<Drag>) -> Vec<Shape> {
        let design = Design::get();
        let ink = Ink::get();
        let mut out = Vec::with_capacity(512);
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
        let grid_top = TOOLBAR + RULER;
        let grid_foot = view.height - LANE;
        let tint = self
            .colour
            .map_or(design.text_secondary, |name| design.track(name));
        // The lanes: white-key rows lighter than black-key rows.
        for pitch in 0..=127u8 {
            let y = self.y_of(view, pitch);
            if y + self.key_h() < grid_top || y > grid_foot {
                continue;
            }
            fill(
                &mut out,
                KEYS,
                y,
                view.width - KEYS,
                self.key_h(),
                0.0,
                if black(pitch) { ink.lane_alt } else { ink.lane },
            );
            if pitch % 12 == 0 {
                fill(
                    &mut out,
                    KEYS,
                    y + self.key_h() - 1.0,
                    view.width - KEYS,
                    1.0,
                    0.0,
                    ink.grid_bar,
                );
            }
        }
        // Lines: the snap's, the beats', and darker the bars'.
        let snap = SNAPS[roll.snap].1.max(TICKS_PER_BEAT / 8);
        let first = (view.left / self.beat() * TICKS_PER_BEAT as f32) as u32 / snap * snap;
        let last = (((view.left + view.width) / self.beat()) * TICKS_PER_BEAT as f32) as u32;
        let mut tick = first;
        while tick <= last.min(self.ticks()) {
            let x = self.x_of(view, tick as f32);
            if x >= KEYS {
                let colour = if tick.is_multiple_of(self.bar) {
                    ink.grid_bar
                } else if tick.is_multiple_of(TICKS_PER_BEAT) {
                    ink.grid_beat
                } else {
                    ink.grid_sub
                };
                fill(
                    &mut out,
                    x,
                    grid_top,
                    1.0,
                    grid_foot - grid_top,
                    0.0,
                    colour,
                );
            }
            tick += snap;
        }
        // Past the pattern's end: shaded, since a note there lengthens the pattern.
        let end = self.pattern.as_ref().map_or(0.0, |p| p.ticks() as f32);
        let end_x = self.x_of(view, end).max(KEYS);
        fill(
            &mut out,
            end_x,
            grid_top,
            view.width - end_x,
            grid_foot - grid_top,
            0.0,
            Colour::rgba(0, 0, 0, 70),
        );
        // The notes.
        for (index, note) in self.notes().iter().enumerate() {
            let selected = roll.selected.as_deref() == Some(note.id.as_str());
            let x = self.x_of(view, note.start as f32);
            let wide = self.shown_width(note.length);
            let y = self.y_of(view, note.pitch);
            if x + wide < KEYS || x > view.width || y + self.key_h() < grid_top || y > grid_foot {
                continue;
            }
            let dragged = drag.is_some_and(|drag| drag.note == index);
            let body = if dragged { tint.dimmed(0.5) } else { tint };
            if selected {
                fill(&mut out, x, y, wide - 1.0, self.key_h(), 2.0, design.text);
                fill(
                    &mut out,
                    x + 1.0,
                    y + 1.0,
                    wide - 3.0,
                    self.key_h() - 2.0,
                    2.0,
                    body,
                );
            } else {
                fill(
                    &mut out,
                    x,
                    y,
                    wide - 1.0,
                    self.key_h(),
                    2.0,
                    tint.dimmed(0.55),
                );
                fill(
                    &mut out,
                    x + 1.0,
                    y + 1.0,
                    wide - 3.0,
                    self.key_h() - 2.0,
                    2.0,
                    body,
                );
            }
            // Text is drawn over every shape, so a name is only written where the note is wholly on the grid.
            if wide > 26.0 && x >= KEYS && y >= grid_top && y + self.key_h() <= grid_foot {
                text(
                    &mut out,
                    &pitch_name(note.pitch),
                    Face::Mono600,
                    9.0,
                    design.on_accent,
                    (x + 3.0, y + self.key_h() / 2.0),
                    Anchor::Start,
                );
            }
        }
        // Where a dragged note would go.
        if let Some(drag) = drag
            && let Some(note) = self.notes().get(drag.note)
        {
            let (start, length, pitch) = self.dragged(note, drag, SNAPS[roll.snap].1);
            let x = self.x_of(view, start as f32);
            let wide = self.shown_width(length);
            let y = self.y_of(view, pitch);
            fill(&mut out, x, y, wide - 1.0, self.key_h(), 2.0, design.text);
            fill(
                &mut out,
                x + 1.0,
                y + 1.0,
                wide - 3.0,
                self.key_h() - 2.0,
                2.0,
                tint,
            );
        }
        // The ruler: bars, and beats inside them.
        fill(
            &mut out,
            KEYS,
            TOOLBAR,
            view.width - KEYS,
            RULER,
            0.0,
            design.chassis,
        );
        fill(
            &mut out,
            KEYS,
            grid_top - 1.0,
            view.width - KEYS,
            1.0,
            0.0,
            design.border,
        );
        let mut beat = first / TICKS_PER_BEAT * TICKS_PER_BEAT;
        while beat <= last.min(self.ticks()) {
            let x = self.x_of(view, beat as f32);
            if x >= KEYS {
                let in_bar = (beat % self.bar) / TICKS_PER_BEAT;
                let number = beat / self.bar + 1;
                let (words, colour) = if in_bar == 0 {
                    (number.to_string(), design.text)
                } else {
                    (format!("{number}.{}", in_bar + 1), design.text_muted)
                };
                fill(&mut out, x, TOOLBAR + 12.0, 1.0, RULER - 12.0, 0.0, colour);
                text(
                    &mut out,
                    &words,
                    Face::Mono400,
                    10.0,
                    colour,
                    (x + 4.0, TOOLBAR + 8.0),
                    Anchor::Start,
                );
            }
            beat += TICKS_PER_BEAT;
        }
        if end_x > KEYS && end_x < view.width {
            fill(
                &mut out,
                end_x - 1.0,
                TOOLBAR,
                2.0,
                RULER,
                0.0,
                design.select,
            );
        }
        // The keyboard.
        fill(
            &mut out,
            0.0,
            grid_top,
            KEYS,
            grid_foot - grid_top,
            0.0,
            ink.key_white,
        );
        for pitch in 0..=127u8 {
            let y = self.y_of(view, pitch);
            if y + self.key_h() < grid_top || y > grid_foot {
                continue;
            }
            let held = self.notes().iter().any(|note| {
                note.pitch == pitch && roll.selected.as_deref() == Some(note.id.as_str())
            });
            if black(pitch) {
                fill(
                    &mut out,
                    0.0,
                    y + 1.0,
                    KEYS * 0.62,
                    self.key_h() - 2.0,
                    2.0,
                    if held { ink.key_lit } else { ink.key_black },
                );
            } else {
                if held {
                    fill(&mut out, 0.0, y, KEYS - 1.0, self.key_h(), 0.0, ink.key_lit);
                }
                if matches!(pitch % 12, 0 | 5) {
                    fill(
                        &mut out,
                        0.0,
                        y + self.key_h() - 1.0,
                        KEYS,
                        1.0,
                        0.0,
                        design.border,
                    );
                }
                if pitch % 12 == 0 && y >= grid_top && y + self.key_h() <= grid_foot {
                    text(
                        &mut out,
                        &pitch_name(pitch),
                        Face::Label600,
                        10.0,
                        ink.key_label,
                        (KEYS - 6.0, y + self.key_h() / 2.0),
                        Anchor::End,
                    );
                }
            }
        }
        fill(
            &mut out,
            KEYS - 1.0,
            grid_top,
            1.0,
            grid_foot - grid_top,
            0.0,
            design.border,
        );
        // The velocity lane.
        let lane_top = grid_foot;
        fill(
            &mut out,
            0.0,
            lane_top,
            view.width,
            LANE,
            0.0,
            design.chassis,
        );
        fill(&mut out, 0.0, lane_top, view.width, 1.0, 0.0, design.border);
        text(
            &mut out,
            "Velocity",
            Face::Label600,
            11.0,
            design.text,
            (8.0, lane_top + LANE_LABEL / 2.0),
            Anchor::Start,
        );
        let floor = lane_top + LANE - 4.0;
        let tall = LANE - LANE_LABEL - 8.0;
        for (level, words) in [(127.0, "127"), (64.0, "64")] {
            let y = floor - level / 127.0 * tall;
            text(
                &mut out,
                words,
                Face::Mono400,
                9.0,
                design.text_muted,
                (KEYS - 6.0, y),
                Anchor::End,
            );
        }
        for note in self.notes() {
            let x = self.x_of(view, note.start as f32);
            if x < KEYS || x > view.width {
                continue;
            }
            let selected = roll.selected.as_deref() == Some(note.id.as_str());
            let colour = if selected { design.text } else { tint };
            let top = floor - f32::from(note.velocity) / 127.0 * tall;
            fill(&mut out, x, top, 1.5, floor - top, 0.0, colour);
            out.push(Shape::Disc {
                centre: (x + 0.75, top),
                radius: 3.0,
                colour,
            });
        }
        if let Some(note) = roll
            .selected
            .as_deref()
            .and_then(|id| self.notes().iter().find(|note| note.id == id))
        {
            text(
                &mut out,
                &format!("{} · velocity {}", pitch_name(note.pitch), note.velocity),
                Face::Label600,
                11.0,
                design.text_secondary,
                (view.width - 10.0, lane_top + LANE_LABEL / 2.0),
                Anchor::End,
            );
        }
        // The toolbar.
        fill(&mut out, 0.0, 0.0, view.width, TOOLBAR, 0.0, design.raised);
        fill(
            &mut out,
            0.0,
            TOOLBAR - 1.0,
            view.width,
            1.0,
            0.0,
            design.border,
        );
        fill(&mut out, 0.0, TOOLBAR, KEYS, RULER, 0.0, design.chassis);
        text(
            &mut out,
            "Piano roll",
            Face::Label700,
            14.0,
            design.text,
            (10.0, TOOLBAR / 2.0),
            Anchor::Start,
        );
        fill(&mut out, 92.0, 8.0, 4.0, TOOLBAR - 16.0, 1.0, tint);
        text(
            &mut out,
            &self.title,
            Face::Label600,
            12.0,
            design.text_secondary,
            (102.0, TOOLBAR / 2.0),
            Anchor::Start,
        );
        let mut left = TOOLS_X;
        for (tool, words, wide) in TOOL_KEYS {
            let lit = roll.tool == tool;
            fill(
                &mut out,
                left,
                5.0,
                wide,
                TOOLBAR - 10.0,
                3.0,
                design.border,
            );
            fill(
                &mut out,
                left + 1.0,
                6.0,
                wide - 2.0,
                TOOLBAR - 12.0,
                2.0,
                if lit { design.accent } else { design.control },
            );
            text(
                &mut out,
                words,
                Face::Label700,
                12.0,
                if lit { design.on_accent } else { design.text },
                (left + wide / 2.0, TOOLBAR / 2.0),
                Anchor::Middle,
            );
            left += wide + 6.0;
        }
        fill(
            &mut out,
            SNAP_X,
            5.0,
            SNAP_W,
            TOOLBAR - 10.0,
            3.0,
            design.border,
        );
        fill(
            &mut out,
            SNAP_X + 1.0,
            6.0,
            SNAP_W - 2.0,
            TOOLBAR - 12.0,
            2.0,
            design.well,
        );
        text(
            &mut out,
            SNAPS[roll.snap].0,
            Face::Label600,
            12.0,
            design.text,
            (SNAP_X + SNAP_W / 2.0 - 5.0, TOOLBAR / 2.0),
            Anchor::Middle,
        );
        // The chip opens on the next snap: a small arrow, drawn, since the label font has no arrow.
        let (ax, ay) = (SNAP_X + SNAP_W - 12.0, TOOLBAR / 2.0 - 2.0);
        out.push(Shape::Triangle {
            points: [(ax - 3.5, ay), (ax + 3.5, ay), (ax, ay + 4.0)],
            colour: design.text_secondary,
        });
        let help = match (roll.tool, self.pattern.is_some()) {
            (Tool::Draw, true) => {
                "Click to add a note, drag to move, drag its right edge to resize, right-click deletes"
            }
            (Tool::Draw, false) => "No pattern here yet: the first note drawn makes one",
            (Tool::Delete, _) => "Click a note to delete it",
        };
        if view.width > SNAP_X + SNAP_W + 470.0 {
            text(
                &mut out,
                help,
                Face::Label600,
                11.0,
                design.text_muted,
                // Clear of the window's fill and close buttons at the bar's right end.
                (
                    view.width - 10.0 - 2.0 * crate::windows::BUTTON - 4.0,
                    TOOLBAR / 2.0,
                ),
                Anchor::End,
            );
        }
        out
    }
}

/// How wide a note of `length` ticks is drawn, and pressed: never narrower than a few pixels, so that a very
/// short note can still be seen and taken hold of. Its length in ticks is unchanged.
pub fn shown_width(length: u32) -> f32 {
    (length as f32 / TICKS_PER_BEAT as f32 * BEAT).max(MIN_NOTE)
}

/// The narrowest a note is drawn.
const MIN_NOTE: f32 = 5.0;

/// Where a dragged note would be: its start, length and pitch, on the snap.
pub fn dragged(note: &crate::rack::Note, drag: Drag, snap: u32) -> (u32, u32, u8) {
    let ticks = (drag.dx / BEAT * TICKS_PER_BEAT as f32) as i64;
    let snapped = |value: i64| (value as f64 / f64::from(snap)).round() as i64 * i64::from(snap);
    if drag.edge {
        let end = snapped(i64::from(note.start + note.length) + ticks)
            .max(i64::from(note.start) + i64::from(snap.max(1)));
        (note.start, (end - i64::from(note.start)) as u32, note.pitch)
    } else {
        let start = snapped(i64::from(note.start) + ticks).max(0) as u32;
        let pitch = (i32::from(note.pitch) - (drag.dy / KEY_H).round() as i32).clamp(0, 127) as u8;
        (start, note.length, pitch)
    }
}

/// The steps a pattern needs so that a note ending at `end` fits: its own steps if it does, or more unlit ones up
/// to the bar the end falls in. None if that is longer than a pattern can be.
fn lengthened(steps: &[u8], end: u32, bar: u32) -> Option<Option<Vec<u8>>> {
    let have = steps.len() as u64 * STEP_TICKS;
    if u64::from(end) <= have {
        return Some(None);
    }
    let bars = u64::from(end).div_ceil(u64::from(bar)) * u64::from(bar);
    let count = bars.div_ceil(STEP_TICKS) as usize;
    if count > usize::from(MAX_PATTERN_STEPS) {
        return None;
    }
    let mut more = steps.to_vec();
    more.resize(count, 0);
    Some(Some(more))
}

fn too_long() -> Refusal {
    Refusal {
        code: xyn_protocol::ErrorCode::InvalidArgument,
        message: format!(
            "a pattern can be at most {MAX_PATTERN_STEPS} steps (16 bars of 4/4) long"
        ),
        cycle_path: Vec::new(),
    }
}

impl Roll {
    /// Does what an edit asks, through the session. Returns the rack row to keep chosen afterwards, if it changed
    /// (a pattern made by the first note may end up on no track).
    pub fn apply(
        &mut self,
        mixer: &mut Mixer,
        rack: &Rack,
        edit: Edit,
    ) -> Result<Option<Key>, Refusal> {
        let Some(line) = rack.focus.and_then(|line| rack.lines.get(line)) else {
            return Ok(None);
        };
        let sheet = Sheet::of(mixer, rack);
        let pattern = line.pattern.as_ref();
        let id_of = |index: usize| {
            pattern
                .and_then(|p| p.notes.get(index))
                .map(|n| n.id.clone())
        };
        let ids = |id: String| json!([id]);
        match edit {
            Edit::Tool(tool) => self.tool = tool,
            Edit::Snap => self.snap = (self.snap + 1) % SNAPS.len(),
            Edit::Select(index) => self.selected = id_of(index),
            Edit::Add { tick, pitch } => {
                let length = self.length.max(1);
                let note_id = new_id();
                let note = json!({"noteId": note_id, "startTick": tick, "lengthTicks": length, "pitch": pitch, "velocity": VELOCITY});
                match pattern {
                    Some(pattern) => {
                        let add = (
                            "note.add",
                            json!({"patternId": pattern.id, "notes": [note]}),
                        );
                        match lengthened(&pattern.steps, tick + length, sheet.bar)
                            .ok_or_else(too_long)?
                        {
                            None => mixer.edit(add.0, add.1)?,
                            Some(steps) => mixer.replace_together(
                                "shell-note",
                                &[
                                    (
                                        "pattern.setSteps",
                                        json!({"patternId": pattern.id, "steps": steps}),
                                    ),
                                    add,
                                ],
                            )?,
                        }
                    }
                    None => {
                        let bars = (tick + length).div_ceil(sheet.bar).max(1) * sheet.bar;
                        let steps = (u64::from(bars) / STEP_TICKS) as usize;
                        if steps > usize::from(MAX_PATTERN_STEPS) {
                            return Err(too_long());
                        }
                        let (made, id) =
                            make_pattern(mixer, line.strip, vec![0; steps], vec![note])?;
                        self.selected = Some(note_id);
                        if let Made::Loose(_) = made {
                            return Ok(Some(Key::Pattern(id)));
                        }
                        return Ok(None);
                    }
                }
                self.selected = Some(note_id);
            }
            Edit::Remove(index) => {
                if let (Some(pattern), Some(id)) = (pattern, id_of(index)) {
                    mixer.edit(
                        "note.remove",
                        json!({"patternId": pattern.id, "noteIds": ids(id.clone())}),
                    )?;
                    if self.selected.as_deref() == Some(id.as_str()) {
                        self.selected = None;
                    }
                }
            }
            Edit::RemoveSelected => {
                if let (Some(pattern), Some(id)) = (pattern, self.selected.clone()) {
                    mixer.edit(
                        "note.remove",
                        json!({"patternId": pattern.id, "noteIds": ids(id)}),
                    )?;
                    self.selected = None;
                }
            }
            Edit::Move { note, ticks, pitch } => {
                let (Some(pattern), Some(id)) = (pattern, id_of(note)) else {
                    return Ok(None);
                };
                self.selected = Some(id.clone());
                let held = &pattern.notes[note];
                let start = (i64::from(held.start) + i64::from(ticks)).max(0);
                let ticks = (start - i64::from(held.start)) as i32;
                let pitch = (i32::from(held.pitch) + i32::from(pitch)).clamp(0, 127)
                    - i32::from(held.pitch);
                if ticks == 0 && pitch == 0 {
                    return Ok(None);
                }
                let moved = (
                    "note.move",
                    json!({"patternId": pattern.id, "noteIds": ids(id), "tickDelta": ticks, "pitchDelta": pitch}),
                );
                match lengthened(&pattern.steps, start as u32 + held.length, sheet.bar)
                    .ok_or_else(too_long)?
                {
                    None => mixer.edit(moved.0, moved.1)?,
                    Some(steps) => mixer.replace_together(
                        "shell-note",
                        &[
                            (
                                "pattern.setSteps",
                                json!({"patternId": pattern.id, "steps": steps}),
                            ),
                            moved,
                        ],
                    )?,
                }
            }
            Edit::Resize { note, length } => {
                let (Some(pattern), Some(id)) = (pattern, id_of(note)) else {
                    return Ok(None);
                };
                self.selected = Some(id.clone());
                let held = &pattern.notes[note];
                let length = length.max(1);
                if length == held.length {
                    return Ok(None);
                }
                let resized = (
                    "note.resize",
                    json!({"patternId": pattern.id, "noteIds": ids(id), "lengthTicks": length}),
                );
                match lengthened(&pattern.steps, held.start + length, sheet.bar)
                    .ok_or_else(too_long)?
                {
                    None => mixer.edit(resized.0, resized.1)?,
                    Some(steps) => mixer.replace_together(
                        "shell-note",
                        &[
                            (
                                "pattern.setSteps",
                                json!({"patternId": pattern.id, "steps": steps}),
                            ),
                            resized,
                        ],
                    )?,
                }
                self.length = length;
            }
            Edit::Velocity { note, velocity } => {
                if let (Some(pattern), Some(id)) = (pattern, id_of(note)) {
                    self.selected = Some(id.clone());
                    mixer.edit(
                        "note.setVelocity",
                        json!({"patternId": pattern.id, "noteIds": ids(id), "velocity": velocity.clamp(1, 127)}),
                    )?;
                }
            }
            Edit::Transpose(semitones) => {
                if let (Some(pattern), Some(id)) = (pattern, self.selected.clone()) {
                    mixer.edit("note.transpose", json!({"patternId": pattern.id, "noteIds": ids(id), "semitones": semitones}))?;
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kick(mixer: &Mixer) -> Key {
        let strip = mixer
            .strips()
            .iter()
            .find(|s| s.held.name == "808")
            .or_else(|| mixer.strips().iter().find(|s| s.held.name == "Kick"))
            .unwrap();
        Key::Track(strip.id.clone())
    }

    fn notes(mixer: &Mixer, key: &Key) -> Vec<crate::rack::Note> {
        let rack = Rack::of(mixer, Some(key));
        rack.lines[rack.focus.unwrap()]
            .pattern
            .as_ref()
            .map(|p| p.notes.clone())
            .unwrap_or_default()
    }

    #[test]
    fn the_first_note_on_a_track_makes_its_pattern_and_later_ones_are_added_to_it() {
        let mut mixer = Mixer::demo_without_clips();
        let key = kick(&mixer);
        let mut roll = Roll::default();
        let rack = Rack::of(&mixer, Some(&key));
        assert_eq!(Sheet::of(&mixer, &rack).pattern, None);
        roll.apply(
            &mut mixer,
            &rack,
            Edit::Add {
                tick: 960,
                pitch: 41,
            },
        )
        .unwrap();
        let held = notes(&mixer, &key);
        assert_eq!(held.len(), 1);
        assert_eq!(
            (
                held[0].start,
                held[0].length,
                held[0].pitch,
                held[0].velocity
            ),
            (960, 240, 41, VELOCITY)
        );
        assert_eq!(roll.selected.as_deref(), Some(held[0].id.as_str()));
        let rack = Rack::of(&mixer, Some(&key));
        roll.apply(&mut mixer, &rack, Edit::Add { tick: 0, pitch: 48 })
            .unwrap();
        assert_eq!(notes(&mixer, &key).len(), 2);
        assert_eq!(mixer.project()["patterns"].as_object().unwrap().len(), 1);
    }

    #[test]
    fn zoomed_out_a_narrow_note_still_moves_and_below_the_keys_is_nothing() {
        let mut mixer = Mixer::demo_without_clips();
        let key = kick(&mixer);
        let mut roll = Roll::default();
        let rack = Rack::of(&mixer, Some(&key));
        roll.apply(&mut mixer, &rack, Edit::Add { tick: 0, pitch: 0 })
            .unwrap();
        let rack = Rack::of(&mixer, Some(&key));
        let mut sheet = Sheet::of(&mixer, &rack);
        sheet.zoom = (0.25, 0.25);
        let view = View {
            left: 0.0,
            top: 0.0,
            width: 1400.0,
            height: 2000.0,
        };
        let row = TOOLBAR + RULER + 127.0 * sheet.key_h() + sheet.key_h() / 2.0;
        // The note's left pixel moves it, its right one stretches it.
        let (left, right) = (sheet.x_of(view, 0.0), sheet.x_of(view, 240.0));
        assert_eq!(
            sheet.spot(&roll, view, left + 0.5, row),
            Some(Spot::Note(0, false))
        );
        assert_eq!(
            sheet.spot(&roll, view, right - 0.5, row),
            Some(Spot::Note(0, true))
        );
        // Under the lowest key, above the velocity lane, no note is made.
        let below = TOOLBAR + RULER + 128.0 * sheet.key_h() + 4.0;
        assert!(below < view.height - LANE);
        assert_eq!(sheet.spot(&roll, view, left + 40.0, below), None);
    }

    #[test]
    fn a_note_past_the_end_lengthens_the_pattern_by_whole_bars() {
        let mut mixer = Mixer::demo_without_clips();
        let key = kick(&mixer);
        let mut roll = Roll::default();
        let rack = Rack::of(&mixer, Some(&key));
        roll.apply(&mut mixer, &rack, Edit::Add { tick: 0, pitch: 60 })
            .unwrap();
        let rack = Rack::of(&mixer, Some(&key));
        assert_eq!(
            rack.lines[rack.focus.unwrap()]
                .pattern
                .as_ref()
                .unwrap()
                .steps
                .len(),
            16
        );
        // In the second bar.
        roll.apply(
            &mut mixer,
            &rack,
            Edit::Add {
                tick: 3840 + 960,
                pitch: 60,
            },
        )
        .unwrap();
        let rack = Rack::of(&mixer, Some(&key));
        assert_eq!(
            rack.lines[rack.focus.unwrap()]
                .pattern
                .as_ref()
                .unwrap()
                .steps
                .len(),
            32
        );
        assert_eq!(notes(&mixer, &key).len(), 2);
        // One undo takes back the note and the longer pattern together.
        mixer.undo().unwrap();
        let rack = Rack::of(&mixer, Some(&key));
        assert_eq!(
            rack.lines[rack.focus.unwrap()]
                .pattern
                .as_ref()
                .unwrap()
                .steps
                .len(),
            16
        );
    }

    #[test]
    fn notes_move_resize_change_velocity_and_go() {
        let mut mixer = Mixer::demo_without_clips();
        let key = kick(&mixer);
        let mut roll = Roll::default();
        let rack = Rack::of(&mixer, Some(&key));
        roll.apply(
            &mut mixer,
            &rack,
            Edit::Add {
                tick: 240,
                pitch: 60,
            },
        )
        .unwrap();
        let step = |roll: &mut Roll, mixer: &mut Mixer, edit| {
            let rack = Rack::of(mixer, Some(&key));
            roll.apply(mixer, &rack, edit).unwrap();
            notes(mixer, &key)[0].clone()
        };
        let note = step(
            &mut roll,
            &mut mixer,
            Edit::Move {
                note: 0,
                ticks: 480,
                pitch: 2,
            },
        );
        assert_eq!((note.start, note.pitch), (720, 62));
        let note = step(
            &mut roll,
            &mut mixer,
            Edit::Resize {
                note: 0,
                length: 960,
            },
        );
        assert_eq!(note.length, 960);
        // A new note takes the last length.
        assert_eq!(roll.length, 960);
        let note = step(
            &mut roll,
            &mut mixer,
            Edit::Velocity {
                note: 0,
                velocity: 40,
            },
        );
        assert_eq!(note.velocity, 40);
        let note = step(&mut roll, &mut mixer, Edit::Transpose(-1));
        assert_eq!(note.pitch, 61);
        let rack = Rack::of(&mixer, Some(&key));
        roll.apply(&mut mixer, &rack, Edit::RemoveSelected).unwrap();
        assert!(notes(&mixer, &key).is_empty());
        assert_eq!(roll.selected, None);
    }

    #[test]
    fn a_press_finds_notes_their_edges_the_grid_and_the_tools() {
        let mut mixer = Mixer::demo_without_clips();
        let key = kick(&mixer);
        let mut roll = Roll::default();
        let rack = Rack::of(&mixer, Some(&key));
        roll.apply(
            &mut mixer,
            &rack,
            Edit::Add {
                tick: 960,
                pitch: 60,
            },
        )
        .unwrap();
        let sheet = Sheet::of(&mixer, &Rack::of(&mixer, Some(&key)));
        let view = View {
            left: 0.0,
            top: (127.0 - 60.0) * KEY_H - 100.0,
            width: 1000.0,
            height: 600.0,
        };
        let y = TOOLBAR + RULER + 100.0 + KEY_H / 2.0;
        let x = KEYS + BEAT;
        assert_eq!(
            sheet.spot(&roll, view, x + 2.0, y),
            Some(Spot::Note(0, false))
        );
        // A quarter-beat note is 20 px wide: its last pixels are its edge.
        assert_eq!(
            sheet.spot(&roll, view, x + BEAT / 4.0 - 2.0, y),
            Some(Spot::Note(0, true))
        );
        assert_eq!(
            sheet.spot(&roll, view, x + BEAT * 2.0 + 30.0, y),
            Some(Spot::Grid(960 * 3 + 240, 60))
        );
        assert_eq!(
            sheet.spot(&roll, view, x + 2.0, y - KEY_H),
            Some(Spot::Grid(960, 61))
        );
        assert_eq!(
            sheet.spot(&roll, view, TOOLS_X + 4.0, 10.0),
            Some(Spot::Tool(Tool::Draw))
        );
        assert_eq!(
            sheet.spot(&roll, view, SNAP_X + 4.0, 10.0),
            Some(Spot::Snap)
        );
        assert!(matches!(
            sheet.spot(&roll, view, x + 1.0, view.height - 20.0),
            Some(Spot::Velocity(0, _))
        ));
    }

    #[test]
    fn a_drag_lands_on_the_snap() {
        let note = crate::rack::Note {
            id: String::new(),
            start: 960,
            length: 240,
            pitch: 60,
            velocity: 100,
        };
        let drag = Drag {
            note: 0,
            edge: false,
            dx: BEAT * 0.6,
            dy: -KEY_H * 2.2,
        };
        assert_eq!(dragged(&note, drag, 240), (960 + 480, 240, 62));
        let drag = Drag {
            note: 0,
            edge: true,
            dx: BEAT,
            dy: 0.0,
        };
        assert_eq!(dragged(&note, drag, 240), (960, 1200, 60));
        // An edge cannot pass the note's start.
        let drag = Drag {
            note: 0,
            edge: true,
            dx: -BEAT * 4.0,
            dy: 0.0,
        };
        assert_eq!(dragged(&note, drag, 240), (960, 240, 60));
    }

    #[test]
    fn a_velocity_press_on_a_chord_takes_the_handle_pressed_and_short_notes_stay_visible() {
        let mut mixer = Mixer::demo_without_clips();
        let key = kick(&mixer);
        let mut roll = Roll::default();
        for pitch in [60, 64] {
            let rack = Rack::of(&mixer, Some(&key));
            roll.apply(&mut mixer, &rack, Edit::Add { tick: 0, pitch })
                .unwrap();
        }
        let rack = Rack::of(&mixer, Some(&key));
        roll.apply(
            &mut mixer,
            &rack,
            Edit::Velocity {
                note: 0,
                velocity: 40,
            },
        )
        .unwrap();
        roll.selected = None;
        let sheet = Sheet::of(&mixer, &Rack::of(&mixer, Some(&key)));
        let notes = &sheet.pattern.as_ref().unwrap().notes;
        let loud = notes.iter().position(|n| n.velocity == VELOCITY).unwrap();
        let view = View {
            left: 0.0,
            top: 0.0,
            width: 800.0,
            height: 600.0,
        };
        let floor = view.height - 4.0;
        let tall = LANE - LANE_LABEL - 8.0;
        // On the loud note's handle, not the quiet one's, at the same place in time.
        let y = floor - f32::from(VELOCITY) / 127.0 * tall;
        assert!(
            matches!(sheet.spot(&roll, view, KEYS + 1.0, y), Some(Spot::Velocity(index, _)) if index == loud)
        );
        assert!(shown_width(1) >= MIN_NOTE);
    }

    #[test]
    fn pitch_names_put_middle_c_at_c4() {
        assert_eq!(pitch_name(60), "C4");
        assert_eq!(pitch_name(41), "F2");
        assert_eq!(pitch_name(0), "C-1");
    }
}
