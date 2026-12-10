//! The channel rack: a row for each instrument and audio track, in the playlist's order (one track is one
//! playlist row, one rack row and one mixer strip), with the steps of the pattern that track plays. Under the
//! tracks, the patterns that are on no track, each a row of its own, so that a pattern the engine could not place
//! is still shown and can still be edited. As `design/preview/rack.html` draws it: light, pan, level, the track's
//! number, its channel button, the select slot, then the steps in groups of four (slate, bronze) or, for a
//! pattern with notes, a small picture of them.
//!
//! What a row shows comes from the project as the session reports it, and nothing else: a track with no pattern
//! has a row of unlit steps one bar long, and the first step lit there makes the pattern ([`Rack::press_step`]).
//!
//! Like [`crate::playlist`], this turns state into plain shapes and says what a point is on, with no toolkit in it.

use serde_json::{Value, json};
use xyn_protocol::{ErrorCode, MAX_PATTERN_STEPS, TICKS_PER_BEAT};

use crate::mixer::{Kind, Mixer, Refusal, db_to_fader, new_id};
use crate::paint::{Anchor, Colour, Design, Face, Rect, Shape, Sheet};

/// The window's own bar: its name, swing and the selected row's pattern.
pub const HEADER: f32 = 34.0;
/// One row (`size.rackRow`).
pub const ROW: f32 = 30.0;
/// The line over the patterns that are on no track.
pub const LOOSE_LABEL: f32 = 20.0;
/// The bar under the rows with the key that adds a track.
pub const FOOT: f32 = 30.0;
const TOP_PAD: f32 = 6.0;

const LIGHT_X: f32 = 14.0;
const PAN_X: f32 = 24.0;
const LEVEL_X: f32 = 46.0;
const KNOB: f32 = 16.0;
const NUMBER_X: f32 = 68.0;
const NUMBER_W: f32 = 26.0;
const NAME_X: f32 = 100.0;
/// `size.channelButton`.
const NAME_W: f32 = 140.0;
const NAME_H: f32 = 22.0;
const PICK_X: f32 = 246.0;
/// Where the first step begins.
pub const STEPS_X: f32 = 257.0;
/// `size.step`: 14 by 24, 4 apart.
pub const STEP_W: f32 = 14.0;
pub const STEP_H: f32 = 24.0;
pub const STEP_PITCH: f32 = 18.0;
/// The swing slider in the header, from its right end.
const SWING_W: f32 = 54.0;

/// Where the swing slider starts in a header this wide: clear of the window's fill and close buttons at its
/// right end.
fn swing_at(width: f32) -> f32 {
    width - 150.0 - 2.0 * crate::windows::BUTTON - 4.0
}

/// Ticks in one step: a sixteenth.
pub const STEP_TICKS: u64 = TICKS_PER_BEAT as u64 / 4;
/// The velocity a step is lit at (of 127).
pub const LIT: u8 = 100;
/// Below this a lit step is drawn soft.
const SOFT_BELOW: u8 = 64;

/// The colours of the tokens that the rack and the piano roll use and the mixer does not.
#[derive(Debug, Clone)]
pub struct Ink {
    pub step_off: [Colour; 2],
    pub step_on: [Colour; 2],
    pub step_soft: [Colour; 2],
    pub step_slot: Colour,
    pub step_slot_lit: Colour,
    pub key_white: Colour,
    pub key_black: Colour,
    pub key_label: Colour,
    pub key_lit: Colour,
    pub grid_bar: Colour,
    pub grid_beat: Colour,
    pub grid_sub: Colour,
    pub lane: Colour,
    pub lane_alt: Colour,
}

const TOKENS: &str = include_str!("../../../design/tokens/xyn.tokens.json");

impl Ink {
    pub fn get() -> &'static Self {
        static INK: std::sync::OnceLock<Ink> = std::sync::OnceLock::new();
        INK.get_or_init(|| {
            let tokens: Value = serde_json::from_str(TOKENS).expect("the design's tokens are JSON");
            let colour = |path: &str| {
                let mut at = &tokens["color"];
                for part in path.split('.') {
                    at = &at[part];
                }
                at["$value"]
                    .as_str()
                    .and_then(Colour::hex)
                    .unwrap_or_else(|| panic!("the token color.{path} is not a colour"))
            };
            Self {
                step_off: [colour("step.offA"), colour("step.offB")],
                step_on: [colour("step.onA"), colour("step.onB")],
                step_soft: [colour("step.softA"), colour("step.softB")],
                step_slot: colour("step.slot"),
                step_slot_lit: colour("step.slotLit"),
                key_white: colour("key.white"),
                key_black: colour("key.black"),
                key_label: colour("key.label"),
                key_lit: colour("key.lit"),
                grid_bar: colour("grid.bar"),
                grid_beat: colour("grid.beat"),
                grid_sub: colour("grid.sub"),
                lane: colour("grid.lane"),
                lane_alt: colour("grid.laneAlt"),
            }
        })
    }
}

/// A pattern as the session reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Pattern {
    pub id: String,
    pub name: String,
    /// Velocity of each step, 0 for a rest. Their count is the pattern's length.
    pub steps: Vec<u8>,
    /// The notes, in the session's order.
    pub notes: Vec<Note>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: String,
    pub start: u32,
    pub length: u32,
    pub pitch: u8,
    pub velocity: u8,
}

impl Pattern {
    pub fn of(id: &str, held: &Value) -> Self {
        let notes = held["notes"]
            .as_array()
            .map(|notes| {
                notes
                    .iter()
                    .filter_map(|note| {
                        Some(Note {
                            id: note["noteId"].as_str()?.to_owned(),
                            start: note["startTick"].as_u64()? as u32,
                            length: note["lengthTicks"].as_u64()? as u32,
                            pitch: note["pitch"].as_u64()? as u8,
                            velocity: note["velocity"].as_u64()? as u8,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            id: id.to_owned(),
            name: held["name"].as_str().unwrap_or("Pattern").to_owned(),
            steps: held["steps"]
                .as_array()
                .map(|steps| {
                    steps
                        .iter()
                        .map(|step| step.as_u64().unwrap_or(0).min(127) as u8)
                        .collect()
                })
                .unwrap_or_default(),
            notes,
        }
    }

    /// How long it plays, in ticks: its steps, which the notes must fit in.
    pub fn ticks(&self) -> u64 {
        self.steps.len().max(1) as u64 * STEP_TICKS
    }
}

/// One row of the rack.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// The track's strip in the mixer; none for a pattern on no track.
    pub strip: Option<usize>,
    pub pattern: Option<Pattern>,
    /// Steps drawn when the row has no pattern: one bar of the opening meter, all unlit.
    pub blank: usize,
}

impl Line {
    /// The steps the row shows.
    pub fn steps(&self) -> Vec<u8> {
        match &self.pattern {
            Some(pattern) => pattern.steps.clone(),
            None => vec![0; self.blank],
        }
    }

    /// Whether the row shows its notes rather than its steps.
    pub fn shows_notes(&self) -> bool {
        self.pattern
            .as_ref()
            .is_some_and(|pattern| !pattern.notes.is_empty())
    }
}

/// What a row is, kept by the shell across refreshes: a track by its id, or a pattern on no track by its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Track(String),
    Pattern(String),
}

/// The rack as the project holds it now.
#[derive(Debug, Clone, PartialEq)]
pub struct Rack {
    pub lines: Vec<Line>,
    /// Where the patterns on no track begin in [`Rack::lines`].
    pub loose: usize,
    /// The row the piano roll edits: the selected track's, or a pattern on no track the shell chose.
    pub focus: Option<usize>,
}

/// Steps in one bar of the project's opening meter, as the playlist places a new pattern.
pub fn bar_steps(project: &Value) -> usize {
    let meter = &project["tempoMap"][0];
    let beats = meter["numerator"].as_u64().map_or(4, |n| n.clamp(1, 32));
    let beat_ticks = meter["denominator"]
        .as_u64()
        .filter(|unit| matches!(unit, 1 | 2 | 4 | 8 | 16 | 32))
        .map_or(u64::from(TICKS_PER_BEAT), |unit| {
            u64::from(TICKS_PER_BEAT) * 4 / unit
        });
    (beats * beat_ticks)
        .div_ceil(STEP_TICKS)
        .clamp(1, u64::from(MAX_PATTERN_STEPS)) as usize
}

/// The pattern a track plays: the one its earliest clip places, if any.
fn pattern_of_track(project: &Value, track: &str) -> Option<String> {
    let clips = project["clips"].as_object()?;
    clips
        .values()
        .filter(|clip| clip["trackId"].as_str() == Some(track))
        .filter_map(|clip| {
            Some((
                clip["startTick"].as_u64().unwrap_or(0),
                clip["patternId"].as_str()?.to_owned(),
            ))
        })
        .min()
        .map(|(_, pattern)| pattern)
}

impl Rack {
    /// The rack of the project the mixer holds. `focus` is the row the shell chose for the piano roll; with none,
    /// or one that is gone, the selected track's row is chosen, or else the first row.
    pub fn of(mixer: &Mixer, focus: Option<&Key>) -> Self {
        let project = mixer.project();
        let strips = mixer.strips();
        let blank = bar_steps(project);
        let patterns = project["patterns"].as_object();
        let pattern = |id: &str| {
            patterns
                .and_then(|all| all.get(id))
                .map(|held| Pattern::of(id, held))
        };
        let mut lines: Vec<Line> = (0..strips.len())
            .filter(|&index| matches!(strips[index].look.kind, Kind::Instrument | Kind::Audio))
            .map(|index| Line {
                strip: Some(index),
                pattern: pattern_of_track(project, &strips[index].id).and_then(|id| pattern(&id)),
                blank,
            })
            .collect();
        let loose = lines.len();
        if let Some(all) = patterns {
            let placed: Vec<&str> = project["clips"]
                .as_object()
                .map(|clips| {
                    clips
                        .values()
                        .filter_map(|clip| clip["patternId"].as_str())
                        .collect()
                })
                .unwrap_or_default();
            let mut free: Vec<Pattern> = all
                .iter()
                .filter(|(id, _)| !placed.contains(&id.as_str()))
                .map(|(id, held)| Pattern::of(id, held))
                .collect();
            free.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
            lines.extend(free.into_iter().map(|pattern| Line {
                strip: None,
                pattern: Some(pattern),
                blank,
            }));
        }
        let find = |key: &Key| {
            lines.iter().position(|line| match key {
                Key::Track(id) => line.strip.is_some_and(|index| strips[index].id == *id),
                Key::Pattern(id) => {
                    line.strip.is_none() && line.pattern.as_ref().is_some_and(|p| p.id == *id)
                }
            })
        };
        let focus = focus
            .and_then(find)
            .or_else(|| {
                lines
                    .iter()
                    .position(|line| line.strip == Some(mixer.selected()))
            })
            .or((!lines.is_empty()).then_some(0));
        Self {
            lines,
            loose,
            focus,
        }
    }

    /// The key that names a row across refreshes.
    pub fn key(&self, mixer: &Mixer, line: usize) -> Option<Key> {
        let line = self.lines.get(line)?;
        match (line.strip, &line.pattern) {
            (Some(index), _) => Some(Key::Track(mixer.strips().get(index)?.id.clone())),
            (None, Some(pattern)) => Some(Key::Pattern(pattern.id.clone())),
            (None, None) => None,
        }
    }

    fn top_of(&self, line: usize) -> f32 {
        let label = if line >= self.loose && self.loose < self.lines.len() {
            LOOSE_LABEL
        } else {
            0.0
        };
        HEADER + TOP_PAD + line as f32 * ROW + label
    }

    /// How large the rack is, before scrolling.
    pub fn size(&self) -> (f32, f32) {
        let widest = self
            .lines
            .iter()
            .map(|line| line.steps().len().max(16))
            .max()
            .unwrap_or(16);
        let rows = self.top_of(self.lines.len()) + 4.0;
        (STEPS_X + widest as f32 * STEP_PITCH + 10.0, rows + FOOT)
    }

    /// The text in the header for the row the piano roll edits.
    pub fn focus_words(&self, mixer: &Mixer) -> String {
        let Some(line) = self.focus.and_then(|line| self.lines.get(line)) else {
            return "No tracks".to_owned();
        };
        let track = line
            .strip
            .map(|index| mixer.strips()[index].held.name.clone());
        match (&line.pattern, track) {
            (Some(pattern), Some(track)) => format!("{track} · {}", pattern.name),
            (Some(pattern), None) => format!("{} · on no track", pattern.name),
            (None, Some(track)) => format!("{track} · no pattern yet"),
            (None, None) => String::new(),
        }
    }
}

/// What a point in the rack is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    /// A track's mute light, by strip.
    Light(usize),
    /// A track's pan knob, by strip: the engine has no pan yet.
    Pan(usize),
    /// A track's level knob, by strip.
    Level(usize),
    /// A row's channel button or number: chooses it for the piano roll; by row.
    Choose(usize),
    /// A step of a row: (row, step).
    Step(usize, usize),
    /// The swing slider: the engine has no swing yet.
    Swing,
    /// The key that adds a track.
    Add,
}

/// The rack as it is scrolled: how far, and how large the view is.
pub type View = crate::playlist::View;

impl Rack {
    /// Keeps the scroll inside the rack.
    pub fn clamped(&self, view: View) -> View {
        let (wide, high) = self.size();
        View {
            left: view.left.clamp(0.0, (wide - view.width).max(0.0)),
            top: view.top.clamp(0.0, (high - view.height).max(0.0)),
            ..view
        }
    }

    /// The row at a height of the view, wherever across it: a row partly under the header or the foot is not
    /// drawn, so it is not there.
    pub fn line_at(&self, view: View, y: f32) -> Option<usize> {
        if y < HEADER || y >= view.height - FOOT {
            return None;
        }
        let y = y + view.top;
        (0..self.lines.len()).find(|&line| {
            let top = self.top_of(line);
            let shown = top - view.top;
            shown >= HEADER && shown + ROW <= view.height - FOOT && y >= top && y < top + ROW
        })
    }

    /// What is under a point of the view.
    pub fn spot(&self, view: View, x: f32, y: f32) -> Option<Spot> {
        if y < HEADER {
            let swing = swing_at(view.width);
            return (x >= swing - 4.0 && x <= swing + SWING_W + 4.0).then_some(Spot::Swing);
        }
        if y >= view.height - FOOT {
            return (NAME_X..=NAME_X + NAME_W).contains(&x).then_some(Spot::Add);
        }
        let line = self.line_at(view, y)?;
        let (x, y) = (x + view.left, y + view.top);
        let row = &self.lines[line];
        let middle = self.top_of(line) + ROW / 2.0;
        if x >= STEPS_X {
            if row.shows_notes() {
                return Some(Spot::Choose(line));
            }
            let index = ((x - STEPS_X) / STEP_PITCH) as usize;
            let within = (x - STEPS_X) - index as f32 * STEP_PITCH <= STEP_W;
            let tall = (y - middle).abs() <= STEP_H / 2.0;
            return (index < row.steps().len() && within && tall)
                .then_some(Spot::Step(line, index));
        }
        if (NUMBER_X..NAME_X + NAME_W + 12.0).contains(&x) {
            return Some(Spot::Choose(line));
        }
        let strip = row.strip?;
        let near = |left: f32| x >= left - 2.0 && x <= left + KNOB + 2.0;
        if (x - LIGHT_X).abs() <= 7.0 {
            Some(Spot::Light(strip))
        } else if near(PAN_X) {
            Some(Spot::Pan(strip))
        } else if near(LEVEL_X) {
            Some(Spot::Level(strip))
        } else {
            None
        }
    }

    /// The rack's shapes in the view's own coordinates.
    pub fn shapes(&self, mixer: &Mixer, view: View) -> Vec<Shape> {
        let design = Design::get();
        let ink = Ink::get();
        let strips = mixer.strips();
        let mut out = Vec::with_capacity(64 + self.lines.len() * 40);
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
        // The window's body: the lighter grey of the tool windows.
        fill(
            &mut out,
            0.0,
            0.0,
            view.width,
            view.height,
            0.0,
            design.raised,
        );
        for (line, row) in self.lines.iter().enumerate() {
            let top = self.top_of(line) - view.top;
            // Iced draws a canvas's pictures and text over its shapes, so a row partly under the header or the
            // foot is left out rather than drawn over them.
            if top < HEADER || top + ROW > view.height - FOOT {
                continue;
            }
            let middle = top + ROW / 2.0;
            let x = |at: f32| at - view.left;
            let chosen = self.focus == Some(line);
            if line == self.loose {
                text(
                    &mut out,
                    "PATTERNS ON NO TRACK",
                    Face::Label600,
                    10.0,
                    design.text_secondary,
                    (x(NAME_X), top - LOOSE_LABEL / 2.0 + 2.0),
                    Anchor::Start,
                );
            }
            let strip = row.strip.map(|index| &strips[index]);
            let muted = strip.is_some_and(|strip| strip.held.muted);
            if let Some(strip) = strip {
                // The mute light: lit while the track plays.
                out.push(Shape::Disc {
                    centre: (x(LIGHT_X), middle),
                    radius: 4.0,
                    colour: if muted { design.well } else { design.play },
                });
                // Pan: drawn at the middle, since the engine holds no pan yet. Level: the track's gain.
                knob(
                    &mut out,
                    design,
                    (x(PAN_X), middle - KNOB / 2.0),
                    0.5,
                    design.select,
                    true,
                );
                knob(
                    &mut out,
                    design,
                    (x(LEVEL_X), middle - KNOB / 2.0),
                    db_to_fader(strip.held.gain_db),
                    design.accent,
                    false,
                );
            }
            fill(
                &mut out,
                x(NUMBER_X),
                middle - 10.0,
                NUMBER_W,
                20.0,
                4.0,
                design.border,
            );
            fill(
                &mut out,
                x(NUMBER_X) + 1.0,
                middle - 9.0,
                NUMBER_W - 2.0,
                18.0,
                3.0,
                design.well,
            );
            text(
                &mut out,
                strip.map_or("–", |strip| strip.look.number.as_str()),
                Face::Mono400,
                10.0,
                design.text_secondary,
                (x(NUMBER_X) + NUMBER_W / 2.0, middle),
                Anchor::Middle,
            );
            // The channel button, in the track's colour; a pattern on no track is the plain control grey.
            let tint = strip.map_or(design.control, |strip| design.track(strip.look.colour));
            let face = if muted {
                tint.dimmed(0.45)
            } else {
                tint.dimmed(0.62)
            };
            let name_top = middle - NAME_H / 2.0;
            if chosen {
                fill(
                    &mut out,
                    x(NAME_X) - 2.0,
                    name_top - 2.0,
                    NAME_W + 4.0,
                    NAME_H + 4.0,
                    5.0,
                    design.select,
                );
            }
            fill(
                &mut out,
                x(NAME_X),
                name_top,
                NAME_W,
                NAME_H,
                4.0,
                design.border,
            );
            fill(
                &mut out,
                x(NAME_X) + 1.0,
                name_top + 1.0,
                NAME_W - 2.0,
                NAME_H - 2.0,
                3.0,
                face,
            );
            fill(
                &mut out,
                x(NAME_X) + 2.0,
                name_top + 1.0,
                NAME_W - 4.0,
                1.0,
                0.0,
                design.bevel_light,
            );
            fill(
                &mut out,
                x(NAME_X) + 2.0,
                name_top + NAME_H - 3.0,
                NAME_W - 4.0,
                2.0,
                0.0,
                design.bevel_dark,
            );
            let name = match (strip, &row.pattern) {
                (Some(strip), _) => strip.held.name.as_str(),
                (None, Some(pattern)) => pattern.name.as_str(),
                (None, None) => "",
            };
            text(
                &mut out,
                &fit(name, 18),
                Face::Label700,
                13.0,
                if muted {
                    design.text_muted
                } else {
                    design.text
                },
                (x(NAME_X) + NAME_W / 2.0, middle),
                Anchor::Middle,
            );
            // The select slot: lit for the row the piano roll edits.
            fill(
                &mut out,
                x(PICK_X),
                middle - 9.0,
                5.0,
                18.0,
                2.0,
                design.border,
            );
            fill(
                &mut out,
                x(PICK_X) + 1.0,
                middle - 8.0,
                3.0,
                16.0,
                1.0,
                if chosen { design.select } else { design.well },
            );
            if row.shows_notes() {
                let pattern = row
                    .pattern
                    .as_ref()
                    .expect("a row with notes has a pattern");
                let wide = row.steps().len().max(16) as f32 * STEP_PITCH - 4.0;
                let (left, high) = (x(STEPS_X), STEP_H);
                fill(
                    &mut out,
                    left,
                    middle - high / 2.0,
                    wide,
                    high,
                    4.0,
                    design.border,
                );
                fill(
                    &mut out,
                    left + 1.0,
                    middle - high / 2.0 + 1.0,
                    wide - 2.0,
                    high - 2.0,
                    3.0,
                    design.well,
                );
                let span = pattern.ticks() as f32;
                let (low, highest) = pattern
                    .notes
                    .iter()
                    .fold((u8::MAX, 0), |(low, high), note| {
                        (low.min(note.pitch), high.max(note.pitch))
                    });
                let ink_colour = strip.map_or(design.text_secondary, |strip| {
                    design.track(strip.look.colour)
                });
                for note in &pattern.notes {
                    let from = left + 2.0 + note.start as f32 / span * (wide - 4.0);
                    let w = (note.length as f32 / span * (wide - 4.0) - 1.0).max(2.0);
                    let share = if highest > low {
                        f32::from(note.pitch - low) / f32::from(highest - low)
                    } else {
                        0.5
                    };
                    let y = middle + high / 2.0 - 5.0 - share * (high - 10.0);
                    fill(&mut out, from, y - 1.0, w, 2.0, 1.0, ink_colour);
                }
                continue;
            }
            let steps = row.steps();
            let ghost = row.pattern.is_none();
            for (index, &velocity) in steps.iter().enumerate() {
                let left = x(STEPS_X + index as f32 * STEP_PITCH);
                if left + STEP_W < 0.0 || left > view.width {
                    continue;
                }
                let group = (index / 4) % 2;
                let state = match velocity {
                    0 => 0,
                    v if v < SOFT_BELOW => 2,
                    _ => 1,
                };
                let top = middle - STEP_H / 2.0;
                if ghost {
                    // No pattern yet: the steps are drawn as an outline, ready to be lit.
                    fill(&mut out, left, top, STEP_W, STEP_H, 3.0, design.border);
                    fill(
                        &mut out,
                        left + 1.0,
                        top + 1.0,
                        STEP_W - 2.0,
                        STEP_H - 2.0,
                        2.0,
                        ink.step_off[group].dimmed(0.7),
                    );
                    continue;
                }
                // The rendered button: a cell of 20 by 30 with 3 of room round a step of 14 by 24.
                let cell = (group * 3 + state) as f32;
                out.push(Shape::Sprite {
                    sheet: Sheet::Steps,
                    from: Rect::new(cell * 60.0, 0.0, 60.0, 90.0),
                    to: Rect::new(left - 3.0, top - 3.0, STEP_W + 6.0, STEP_H + 6.0),
                });
            }
        }
        // The header, over the rows that scroll under it.
        fill(&mut out, 0.0, 0.0, view.width, HEADER, 0.0, design.chassis);
        fill(
            &mut out,
            0.0,
            HEADER - 1.0,
            view.width,
            1.0,
            0.0,
            design.border,
        );
        text(
            &mut out,
            "Channel rack",
            Face::Label700,
            16.0,
            design.text,
            (16.0, HEADER / 2.0),
            Anchor::Start,
        );
        text(
            &mut out,
            &self.focus_words(mixer),
            Face::Label600,
            12.0,
            design.text_secondary,
            (140.0, HEADER / 2.0),
            Anchor::Start,
        );
        let swing = swing_at(view.width);
        text(
            &mut out,
            "Swing",
            Face::Label600,
            12.0,
            design.text_muted,
            (swing - 8.0, HEADER / 2.0),
            Anchor::End,
        );
        fill(
            &mut out,
            swing,
            HEADER / 2.0 - 2.0,
            SWING_W,
            4.0,
            2.0,
            design.well,
        );
        // Swing has no engine call yet: the slider rests at none, and dim.
        fill(
            &mut out,
            swing - 4.0,
            HEADER / 2.0 - 6.0,
            8.0,
            12.0,
            2.0,
            design.hover.dimmed(0.7),
        );
        text(
            &mut out,
            "no engine call",
            Face::Label600,
            10.0,
            design.text_muted,
            (swing + SWING_W + 8.0, HEADER / 2.0),
            Anchor::Start,
        );
        // The foot: the key that adds a track.
        let foot = view.height - FOOT;
        fill(&mut out, 0.0, foot, view.width, FOOT, 0.0, design.raised);
        fill(&mut out, 0.0, foot, view.width, 1.0, 0.0, design.border);
        fill(
            &mut out,
            NAME_X,
            foot + 5.0,
            NAME_W,
            20.0,
            3.0,
            design.border,
        );
        fill(
            &mut out,
            NAME_X + 1.0,
            foot + 6.0,
            NAME_W - 2.0,
            18.0,
            2.0,
            design.control,
        );
        text(
            &mut out,
            "+",
            Face::Label700,
            16.0,
            design.text,
            (NAME_X + NAME_W / 2.0, foot + 15.0),
            Anchor::Middle,
        );
        if self.lines.is_empty() {
            text(
                &mut out,
                "No instrument or audio tracks yet. Press + to add one.",
                Face::Label600,
                12.0,
                design.text_secondary,
                (16.0, HEADER + 24.0),
                Anchor::Start,
            );
        }
        out
    }
}

/// A word cut to `most` letters, with an ellipsis if it was longer.
fn fit(words: &str, most: usize) -> String {
    if words.chars().count() <= most {
        words.to_owned()
    } else {
        let mut cut: String = words.chars().take(most - 1).collect();
        cut.push('…');
        cut
    }
}

/// The mockup's 16 px knob: a track from seven o'clock round to five, an arc to where it points, a body and a
/// pointer. A pan knob's arc starts at the top.
fn knob(
    out: &mut Vec<Shape>,
    design: &Design,
    (x, y): (f32, f32),
    value: f32,
    colour: Colour,
    from_top: bool,
) {
    let half = KNOB / 2.0;
    let centre = (x + half, y + half);
    let width = 1.5;
    let radius = half - width / 2.0 - 0.5;
    let angle = -135.0 + 270.0 * value.clamp(0.0, 1.0);
    out.push(Shape::Arc {
        centre,
        radius,
        from: -135.0,
        to: 135.0,
        width,
        colour: design.well,
    });
    let start = if from_top { 0.0 } else { -135.0 };
    if (angle - start).abs() >= 0.5 {
        out.push(Shape::Arc {
            centre,
            radius,
            from: angle.min(start),
            to: angle.max(start),
            width,
            colour,
        });
    }
    let body = radius - width - 0.5;
    out.push(Shape::Disc {
        centre,
        radius: body,
        colour: design.cap,
    });
    let turn = angle.to_radians();
    let point = |reach: f32| (centre.0 + reach * turn.sin(), centre.1 - reach * turn.cos());
    out.push(Shape::Line {
        points: vec![point(body * 0.3), point(body - 0.5)],
        width: 1.3,
        colour: design.text,
    });
}

/// What a press on a step did, for the bar when the engine could not place a new pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Made {
    /// The step was set on a pattern that was there.
    Set,
    /// A pattern was made and placed on the track at the first bar.
    Placed,
    /// A pattern was made, but the engine refused to place it, so it is on no track. Holds the engine's words.
    Loose(String),
}

/// Where a new pattern goes on a track: the first bar, or the first bar after every clip already there (audio
/// clips too), so that it never lands on one.
fn free_bar(mixer: &Mixer, strip: usize) -> u64 {
    let arrangement = crate::playlist::Arrangement::of(mixer);
    let Some(row) = arrangement.rows.iter().position(|&index| index == strip) else {
        return 0;
    };
    let end = arrangement
        .blocks
        .iter()
        .filter(|block| block.row == row)
        .map(|block| block.start + block.length)
        .max()
        .unwrap_or(0);
    let bar = arrangement.bar_ticks() as u64;
    end.div_ceil(bar) * bar
}

/// Makes a pattern with these steps and notes for a row with none. On a track, the pattern and a clip at the
/// first bar go in one transaction; if the engine cannot place it, the pattern alone is made, on no track, so that
/// the edit is kept, and the answer says why.
pub fn make_pattern(
    mixer: &mut Mixer,
    strip: Option<usize>,
    steps: Vec<u8>,
    notes: Vec<Value>,
) -> Result<(Made, String), Refusal> {
    let id = new_id();
    let count = mixer.project()["patterns"]
        .as_object()
        .map_or(0, serde_json::Map::len);
    let mut edits = vec![
        (
            "pattern.create",
            json!({"patternId": id, "name": format!("Pattern {}", count + 1), "lengthSteps": steps.len()}),
        ),
        ("pattern.setSteps", json!({"patternId": id, "steps": steps})),
    ];
    if !notes.is_empty() {
        edits.push(("note.add", json!({"patternId": id, "notes": notes})));
    }
    let Some(strip) = strip else {
        mixer.edit_together("shell-pattern", &edits)?;
        return Ok((Made::Loose(String::new()), id));
    };
    let track = mixer.strips()[strip].id.clone();
    let mut placed = edits.clone();
    placed.push((
        "clip.place",
        json!({"clipId": new_id(), "trackId": track, "patternId": id, "startTick": free_bar(mixer, strip)}),
    ));
    match mixer.edit_together("shell-pattern", &placed) {
        Ok(()) => Ok((Made::Placed, id)),
        Err(refusal) if refusal.code == ErrorCode::Unsupported => {
            mixer.edit_together("shell-pattern", &edits)?;
            let name = mixer
                .strips()
                .get(strip)
                .map_or(String::new(), |s| s.held.name.clone());
            mixer.tell(format!(
                "Made the pattern, but the engine cannot place patterns yet, so it is not on {name}: {}",
                refusal.message
            ));
            Ok((Made::Loose(refusal.message), id))
        }
        Err(refusal) => Err(refusal),
    }
}

impl Rack {
    /// Lights a step if it is out, puts it out if it is lit. On a row with no pattern, the pattern is made.
    /// Returns the row's key afterwards, which changes when a new pattern ends up on no track.
    pub fn press_step(
        &self,
        mixer: &mut Mixer,
        line: usize,
        step: usize,
    ) -> Result<Option<Key>, Refusal> {
        let Some(row) = self.lines.get(line) else {
            return Ok(None);
        };
        let mut steps = row.steps();
        let Some(velocity) = steps.get_mut(step) else {
            return Ok(None);
        };
        *velocity = if *velocity == 0 { LIT } else { 0 };
        match &row.pattern {
            Some(pattern) => {
                // The whole list goes back, so only if no one changed it since it was read.
                mixer.replace(
                    "pattern.setSteps",
                    json!({"patternId": pattern.id, "steps": steps}),
                )?;
                Ok(self.key(mixer, line))
            }
            None => {
                let (made, id) = make_pattern(mixer, row.strip, steps, Vec::new())?;
                Ok(match made {
                    Made::Loose(_) => Some(Key::Pattern(id)),
                    _ => row
                        .strip
                        .map(|index| Key::Track(mixer.strips()[index].id.clone())),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track_line(rack: &Rack, mixer: &Mixer, name: &str) -> usize {
        rack.lines
            .iter()
            .position(|line| {
                line.strip
                    .is_some_and(|index| mixer.strips()[index].held.name == name)
            })
            .expect("the track has a row")
    }

    #[test]
    fn the_rows_are_the_instrument_and_audio_tracks_in_the_playlists_order_with_no_pattern_yet() {
        let mixer = Mixer::demo_without_clips();
        let rack = Rack::of(&mixer, None);
        let names: Vec<&str> = rack
            .lines
            .iter()
            .map(|line| mixer.strips()[line.strip.unwrap()].held.name.as_str())
            .collect();
        assert_eq!(names[..3], ["Kick", "Clap", "Hat"]);
        assert!(!names.contains(&"Master") && !names.contains(&"Drums"));
        // Nothing is made up: no track has a pattern, so every row is sixteen unlit steps.
        assert!(
            rack.lines
                .iter()
                .all(|line| line.pattern.is_none() && line.steps() == vec![0; 16])
        );
        assert_eq!(rack.loose, rack.lines.len());
    }

    #[test]
    fn a_step_lit_on_a_track_with_no_pattern_makes_one_and_places_it() {
        let mut mixer = Mixer::demo_without_clips();
        let rack = Rack::of(&mixer, None);
        let kick = track_line(&rack, &mixer, "Kick");
        let key = rack.press_step(&mut mixer, kick, 4).unwrap();
        let rack = Rack::of(&mixer, key.as_ref());
        let row = &rack.lines[kick];
        let pattern = row.pattern.as_ref().expect("the press made a pattern");
        assert_eq!(pattern.steps[4], LIT);
        assert_eq!(pattern.steps.iter().filter(|&&v| v > 0).count(), 1);
        assert_eq!(rack.focus, Some(kick));
        // Lit again, it goes out: the same pattern, not a new one.
        rack.press_step(&mut mixer, kick, 4).unwrap();
        let rack = Rack::of(&mixer, key.as_ref());
        assert_eq!(
            rack.lines[kick].pattern.as_ref().unwrap().steps,
            vec![0; 16]
        );
        assert_eq!(mixer.project()["patterns"].as_object().unwrap().len(), 1);
        // One step for undo takes back the step; one more takes back the pattern and its clip together.
        mixer.undo().unwrap();
        assert_eq!(
            Rack::of(&mixer, None).lines[kick]
                .pattern
                .as_ref()
                .unwrap()
                .steps[4],
            LIT
        );
        mixer.undo().unwrap();
        assert!(Rack::of(&mixer, None).lines[kick].pattern.is_none());
    }

    #[test]
    fn a_pattern_on_no_track_has_a_row_of_its_own_and_can_be_edited() {
        let mut mixer = Mixer::demo_without_clips();
        let (_, id) = make_pattern(&mut mixer, None, vec![0; 8], Vec::new()).unwrap();
        let rack = Rack::of(&mixer, Some(&Key::Pattern(id.clone())));
        assert_eq!(rack.lines.len(), rack.loose + 1);
        let loose = rack.loose;
        assert_eq!(rack.focus, Some(loose));
        assert_eq!(rack.lines[loose].strip, None);
        assert!(rack.focus_words(&mixer).ends_with("on no track"));
        rack.press_step(&mut mixer, loose, 7).unwrap();
        let rack = Rack::of(&mixer, Some(&Key::Pattern(id)));
        assert_eq!(rack.lines[loose].pattern.as_ref().unwrap().steps[7], LIT);
    }

    #[test]
    fn a_press_finds_the_step_the_light_and_the_channel_button() {
        let mixer = Mixer::demo_without_clips();
        let rack = Rack::of(&mixer, None);
        let view = View {
            left: 0.0,
            top: 0.0,
            width: 1000.0,
            height: 600.0,
        };
        let middle = HEADER + TOP_PAD + ROW / 2.0;
        assert_eq!(
            rack.spot(view, STEPS_X + 2.0 * STEP_PITCH + 3.0, middle),
            Some(Spot::Step(0, 2))
        );
        // The gap between two steps is on nothing.
        assert_eq!(rack.spot(view, STEPS_X + STEP_W + 2.0, middle), None);
        assert_eq!(
            rack.spot(view, LIGHT_X, middle),
            Some(Spot::Light(rack.lines[0].strip.unwrap()))
        );
        assert_eq!(
            rack.spot(view, NAME_X + 30.0, middle + ROW),
            Some(Spot::Choose(1))
        );
        assert_eq!(
            rack.spot(view, NAME_X + 30.0, view.height - 10.0),
            Some(Spot::Add)
        );
        // Scrolled down by a row, the first row under the header is the second.
        let scrolled = View { top: ROW, ..view };
        assert_eq!(
            rack.spot(scrolled, NAME_X + 30.0, middle),
            Some(Spot::Choose(1))
        );
    }

    #[test]
    fn a_new_pattern_goes_after_whatever_is_on_the_track_already() {
        let mut mixer = Mixer::demo_without_clips();
        let index = mixer
            .strips()
            .iter()
            .position(|s| s.held.name == "Snare")
            .unwrap();
        // Something already on the track at the start (here a pattern on its first bar, placed and then
        // left behind by an empty pattern made elsewhere: what matters is that the start is taken).
        mixer.place(index, 0).unwrap();
        assert_eq!(free_bar(&mixer, index), 3840);
    }

    #[test]
    fn a_track_shows_the_pattern_of_its_earliest_clip() {
        let mut mixer = Mixer::demo_without_clips();
        let index = mixer
            .strips()
            .iter()
            .position(|s| s.held.name == "Clap")
            .unwrap();
        mixer.place(index, 3840).unwrap();
        let rack = Rack::of(&mixer, None);
        let line = track_line(&rack, &mixer, "Clap");
        let pattern = rack.lines[line].pattern.as_ref().unwrap();
        let clip = mixer.project()["clips"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .clone();
        assert_eq!(clip["patternId"], pattern.id.as_str());
        // The playlist's new pattern: empty, since the shell writes no steps of its own.
        assert!(pattern.steps.iter().all(|&v| v == 0));
    }
}
