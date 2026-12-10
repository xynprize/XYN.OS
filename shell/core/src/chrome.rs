//! The window around the playlist and the strips, drawn at the measures of `design/preview/layout.html` (a
//! 1920 by 1080 page): the menu and transport rows, the browser, the playlist window's title bar and pattern picker,
//! the mixer window's frame and track panel, and the status bar. The rendered sprite sheets give the transport keys,
//! the knobs and the icons.
//!
//! Every word and number comes from the session. What it cannot report yet (the processor load, the levels, the
//! sound library, the macro knobs) is drawn empty, never with a sample value.

use crate::hint::Button;
use crate::library;
use crate::mixer::{Kind, Mixer, db_to_fader};
use crate::paint::{Anchor, Colour, Design, Face, Rect, Shape, Sheet};
use crate::playlist::{Arrangement, fit};
use crate::windows::{self, Window, Windows};

/// The page the mockup is drawn on.
pub const WIDTH: f32 = 1920.0;
pub const HEIGHT: f32 = 1080.0;

/// Where the playlist's canvas goes: the corner of its track headers, under its window's title bar, beside the
/// picker, down to the window's foot.
pub const PLAYLIST: Rect = Rect::new(377.0, 97.0, 1538.0, 956.0);
/// The mixer's floating window, its title bar, and the strips' place in it.
pub const MIXER: Rect = Rect::new(1088.0, 662.0, 818.0, 392.0);
pub const STRIPS: Rect = Rect::new(1089.0, 691.0, 620.0, 362.0);
/// The selected track's panel, right of the strips.
pub const PANEL: Rect = Rect::new(1709.0, 691.0, 196.0, 362.0);
/// The hint line's sunk display in the menu row.
pub const HINT: Rect = Rect::new(438.1, 2.5, 433.3, 18.0);

/// What a press on the frame does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Play,
    Stop,
    Record,
    RestartEngine,
    /// Opens a window, brings it forward, or closes it, as its F key does.
    Show(Window),
    /// Shows or hides the browser.
    Browser,
    /// A part with no engine call or no window behind it yet: the bar says so.
    Tell(&'static str),
    /// Opens the Settings window on its Audio tab.
    Settings,
    /// FL Studio's PAT: loops the picker's pattern.
    Pattern,
    /// FL Studio's SONG: plays the playlist.
    Song,
}

/// What the frame shows that changes with the session, read by the shell.
#[derive(Debug, Clone)]
pub struct Facts<'a> {
    pub mixer: &'a Mixer,
    pub arrangement: &'a Arrangement,
    pub playing: bool,
    pub recording: bool,
    pub bpm: f64,
    /// Which windows are open, and where.
    pub windows: &'a Windows,
}

/// One open window's frame: `back` under its content (the frame and title bar, and for the playlist its picker,
/// for the mixer its panel), `front` over it (the title bar's buttons and the resize corner), and its presses and
/// hints. Everything is where the window is now.
#[derive(Debug, Default)]
pub struct Frame {
    pub window: Option<Window>,
    pub rect: Rect,
    pub back: Vec<Shape>,
    pub front: Vec<Shape>,
    pub spots: Vec<(Rect, Press)>,
    pub hints: Vec<(Rect, Button)>,
}

/// The frame as shapes: `under` everything (the toolbar, the browser, the status bar), each open window's frame
/// back to front, and the places a press does something.
#[derive(Debug, Default)]
pub struct Chrome {
    pub under: Vec<Shape>,
    pub windows: Vec<Frame>,
    pub spots: Vec<(Rect, Press)>,
    /// The places the hint line names, as the top bars' keys and displays.
    pub hints: Vec<(Rect, Button)>,
}

impl Chrome {
    /// What a press at a point does: the front-most window there keeps it, even where it has nothing to press.
    pub fn press(&self, x: f32, y: f32) -> Option<Press> {
        let spots = match self.windows.iter().rev().find(|w| w.rect.holds(x, y)) {
            Some(window) => &window.spots,
            None => &self.spots,
        };
        spots
            .iter()
            .rev()
            .find(|(rect, _)| rect.holds(x, y))
            .map(|&(_, press)| press)
    }

    /// The key or display of the frame at a point, for the hint line.
    pub fn over(&self, x: f32, y: f32) -> Option<Button> {
        let hints = match self.windows.iter().rev().find(|w| w.rect.holds(x, y)) {
            Some(window) => &window.hints,
            None => &self.hints,
        };
        hints
            .iter()
            .rev()
            .find(|(rect, _)| rect.holds(x, y))
            .map(|&(_, button)| button)
    }

    /// The frame of an open window.
    pub fn frame(&self, window: Window) -> Option<&Frame> {
        self.windows.iter().find(|f| f.window == Some(window))
    }
}

/// Where a window's canvas goes inside it: under the title bar, and for the playlist right of its picker. The
/// channel rack's and the piano roll's canvases are the whole window, since their own bars are their title bars.
pub fn content(window: Window, rect: Rect) -> Rect {
    match window {
        Window::Playlist => Rect::new(rect.x + 133.0, rect.y + 29.0, rect.w - 134.0, rect.h - 30.0),
        Window::ChannelRack => Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0),
        Window::PianoRoll => Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0),
        // The strips; the panel is drawn by the frame.
        Window::Mixer => STRIPS.shifted(rect.x - MIXER.x, rect.y - MIXER.y),
        // They draw their own frames.
        Window::Channel | Window::Settings => rect,
    }
}

/// The icons of `design/assets/skin/icons@3x.json`, in its order.
const ICONS: [&str; 34] = [
    "draw",
    "paint",
    "erase",
    "mute",
    "slip",
    "slice",
    "select",
    "zoom",
    "audition",
    "playlist",
    "pianoroll",
    "rack",
    "mixer",
    "browser",
    "folder",
    "wave",
    "plug",
    "pattern",
    "metro",
    "loop",
    "magnet",
    "plus",
    "play",
    "stop",
    "rec",
    "clock",
    "graph",
    "wait",
    "overdub",
    "menu",
    "panel",
    "up",
    "phase",
    "swap",
];
/// The colour rows of the icon sheet.
const INKS: [&str; 15] = [
    "secondary",
    "muted",
    "primary",
    "accent",
    "onAccent",
    "play",
    "record",
    "amber",
    "green",
    "sky",
    "violet",
    "orange",
    "pink",
    "magenta",
    "teal",
];
/// The playlist's tools, as the mockup lists them.
const TOOLS: [&str; 9] = [
    "draw", "paint", "erase", "mute", "slip", "slice", "select", "zoom", "audition",
];

const NOT_YET: &str = "This part has no engine call yet";

struct Pen {
    out: Vec<Shape>,
    spots: Vec<(Rect, Press)>,
    hints: Vec<(Rect, Button)>,
}

// The mockup places every box by its own measures, so a drawing call takes them all.
#[allow(clippy::too_many_arguments)]
impl Pen {
    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, colour: Colour) {
        if w > 0.0 && h > 0.0 {
            self.out.push(Shape::Fill {
                rect: Rect::new(x, y, w, h),
                radius,
                colour,
            });
        }
    }

    /// A box with a one-pixel edge.
    fn boxed(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, edge: Colour, inside: Colour) {
        self.fill(x, y, w, h, radius, edge);
        self.fill(
            x + 1.0,
            y + 1.0,
            w - 2.0,
            h - 2.0,
            (radius - 1.0).max(0.0),
            inside,
        );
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
        if words.is_empty() {
            return;
        }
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

    /// A word in the mockup's small capitals: the micro size, upper case.
    fn micro(&mut self, words: &str, colour: Colour, at: (f32, f32), anchor: Anchor) {
        self.text(
            &words.to_uppercase(),
            Face::Label600,
            10.0,
            colour,
            at,
            anchor,
        );
    }

    fn icon(&mut self, name: &str, ink: &str, x: f32, y: f32, size: f32) {
        let column = ICONS.iter().position(|&held| held == name).unwrap_or(0) as f32;
        let row = INKS.iter().position(|&held| held == ink).unwrap_or(0) as f32;
        let cell = Sheet::Icons.cell() as f32;
        self.out.push(Shape::Sprite {
            sheet: Sheet::Icons,
            from: Rect::new(column * cell, row * cell, cell, cell),
            to: Rect::new(x, y, size, size),
        });
    }

    /// The small arrow of a list or a folder: pointing down when open, right when shut.
    fn arrow(&mut self, x: f32, y: f32, down: bool, colour: Colour) {
        let points = if down {
            [(x - 3.5, y - 2.0), (x + 3.5, y - 2.0), (x, y + 2.5)]
        } else {
            [(x - 2.0, y - 3.5), (x - 2.0, y + 3.5), (x + 2.5, y)]
        };
        self.out.push(Shape::Triangle { points, colour });
    }

    /// A sunk display (`.well`).
    fn well(&mut self, d: &Design, x: f32, y: f32, w: f32, h: f32) {
        self.fill(x, y + 1.0, w, h, 5.0, d.bevel_light);
        self.boxed(x, y, w, h, 5.0, d.border, d.well);
        self.fill(
            x + 1.0,
            y + 1.0,
            w - 2.0,
            2.0,
            4.0,
            Colour::rgba(0, 0, 0, 90),
        );
    }

    /// A sunk bay that groups controls (`.bay`).
    fn bay(&mut self, d: &Design, x: f32, y: f32, w: f32, h: f32) {
        self.fill(x, y + 1.0, w, h, 6.0, d.bevel_light);
        self.boxed(x, y, w, h, 6.0, d.border, d.chassis);
        self.fill(
            x + 1.0,
            y + 1.0,
            w - 2.0,
            h - 2.0,
            5.0,
            Colour::rgba(0, 0, 0, 51),
        );
        self.fill(
            x + 1.0,
            y + 1.0,
            w - 2.0,
            2.0,
            5.0,
            Colour::rgba(0, 0, 0, 60),
        );
    }

    /// A raised key (`.btn`).
    fn button(&mut self, d: &Design, x: f32, y: f32, w: f32, h: f32) {
        self.boxed(x, y, w, h, 4.0, d.border, d.control);
        self.fill(x + 1.0, y + 1.0, w - 2.0, 1.0, 0.0, d.bevel_light);
        self.fill(x + 1.0, y + h - 3.0, w - 2.0, 2.0, 0.0, d.bevel_dark);
    }

    /// A drop-down (`.dd`): a sunk field with its words and a small arrow at the right.
    fn dropdown(
        &mut self,
        d: &Design,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        words: &str,
        colour: Colour,
    ) {
        self.boxed(x, y, w, h, 4.0, d.border, d.well);
        self.text(
            &fit(words, w - 22.0, 11.0),
            Face::Ui400,
            11.0,
            colour,
            (x + 7.0, y + h / 2.0),
            Anchor::Start,
        );
        self.arrow(x + w - 9.0, y + h / 2.0, true, d.text_muted);
    }

    /// A segment of a segmented switch: lit in the accent, or plain.
    fn segment(
        &mut self,
        d: &Design,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        words: &str,
        on: bool,
        size: f32,
    ) {
        if on {
            self.fill(x, y, w, h, 3.0, d.accent);
            self.fill(x, y, w, 1.0, 0.0, Colour::rgba(255, 255, 255, 102));
            self.fill(x, y + h - 2.0, w, 2.0, 0.0, Colour::rgba(0, 0, 0, 51));
        }
        self.text(
            words,
            Face::Label700,
            size,
            if on { d.on_accent } else { d.text_muted },
            (x + w / 2.0, y + h / 2.0),
            Anchor::Middle,
        );
    }

    /// A tool cell (`.tool`): its icon, lit in the accent when the view it opens is shown, filled when chosen.
    fn tool(
        &mut self,
        d: &Design,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        icon: &str,
        lit: bool,
        on: bool,
    ) {
        if on {
            self.fill(x, y, w, h, 3.0, d.accent);
            self.fill(x, y, w, 1.0, 0.0, Colour::rgba(255, 255, 255, 102));
        }
        let ink = if on {
            "onAccent"
        } else if lit {
            "accent"
        } else {
            "secondary"
        };
        self.icon(icon, ink, x + (w - 16.0) / 2.0, y + (h - 16.0) / 2.0, 16.0);
    }

    /// A row of tool cells in a sunk tray (`.tools`).
    fn tray(&mut self, d: &Design, x: f32, y: f32, w: f32, h: f32) {
        self.boxed(x, y, w, h, 5.0, d.border, d.well);
    }

    /// The mockup's knob of 24: its track, an arc to its value when the session holds one, the rendered body, and
    /// its pointer. With no value, no arc and no pointer.
    fn knob(&mut self, d: &Design, x: f32, y: f32, value: Option<f32>) {
        let size = 24.0;
        let centre = (x + 12.0, y + 12.0);
        let width = 2.0;
        let radius = 12.0 - width / 2.0 - 0.5;
        self.out.push(Shape::Arc {
            centre,
            radius,
            from: -135.0,
            to: 135.0,
            width,
            colour: d.well,
        });
        if let Some(value) = value {
            let angle = -135.0 + 270.0 * value.clamp(0.0, 1.0);
            if angle > -134.5 {
                self.out.push(Shape::Arc {
                    centre,
                    radius,
                    from: -135.0,
                    to: angle,
                    width,
                    colour: d.accent,
                });
            }
        }
        let (wide, high) = Sheet::KnobBody.size();
        self.out.push(Shape::Sprite {
            sheet: Sheet::KnobBody,
            from: Rect::new(0.0, 0.0, wide as f32, high as f32),
            to: Rect::new(x, y, size, size),
        });
        if let Some(value) = value {
            let angle = (-135.0 + 270.0 * value.clamp(0.0, 1.0)).to_radians();
            let (sin, cos) = angle.sin_cos();
            let at = |reach: f32| (centre.0 + reach * sin, centre.1 - reach * cos);
            self.out.push(Shape::Line {
                points: vec![at(size * 0.07), at(size * 0.23)],
                width: 1.5,
                colour: d.text,
            });
        }
    }

    /// A transport key from the rendered sheet (28 px in a 34 px cell): 0 up, 1 down, 2 playing, 3 recording.
    fn key(&mut self, x: f32, y: f32, state: u32) {
        let cell = Sheet::Buttons.cell() as f32;
        self.out.push(Shape::Sprite {
            sheet: Sheet::Buttons,
            from: Rect::new(state as f32 * cell, 0.0, cell, cell),
            to: Rect::new(x - 3.0, y - 3.0, 34.0, 34.0),
        });
    }

    /// A window frame and its 28 px title bar (`.win`, `.bar`).
    fn window(&mut self, d: &Design, frame: Rect) {
        self.boxed(frame.x, frame.y, frame.w, frame.h, 6.0, d.border, d.panel);
        self.fill(
            frame.x + 1.0,
            frame.y + 1.0,
            frame.w - 2.0,
            27.0,
            5.0,
            d.raised,
        );
        self.fill(
            frame.x + 1.0,
            frame.y + 1.0,
            frame.w - 2.0,
            1.0,
            0.0,
            d.bevel_light,
        );
        self.fill(
            frame.x + 1.0,
            frame.y + 28.0,
            frame.w - 2.0,
            1.0,
            0.0,
            d.border,
        );
    }

    fn spot(&mut self, x: f32, y: f32, w: f32, h: f32, press: Press) {
        self.spots.push((Rect::new(x, y, w, h), press));
    }

    fn hint(&mut self, x: f32, y: f32, w: f32, h: f32, button: Button) {
        self.hints.push((Rect::new(x, y, w, h), button));
    }
}

/// The session's patterns, audio files and automation lanes, each with the colour of a track that plays it.
struct Sources {
    /// The pattern a press on an empty bar places (`Mixer::brush`).
    brush: Option<(String, Colour)>,
    patterns: Vec<(String, Colour)>,
    audio: Vec<(String, Colour)>,
    automation: Vec<(String, Colour)>,
}

fn sources(mixer: &Mixer, d: &Design) -> Sources {
    let project = mixer.project();
    let colour_of = |track: Option<&str>| {
        track
            .and_then(|id| mixer.strip_of(id))
            .map_or(d.accent, |strip| d.track(strip.look.colour))
    };
    let used_by = |list: &str, key: &str, id: &str| {
        project[list].as_object().and_then(|clips| {
            clips
                .values()
                .find(|clip| clip[key].as_str() == Some(id))
                .and_then(|clip| clip["trackId"].as_str())
        })
    };
    // In the order the playlist first plays them, then by name: the song reads from its first pattern on.
    let patterns: Vec<(String, Colour)> = mixer
        .pattern_order()
        .into_iter()
        .map(|id| {
            (
                project["patterns"][&id]["name"]
                    .as_str()
                    .unwrap_or(&id)
                    .to_owned(),
                colour_of(used_by("clips", "patternId", &id)),
            )
        })
        .collect();
    let mut audio: Vec<(String, Colour)> = project["assets"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(sha, asset)| {
            let name = asset["path"]
                .as_str()
                .and_then(|path| path.rsplit('/').next())
                .unwrap_or("Audio");
            (
                name.to_owned(),
                colour_of(used_by("audioClips", "assetSha256", sha)),
            )
        })
        .collect();
    audio.sort_by(|a, b| a.0.cmp(&b.0));
    let automation = project["automationLanes"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, lane)| {
            let track = lane["target"]["trackId"].as_str();
            let name = track
                .and_then(|id| mixer.strip_of(id))
                .map_or_else(|| id.clone(), |strip| strip.held.name.clone());
            (name, colour_of(track))
        })
        .collect();
    let brush = mixer.brush().map(|id| {
        (
            project["patterns"][&id]["name"]
                .as_str()
                .unwrap_or(&id)
                .to_owned(),
            colour_of(used_by("clips", "patternId", &id)),
        )
    });
    Sources {
        brush,
        patterns,
        audio,
        automation,
    }
}

/// The frame for the session as it stands.
pub fn chrome(facts: &Facts) -> Chrome {
    let d = Design::get();
    let mut pen = Pen {
        out: Vec::with_capacity(512),
        spots: Vec::new(),
        hints: Vec::new(),
    };
    let held = sources(facts.mixer, d);
    let workspace = facts.windows.workspace();
    pen.fill(
        workspace.x,
        workspace.y,
        workspace.w,
        workspace.h,
        0.0,
        d.chassis,
    );
    top(&mut pen, d, facts, &held);
    if facts.windows.browser {
        browser(&mut pen, d);
    }
    status(&mut pen, d, facts);
    let mut frames = Vec::new();
    for placed in facts.windows.shown() {
        let (window, rect) = (placed.window, placed.rect);
        let home = window.home();
        let mut own = Pen {
            out: Vec::with_capacity(256),
            spots: Vec::new(),
            hints: Vec::new(),
        };
        // Drawn where the mockup has it, at its own size, then moved to where it is.
        let at_home = Rect::new(home.x, home.y, rect.w, rect.h);
        match window {
            Window::Playlist => playlist(&mut own, d, &held, at_home),
            Window::Mixer => mixer(&mut own, d, facts.mixer),
            Window::ChannelRack | Window::PianoRoll => own.boxed(
                at_home.x, at_home.y, at_home.w, at_home.h, 6.0, d.border, d.chassis,
            ),
            // These draw their own frames.
            Window::Channel | Window::Settings => {}
        }
        let back = std::mem::take(&mut own.out);
        if !window.own_frame() {
            buttons(
                &mut own,
                d,
                at_home,
                window,
                facts.windows.is_maximized(window),
            );
        }
        let (dx, dy) = (rect.x - home.x, rect.y - home.y);
        frames.push(Frame {
            window: Some(window),
            rect,
            back: back.into_iter().map(|s| s.shifted(dx, dy)).collect(),
            front: own.out.into_iter().map(|s| s.shifted(dx, dy)).collect(),
            spots: own
                .spots
                .into_iter()
                .map(|(r, p)| (r.shifted(dx, dy), p))
                .collect(),
            hints: own
                .hints
                .into_iter()
                .map(|(r, b)| (r.shifted(dx, dy), b))
                .collect(),
        });
    }
    Chrome {
        under: pen.out,
        windows: frames,
        spots: pen.spots,
        hints: pen.hints,
    }
}

/// A window's title-bar buttons, fill and close, and the marks of its resize corner. FL Studio's windows have the
/// same two at the right of their bars.
fn buttons(pen: &mut Pen, d: &Design, frame: Rect, window: Window, filled: bool) {
    let title = window.title();
    let right = frame.x + frame.w - 4.0;
    let size = windows::BUTTON;
    let y = frame.y + (title - size) / 2.0;
    let ink = d.text_secondary;
    // Fill: a box, or two overlapped while the window fills the workspace.
    let x = right - 2.0 * size;
    pen.out.push(Shape::Line {
        points: vec![
            (x + 6.0, y + 6.0),
            (x + 14.0, y + 6.0),
            (x + 14.0, y + 14.0),
            (x + 6.0, y + 14.0),
            (x + 6.0, y + 6.0),
        ],
        width: 1.2,
        colour: ink,
    });
    if filled {
        pen.out.push(Shape::Line {
            points: vec![
                (x + 8.0, y + 4.0),
                (x + 16.0, y + 4.0),
                (x + 16.0, y + 12.0),
            ],
            width: 1.2,
            colour: ink,
        });
    }
    pen.hint(x, y, size, size, Button::Fill(window));
    // Close: a cross.
    let x = right - size;
    for points in [
        [(x + 6.0, y + 6.0), (x + 14.0, y + 14.0)],
        [(x + 14.0, y + 6.0), (x + 6.0, y + 14.0)],
    ] {
        pen.out.push(Shape::Line {
            points: points.to_vec(),
            width: 1.4,
            colour: ink,
        });
    }
    pen.hint(x, y, size, size, Button::Close(window));
    pen.hint(
        frame.x,
        frame.y,
        frame.w - 2.0 * size - 8.0,
        title,
        Button::Title(window),
    );
    if window.resizable() {
        let (cx, cy) = (frame.x + frame.w - 3.0, frame.y + frame.h - 3.0);
        for step in [4.0, 8.0] {
            pen.out.push(Shape::Line {
                points: vec![(cx - step, cy), (cx, cy - step)],
                width: 1.0,
                colour: d.text_muted,
            });
        }
        pen.hint(
            frame.x + frame.w - windows::GRIP,
            frame.y + frame.h - windows::GRIP,
            windows::GRIP,
            windows::GRIP,
            Button::Grip(window),
        );
    }
}

/// The counter's words and where they go: drawn apart, since they change every frame while playing.
pub fn counter(words: &str) -> Shape {
    let d = Design::get();
    Shape::Text {
        text: words.to_owned(),
        face: Face::Mono400,
        size: 21.0,
        colour: d.text,
        at: (692.0, 43.5),
        anchor: Anchor::Start,
        up: false,
    }
}

fn top(pen: &mut Pen, d: &Design, facts: &Facts, held: &Sources) {
    pen.fill(0.0, 0.0, WIDTH, 64.0, 0.0, d.chassis);
    pen.fill(0.0, 63.0, WIDTH, 1.0, 0.0, d.border);
    // The menu row.
    pen.fill(0.0, 0.0, WIDTH, 24.0, 0.0, d.raised);
    pen.fill(0.0, 23.0, WIDTH, 1.0, 0.0, d.border);
    pen.text(
        "XYN",
        Face::Label700,
        14.0,
        d.accent,
        (10.0, 12.0),
        Anchor::Start,
    );
    for (x, w, words) in [
        (58.3, 24.7, "FILE"),
        (97.0, 25.7, "EDIT"),
        (136.6, 22.6, "ADD"),
        (173.2, 57.5, "PATTERNS"),
        (244.7, 28.7, "VIEW"),
        (287.4, 34.0, "AUDIO"),
        (335.4, 35.8, "TOOLS"),
        (385.2, 28.9, "HELP"),
    ] {
        pen.text(
            words,
            Face::Label600,
            12.0,
            d.text_secondary,
            (x, 12.0),
            Anchor::Start,
        );
        // The AUDIO menu holds the audio settings, as FL's Options menu does; the other menus are not built yet.
        if words == "AUDIO" {
            pen.spot(x - 4.0, 0.0, w + 8.0, 23.0, Press::Settings);
            pen.hint(x - 4.0, 0.0, w + 8.0, 23.0, Button::Settings);
        } else {
            pen.spot(
                x - 4.0,
                0.0,
                w + 8.0,
                23.0,
                Press::Tell("The menus are not built yet"),
            );
        }
    }
    // The hint well: what the pointer is over, written by the hover hints.
    pen.boxed(438.1, 2.5, 433.3, 18.0, 3.0, d.border, d.well);
    if facts.mixer.is_demo() {
        pen.text(
            "Demo session",
            Face::Ui400,
            11.0,
            d.text_secondary,
            (1910.0, 12.0),
            Anchor::End,
        );
    }
    // The transport row.
    pen.fill(0.0, 24.0, WIDTH, 1.0, 0.0, d.bevel_light);
    let master = facts
        .mixer
        .strips()
        .iter()
        .find(|strip| strip.look.kind == Kind::Master)
        .map(|strip| db_to_fader(strip.held.gain_db));
    for (x, w, svg, words, value) in [
        (6.0, 39.8, 13.9, "Master", master),
        (49.8, 45.6, 60.6, "Monitor", None),
        (99.4, 29.2, 102.0, "Pitch", None),
        (132.6, 32.8, 137.0, "Swing", None),
        (169.5, 42.6, 178.8, "Macro 1", None),
        (216.1, 44.5, 226.3, "Macro 2", None),
        (264.5, 44.5, 274.8, "Macro 3", None),
    ] {
        pen.knob(d, svg, 24.7, value);
        pen.micro(words, d.text_secondary, (x + w / 2.0, 56.0), Anchor::Middle);
        if value.is_none() {
            pen.spot(
                x,
                24.7,
                w,
                37.6,
                Press::Tell("This knob has no engine call yet"),
            );
        }
    }
    // Pattern or song, as the session reports `playMode`, and the transport keys.
    let pattern_mode = facts.mixer.play_mode().is_some();
    pen.bay(d, 315.1, 26.5, 177.5, 34.0);
    pen.fill(319.1, 30.5, 75.5, 26.0, 4.0, d.well);
    pen.segment(d, 320.1, 31.5, 32.7, 24.0, "PAT", pattern_mode, 11.0);
    pen.segment(d, 352.7, 31.5, 40.8, 24.0, "SONG", !pattern_mode, 11.0);
    pen.spot(320.1, 31.5, 32.7, 24.0, Press::Pattern);
    pen.spot(352.7, 31.5, 40.8, 24.0, Press::Song);
    pen.hint(320.1, 31.5, 32.7, 24.0, Button::Pattern);
    pen.hint(352.7, 31.5, 40.8, 24.0, Button::Song);
    let (playing, recording) = (facts.playing, facts.recording);
    pen.key(398.5, 29.5, if playing { 2 } else { 0 });
    pen.icon(
        "play",
        if playing { "onAccent" } else { "play" },
        404.5,
        35.5,
        16.0,
    );
    pen.key(429.5, 29.5, 0);
    pen.icon("stop", "primary", 435.5, 35.5, 16.0);
    pen.key(460.5, 29.5, if recording { 3 } else { 0 });
    pen.icon(
        "rec",
        if recording { "onAccent" } else { "record" },
        466.5,
        35.5,
        16.0,
    );
    pen.spot(398.5, 29.5, 28.0, 28.0, Press::Play);
    pen.spot(429.5, 29.5, 28.0, 28.0, Press::Stop);
    pen.hint(398.5, 29.5, 28.0, 28.0, Button::Play);
    pen.hint(429.5, 29.5, 28.0, 28.0, Button::Stop);
    pen.hint(498.5, 27.5, 135.7, 32.0, Button::Tempo);
    pen.hint(683.0, 27.5, 140.0, 32.0, Button::Position);
    pen.spot(460.5, 29.5, 28.0, 28.0, Press::Record);
    // Tempo, tap and the counter. The counter's figures are drawn apart (`counter`).
    pen.well(d, 498.5, 27.5, 135.7, 32.0);
    pen.text(
        &format!("{:.3}", facts.bpm),
        Face::Mono400,
        21.0,
        d.text,
        (507.5, 43.5),
        Anchor::Start,
    );
    pen.micro("BPM", d.text_muted, (601.7, 47.0), Anchor::Start);
    pen.button(d, 640.2, 31.5, 36.8, 24.0);
    pen.text(
        "TAP",
        Face::Label600,
        12.0,
        d.text,
        (658.6, 43.0),
        Anchor::Middle,
    );
    pen.spot(
        640.2,
        31.5,
        36.8,
        24.0,
        Press::Tell("Tap tempo has no engine call yet"),
    );
    pen.well(d, 683.0, 27.5, 213.8, 32.0);
    pen.fill(824.0, 34.5, 63.8, 18.0, 4.0, d.raised);
    pen.segment(d, 825.0, 35.5, 35.3, 16.0, "B:S:T", true, 10.0);
    pen.segment(d, 860.3, 35.5, 26.5, 16.0, "M:S", false, 10.0);
    pen.spot(
        860.3,
        35.5,
        26.5,
        16.0,
        Press::Tell("The minutes counter is not built yet"),
    );
    // The pattern the brush paints with, as a press on an empty bar places it.
    pen.well(d, 902.8, 27.5, 136.0, 32.0);
    match &held.brush {
        Some((name, colour)) => {
            pen.fill(911.8, 35.5, 3.0, 16.0, 2.0, *colour);
            pen.text(
                &fit(name, 112.0, 12.0),
                Face::Label600,
                12.0,
                d.text,
                (922.8, 43.5),
                Anchor::Start,
            );
        }
        None => pen.text(
            "No patterns",
            Face::Label600,
            12.0,
            d.text_muted,
            (911.8, 43.5),
            Anchor::Start,
        ),
    }
    pen.arrow(1030.0, 43.5, true, d.text_muted);
    pen.hint(902.8, 27.5, 136.0, 32.0, Button::Picker);
    pen.button(d, 1044.8, 31.5, 24.0, 24.0);
    pen.icon("plus", "primary", 1050.8, 37.5, 12.0);
    pen.spot(
        1044.8,
        31.5,
        24.0,
        24.0,
        Press::Tell("Press an empty bar in a row to make a pattern"),
    );
    // Snap: the shell places patterns on whole bars.
    pen.bay(d, 1074.8, 26.5, 106.0, 34.0);
    pen.icon("magnet", "accent", 1081.8, 35.5, 16.0);
    pen.dropdown(d, 1103.8, 32.5, 70.0, 22.0, "1 bar", d.text);
    pen.spot(
        1103.8,
        32.5,
        70.0,
        22.0,
        Press::Tell("Other snap lengths are not built yet"),
    );
    // The views, lit when shown, and the recording options, which the session cannot hold yet.
    pen.bay(d, 1186.8, 26.5, 134.0, 34.0);
    pen.tray(d, 1190.8, 29.5, 126.0, 28.0);
    let open = |window| facts.windows.is_open(window);
    for (index, (icon, lit, press, button)) in [
        (
            "browser",
            facts.windows.browser,
            Press::Browser,
            Button::Browser,
        ),
        (
            "playlist",
            open(Window::Playlist),
            Press::Show(Window::Playlist),
            Button::Window(Window::Playlist),
        ),
        (
            "pianoroll",
            open(Window::PianoRoll),
            Press::Show(Window::PianoRoll),
            Button::Window(Window::PianoRoll),
        ),
        (
            "rack",
            open(Window::ChannelRack),
            Press::Show(Window::ChannelRack),
            Button::Window(Window::ChannelRack),
        ),
        (
            "mixer",
            open(Window::Mixer),
            Press::Show(Window::Mixer),
            Button::Window(Window::Mixer),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let x = 1191.8 + index as f32 * 25.0;
        pen.tool(d, x, 30.5, 24.0, 26.0, icon, lit, false);
        pen.spot(x, 30.5, 24.0, 26.0, press);
        pen.hint(x, 30.5, 24.0, 26.0, button);
    }
    pen.bay(d, 1326.8, 26.5, 134.0, 34.0);
    pen.tray(d, 1330.8, 29.5, 126.0, 28.0);
    for (index, icon) in ["metro", "clock", "wait", "overdub", "loop"]
        .into_iter()
        .enumerate()
    {
        let x = 1331.8 + index as f32 * 25.0;
        pen.tool(d, x, 30.5, 24.0, 26.0, icon, false, false);
        pen.spot(x, 30.5, 24.0, 26.0, Press::Tell(NOT_YET));
    }
    // The scope and the peak, and the load: empty until the engine reports them.
    pen.well(d, 1482.6, 27.5, 162.0, 32.0);
    pen.fill(1489.6, 43.0, 52.0, 1.0, 0.0, d.raised);
    pen.fill(1549.6, 38.5, 56.0, 4.0, 1.0, d.raised);
    pen.fill(1549.6, 44.5, 56.0, 4.0, 1.0, d.raised);
    pen.text(
        "—",
        Face::Mono400,
        10.0,
        d.text_muted,
        (1637.6, 43.5),
        Anchor::End,
    );
    pen.well(d, 1650.6, 27.5, 263.4, 32.0);
    for (x, words) in [(1659.6, "CPU"), (1770.9, "Mem"), (1853.6, "Xruns")] {
        pen.micro(words, d.text_muted, (x, 43.5), Anchor::Start);
    }
    pen.fill(1689.3, 51.5, 46.0, 1.0, 0.0, d.raised);
    for x in [1742.3, 1803.4, 1897.8] {
        pen.text(
            "—",
            Face::Mono400,
            12.0,
            d.text_muted,
            (x, 43.5),
            Anchor::Start,
        );
    }
}

fn browser(pen: &mut Pen, d: &Design) {
    pen.fill(0.0, 64.0, 240.0, 994.0, 0.0, d.panel);
    pen.fill(239.0, 64.0, 1.0, 994.0, 0.0, d.border);
    // The tabs. All shows the project and the sample folders chosen in Settings; the others are not built yet.
    pen.fill(0.0, 64.0, 239.0, 24.0, 0.0, d.raised);
    pen.fill(0.0, 87.0, 239.0, 1.0, 0.0, d.border);
    for (x, w, words) in [
        (0.0, 29.9, "ALL"),
        (29.9, 44.0, "SEEDS"),
        (73.9, 55.7, "PLUGINS"),
        (129.6, 58.5, "PROJECT"),
        (188.1, 50.9, "RECALL"),
    ] {
        let on = words == "ALL";
        if on {
            pen.fill(x, 85.0, w, 2.0, 0.0, d.accent);
        } else {
            pen.spot(
                x,
                64.0,
                w,
                23.0,
                Press::Tell("Only the All tab of the browser is built yet"),
            );
        }
        pen.text(
            words,
            Face::Label600,
            12.0,
            if on { d.text } else { d.text_muted },
            (x + w / 2.0, 75.5),
            Anchor::Middle,
        );
    }
    pen.boxed(6.0, 93.0, 227.0, 22.0, 4.0, d.border, d.well);
    pen.icon("zoom", "muted", 12.0, 98.0, 12.0);
    pen.text(
        "Search…",
        Face::Ui400,
        11.0,
        d.text_muted,
        (30.0, 104.0),
        Anchor::Start,
    );
    // The tree and the chosen sample's strip are the shell's browser canvas (`tree`, `details`), over this.
    pen.fill(0.0, 970.0, 239.0, 88.0, 0.0, d.raised);
    pen.fill(0.0, 970.0, 239.0, 1.0, 0.0, d.border);
}

/// Where the browser's list is drawn, and the strip at its foot that shows the chosen sample.
pub const TREE: Rect = Rect::new(0.0, 120.0, 239.0, 849.0);
pub const CHOSEN: Rect = Rect::new(0.0, 971.0, 239.0, 87.0);

/// The current project's rows for the browser: its patterns and its audio.
pub fn project_rows(mixer: &Mixer) -> Vec<library::Row> {
    let held = sources(mixer, Design::get());
    let mut rows = Vec::new();
    let mut part = |name: &str,
                    icon: &'static str,
                    ink: &'static str,
                    items: &[(String, Colour)],
                    each: &'static str,
                    each_ink: &'static str| {
        rows.push(library::Row {
            depth: 1,
            name: name.to_owned(),
            kind: library::Kind::Project { icon, ink },
            path: None,
        });
        for (name, _) in items {
            rows.push(library::Row {
                depth: 2,
                name: name.clone(),
                kind: library::Kind::Project {
                    icon: each,
                    ink: each_ink,
                },
                path: None,
            });
        }
    };
    part(
        "Patterns",
        "pattern",
        "sky",
        &held.patterns,
        "pattern",
        "sky",
    );
    part("Audio", "folder", "amber", &held.audio, "wave", "green");
    rows
}

/// The browser's rows in a list `width` by `height`, scrolled down by `scroll`, with the chosen sample and the
/// row under the pointer marked.
pub fn tree(
    rows: &[library::Row],
    chosen: Option<&std::path::Path>,
    hovered: Option<usize>,
    scroll: f32,
    width: f32,
    height: f32,
) -> Vec<Shape> {
    let d = Design::get();
    let mut pen = Pen {
        out: Vec::with_capacity(rows.len().min(64) * 4),
        spots: Vec::new(),
        hints: Vec::new(),
    };
    let first = (scroll / library::ROW).floor().max(0.0) as usize;
    let shown = (height / library::ROW).ceil() as usize + 1;
    for (index, row) in rows.iter().enumerate().skip(first).take(shown) {
        let y = index as f32 * library::ROW - scroll;
        let is_chosen = chosen.is_some_and(|path| row.path.as_deref() == Some(path));
        if is_chosen {
            pen.fill(0.0, y, width, library::ROW, 0.0, d.select_fill);
            pen.fill(0.0, y, 2.0, library::ROW, 0.0, d.accent);
        } else if hovered == Some(index) && !matches!(row.kind, library::Kind::Note) {
            pen.fill(0.0, y, width, library::ROW, 0.0, d.hover);
        }
        let left = 8.0 + f32::from(row.depth) * 14.0;
        let (icon, ink, open, strong) = match &row.kind {
            library::Kind::Section { open } => ("folder", "amber", Some(*open), true),
            library::Kind::Folder { open } => ("folder", "amber", Some(*open), row.depth == 0),
            library::Kind::Sample => ("wave", "green", None, false),
            library::Kind::Project { icon, ink } => (*icon, *ink, None, false),
            library::Kind::Note => ("", "", None, false),
        };
        if let Some(open) = open {
            pen.arrow(left + 4.0, y + 11.0, open, d.text_muted);
        }
        let words_at = if icon.is_empty() {
            left
        } else {
            pen.icon(icon, ink, left + 14.0, y + 4.0, 14.0);
            left + 34.0
        };
        pen.text(
            &fit(&row.name, width - 6.0 - words_at, 12.0),
            if strong { Face::Label600 } else { Face::Ui400 },
            if matches!(row.kind, library::Kind::Note) {
                11.0
            } else {
                12.0
            },
            match row.kind {
                library::Kind::Note => d.text_muted,
                _ if strong || is_chosen => d.text,
                _ => d.text_secondary,
            },
            (words_at, y + 11.0),
            Anchor::Start,
        );
    }
    // The scroll bar, when the list is longer than its place.
    let whole = rows.len() as f32 * library::ROW;
    if whole > height {
        let thumb = (height * height / whole).max(24.0);
        let at = scroll / (whole - height) * (height - thumb);
        pen.fill(width - 5.0, at, 4.0, thumb, 2.0, d.control);
    }
    pen.out
}

/// How far the browser's list can be scrolled down.
pub fn tree_reach(rows: usize, height: f32) -> f32 {
    (rows as f32 * library::ROW - height).max(0.0)
}

/// The strip at the browser's foot: the chosen sample's name, rate, channels and length, and its picture.
pub fn details(
    chosen: Option<&library::Details>,
    problem: Option<&str>,
    name: Option<&str>,
    width: f32,
    height: f32,
) -> Vec<Shape> {
    let d = Design::get();
    let mut pen = Pen {
        out: Vec::new(),
        spots: Vec::new(),
        hints: Vec::new(),
    };
    let Some(name) = name else {
        pen.text(
            "Nothing chosen",
            Face::Ui400,
            11.0,
            d.text_muted,
            (8.0, height / 2.0),
            Anchor::Start,
        );
        return pen.out;
    };
    pen.text(
        &fit(name, width - 16.0, 12.0),
        Face::Label600,
        12.0,
        d.text,
        (8.0, 11.0),
        Anchor::Start,
    );
    let wave = Rect::new(6.0, 22.0, width - 12.0, height - 42.0);
    pen.boxed(wave.x, wave.y, wave.w, wave.h, 3.0, d.border, d.well);
    match (chosen, problem) {
        (Some(details), _) => {
            let middle = wave.y + wave.h / 2.0;
            let half = wave.h / 2.0 - 3.0;
            let step = (wave.w - 4.0) / details.wave.len().max(1) as f32;
            for (column, &(low, high)) in details.wave.iter().enumerate() {
                let top = middle - high.clamp(-1.0, 1.0) * half;
                let bottom = middle - low.clamp(-1.0, 1.0) * half;
                pen.fill(
                    wave.x + 2.0 + column as f32 * step,
                    top,
                    step.max(1.0),
                    (bottom - top).max(1.0),
                    0.0,
                    d.meter_low,
                );
            }
            let channels = match details.channels {
                1 => "mono".to_owned(),
                2 => "stereo".to_owned(),
                n => format!("{n} channels"),
            };
            pen.text(
                &format!(
                    "{:.1} kHz · {channels} · {:.2} s",
                    f64::from(details.rate) / 1000.0,
                    details.seconds
                ),
                Face::Ui400,
                11.0,
                d.text_secondary,
                (8.0, height - 10.0),
                Anchor::Start,
            );
        }
        (None, Some(why)) => pen.text(
            &fit(why, width - 16.0, 11.0),
            Face::Ui400,
            11.0,
            d.record,
            (8.0, height - 10.0),
            Anchor::Start,
        ),
        (None, None) => pen.text(
            "Reading…",
            Face::Ui400,
            11.0,
            d.text_muted,
            (8.0, height - 10.0),
            Anchor::Start,
        ),
    }
    pen.out
}

fn playlist(pen: &mut Pen, d: &Design, held: &Sources, frame: Rect) {
    pen.window(d, frame);
    pen.icon("playlist", "secondary", 251.0, 75.5, 14.0);
    pen.text(
        "Playlist",
        Face::Label600,
        13.0,
        d.text,
        (271.0, 82.5),
        Anchor::Start,
    );
    pen.text(
        "· Arrangement",
        Face::Label600,
        13.0,
        d.text_secondary,
        (318.0, 82.5),
        Anchor::Start,
    );
    // Paint is the only tool the playlist has: a press on an empty bar places a pattern.
    pen.tray(d, 470.8, 70.5, 228.0, 24.0);
    for (index, icon) in TOOLS.iter().enumerate() {
        let x = 472.8 + index as f32 * 25.0;
        pen.tool(d, x, 72.5, 24.0, 20.0, icon, false, *icon == "paint");
        if *icon != "paint" {
            pen.spot(
                x,
                72.5,
                24.0,
                20.0,
                Press::Tell("Only the paint tool is built yet"),
            );
        }
    }
    pen.dropdown(d, 704.8, 72.5, 74.2, 20.0, "Snap: bar", d.text);
    pen.spot(
        704.8,
        72.5,
        74.2,
        20.0,
        Press::Tell("Other snap lengths are not built yet"),
    );
    pen.boxed(797.0, 71.5, 122.5, 22.0, 4.0, d.border, d.well);
    pen.segment(d, 799.0, 73.5, 50.7, 18.0, "INSERTS", true, 10.0);
    pen.segment(d, 849.7, 73.5, 41.8, 18.0, "SENDS", true, 10.0);
    pen.segment(d, 891.6, 73.5, 25.9, 18.0, "I/O", false, 10.0);
    pen.spot(
        797.0,
        71.5,
        122.5,
        22.0,
        Press::Tell("The header columns cannot be hidden yet"),
    );
    pen.dropdown(d, 925.5, 72.5, 84.8, 20.0, "Rows: small", d.text);
    // The picker: the session's patterns, audio files and automation.
    let foot = frame.y + frame.h - 1.0;
    pen.fill(245.0, 97.0, 131.0, foot - 97.0, 0.0, d.panel);
    pen.fill(376.0, 97.0, 1.0, foot - 97.0, 0.0, d.border);
    let mut y = 97.0;
    for (title, icon, list) in [
        ("Patterns", "pattern", &held.patterns),
        ("Audio", "wave", &held.audio),
        ("Automation", "graph", &held.automation),
    ] {
        pen.micro(title, d.text_muted, (251.0, y + 13.0), Anchor::Start);
        y += 24.0;
        for (name, colour) in list.iter() {
            if y + 20.0 > foot {
                break;
            }
            pen.fill(248.0, y, 125.0, 20.0, 3.0, d.raised);
            pen.fill(248.0, y, 125.0, 1.0, 0.0, d.bevel_light);
            pen.fill(248.0, y, 3.0, 20.0, 2.0, *colour);
            pen.icon(icon, "secondary", 257.0, y + 4.0, 12.0);
            pen.text(
                &fit(name, 112.0, 12.0),
                Face::Label600,
                12.0,
                d.text,
                (275.0, y + 10.0),
                Anchor::Start,
            );
            y += 22.0;
        }
        if list.is_empty() {
            pen.text(
                "None yet",
                Face::Ui400,
                11.0,
                d.text_muted,
                (251.0, y + 8.0),
                Anchor::Start,
            );
            y += 20.0;
        }
    }
}

fn status(pen: &mut Pen, d: &Design, facts: &Facts) {
    pen.fill(0.0, 1058.0, WIDTH, 22.0, 0.0, d.raised);
    pen.fill(0.0, 1058.0, WIDTH, 1.0, 0.0, d.border);
    let mixer = facts.mixer;
    let mut x = 10.0;
    if mixer.engine_stopped() {
        pen.out.push(Shape::Disc {
            centre: (x + 3.5, 1069.5),
            radius: 3.5,
            colour: d.record,
        });
        pen.text(
            "Engine stopped",
            Face::Label600,
            11.0,
            d.record,
            (x + 11.0, 1069.5),
            Anchor::Start,
        );
        pen.button(d, 110.0, 1060.0, 96.0, 18.0);
        pen.text(
            "Restart engine",
            Face::Label600,
            11.0,
            d.text,
            (158.0, 1069.0),
            Anchor::Middle,
        );
        pen.spot(110.0, 1060.0, 96.0, 18.0, Press::RestartEngine);
        pen.hint(110.0, 1060.0, 96.0, 18.0, Button::RestartEngine);
        x = 222.0;
    } else {
        let (words, wide) = if mixer.linked() {
            ("Engine running", 109.0)
        } else if mixer.is_demo() {
            ("Demo, no engine", 116.0)
        } else {
            ("Local session, no engine", 168.0)
        };
        pen.out.push(Shape::Disc {
            centre: (x + 3.5, 1069.5),
            radius: 3.5,
            colour: d.ok,
        });
        pen.text(
            words,
            Face::Label600,
            11.0,
            d.ok,
            (x + 11.0, 1069.5),
            Anchor::Start,
        );
        x += wide;
    }
    pen.text(
        &fit(&mixer.status(), 1400.0, 11.0),
        Face::Ui400,
        11.0,
        d.text_secondary,
        (x, 1069.5),
        Anchor::Start,
    );
}

fn mixer(pen: &mut Pen, d: &Design, mixer: &Mixer) {
    let strips = mixer.strips();
    let chosen = &strips[mixer.selected()];
    pen.window(d, MIXER);
    pen.fill(
        MIXER.x + 1.0,
        MIXER.y + 29.0,
        MIXER.w - 2.0,
        MIXER.h - 30.0,
        0.0,
        d.chassis,
    );
    pen.icon("mixer", "secondary", 1095.0, 669.5, 14.0);
    pen.text(
        "Mixer",
        Face::Label600,
        13.0,
        d.text,
        (1115.0, 676.5),
        Anchor::Start,
    );
    let title = format!("· {}", mixer.title());
    pen.text(
        &fit(&title, 140.0, 13.0),
        Face::Label600,
        13.0,
        d.text_secondary,
        (1153.0, 676.5),
        Anchor::Start,
    );
    pen.dropdown(d, 1300.0, 666.5, 45.0, 20.0, "Slim", d.text);
    pen.spot(
        1300.0,
        666.5,
        45.0,
        20.0,
        Press::Tell("The wide strips are not built yet"),
    );
    pen.tray(d, 1351.0, 665.5, 28.0, 22.0);
    pen.tool(d, 1353.0, 667.5, 24.0, 18.0, "panel", true, false);
    pen.text(
        "Light on = unmuted",
        Face::Ui400,
        11.0,
        d.text_secondary,
        (1899.0 - 2.0 * windows::BUTTON - 4.0, 676.5),
        Anchor::End,
    );
    // The selected track's panel (`trackPanel` in design/preview/preview.js): what the session holds of its
    // chain. Its input, EQ, stereo line and latency are left out until the session reports them.
    let (x, w) = (PANEL.x, PANEL.w);
    pen.fill(x, PANEL.y, w, PANEL.h, 0.0, d.panel);
    pen.fill(x - 1.0, PANEL.y, 1.0, PANEL.h, 0.0, d.border);
    let line = Colour::rgba(255, 255, 255, 14);
    let mut y = PANEL.y;
    let colour = d.track(chosen.look.colour);
    pen.fill(x, y, w, 22.0, 0.0, d.raised);
    pen.fill(x, y + 21.0, w, 1.0, 0.0, d.border);
    pen.fill(x + 6.0, y + 5.0, 3.0, 12.0, 2.0, colour);
    pen.text(
        &fit(&chosen.held.name, 110.0, 12.0),
        Face::Label700,
        12.0,
        d.text,
        (x + 15.0, y + 11.0),
        Anchor::Start,
    );
    let which = match chosen.look.kind {
        Kind::Master => "Master".to_owned(),
        Kind::Bus | Kind::Return => format!("Bus {}", chosen.look.number),
        Kind::Instrument | Kind::Audio => format!("Track {}", chosen.look.number),
    };
    pen.micro(
        &which,
        d.text_secondary,
        (x + w - 6.0, y + 11.0),
        Anchor::End,
    );
    y += 22.0;
    let head = |pen: &mut Pen, y: f32, words: &str, light: Option<bool>| {
        pen.fill(x, y, w, 15.0, 0.0, d.base);
        pen.fill(x, y + 14.0, w, 1.0, 0.0, line);
        let mut left = x + 6.0;
        if let Some(on) = light {
            pen.out.push(Shape::Disc {
                centre: (left + 3.0, y + 7.5),
                radius: 3.0,
                colour: if on { d.ok } else { d.well },
            });
            left += 12.0;
        }
        pen.micro(words, d.text_muted, (left, y + 8.0), Anchor::Start);
    };
    let add = |pen: &mut Pen, y: f32, words: &str, why: &'static str| {
        pen.fill(x, y + 21.0, w, 1.0, 0.0, line);
        pen.boxed(x + 6.0, y + 3.0, 16.0, 16.0, 3.0, d.border, d.well);
        pen.text(
            "+",
            Face::Label600,
            11.0,
            d.text_muted,
            (x + 14.0, y + 11.0),
            Anchor::Middle,
        );
        pen.text(
            words,
            Face::Ui400,
            11.0,
            d.text_muted,
            (x + 28.0, y + 11.5),
            Anchor::Start,
        );
        pen.spot(x, y, w, 22.0, Press::Tell(why));
    };
    let held = &chosen.held;
    // The panel is as tall as the strips. A chain longer than it fits shows its first lines and how many more
    // there are, so that the sends and the output stay in sight.
    let sends = !matches!(chosen.look.kind, Kind::Master | Kind::Return);
    let fixed = 22.0 + 15.0 + 22.0 + if sends { 15.0 + 22.0 } else { 0.0 } + 22.0;
    let room = ((PANEL.h - fixed) / 22.0).floor().max(0.0) as usize;
    let fit_rows = |count: usize, room: usize| {
        if count <= room {
            (count, false)
        } else {
            (room.saturating_sub(1), true)
        }
    };
    let wanted_sends = if sends { held.sends.len().min(2) } else { 0 };
    let (inserts_shown, inserts_cut) =
        fit_rows(held.inserts.len(), room.saturating_sub(wanted_sends));
    let left = room.saturating_sub(inserts_shown + usize::from(inserts_cut));
    let (sends_shown, sends_cut) = fit_rows(held.sends.len(), left);
    let more = |pen: &mut Pen, y: f32, count: usize, what: &str| {
        pen.fill(x, y + 21.0, w, 1.0, 0.0, line);
        pen.text(
            &format!("{count} more {what}"),
            Face::Ui400,
            11.0,
            d.text_muted,
            (x + 36.0, y + 11.5),
            Anchor::Start,
        );
    };
    let all_on = held.inserts.iter().any(|insert| !insert.bypassed);
    head(pen, y, "Inserts", Some(all_on));
    y += 15.0;
    for (index, insert) in held.inserts.iter().take(inserts_shown).enumerate() {
        pen.fill(x, y + 21.0, w, 1.0, 0.0, line);
        pen.out.push(Shape::Disc {
            centre: (x + 9.0, y + 11.0),
            radius: 3.0,
            colour: if insert.bypassed { d.well } else { d.ok },
        });
        pen.text(
            &(index + 1).to_string(),
            Face::Mono400,
            9.0,
            d.text_muted,
            (x + 30.0, y + 11.0),
            Anchor::End,
        );
        pen.text(
            &fit(&insert.name, 140.0, 11.0),
            Face::Ui400,
            11.0,
            if insert.bypassed {
                d.text_muted
            } else {
                d.text
            },
            (x + 36.0, y + 11.5),
            Anchor::Start,
        );
        y += 22.0;
    }
    if inserts_cut {
        more(pen, y, held.inserts.len() - inserts_shown, "plug-ins");
        y += 22.0;
    }
    add(
        pen,
        y,
        "Plug-in or preset",
        "Plug-ins are added from the browser, which has no plug-in list yet",
    );
    y += 22.0;
    if sends {
        head(pen, y, "Sends", None);
        y += 15.0;
        for send in held.sends.iter().take(sends_shown) {
            let target = mixer.strip_of(&send.target);
            pen.fill(x, y + 21.0, w, 1.0, 0.0, line);
            pen.fill(
                x + 6.0,
                y + 6.0,
                3.0,
                10.0,
                2.0,
                target.map_or(d.accent, |strip| d.track(strip.look.colour)),
            );
            if let Some(strip) = target {
                pen.text(
                    &strip.look.number,
                    Face::Mono400,
                    9.0,
                    d.text_muted,
                    (x + 30.0, y + 11.0),
                    Anchor::End,
                );
                pen.text(
                    &fit(&strip.held.name, 70.0, 11.0),
                    Face::Ui400,
                    11.0,
                    d.text,
                    (x + 36.0, y + 11.5),
                    Anchor::Start,
                );
            }
            pen.micro(
                if send.post { "post" } else { "pre" },
                d.text_muted,
                (x + 120.0, y + 11.0),
                Anchor::Start,
            );
            pen.text(
                &format!("{:.1}", send.gain_db),
                Face::Mono400,
                10.0,
                d.text_secondary,
                (x + w - 6.0, y + 11.0),
                Anchor::End,
            );
            y += 22.0;
        }
        if sends_cut {
            more(pen, y, held.sends.len() - sends_shown, "sends");
            y += 22.0;
        }
        add(
            pen,
            y,
            "Send",
            "Sends are added by dragging to a bus, which is not built yet",
        );
        y += 22.0;
    }
    if let Some(out) = &held.output {
        pen.fill(x, y, w, 1.0, 0.0, line);
        pen.micro("Out", d.text_muted, (x + 6.0, y + 11.5), Anchor::Start);
        let name = mixer
            .strip_of(out)
            .map_or(out.as_str(), |strip| strip.held.name.as_str());
        pen.dropdown(d, x + 34.0, y + 2.0, w - 40.0, 18.0, name, d.text);
        pen.spot(
            x + 34.0,
            y + 2.0,
            w - 40.0,
            18.0,
            Press::Tell("Changing the output is not built yet"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_session_shows_no_made_up_values() {
        let mixer = Mixer::attach(crate::desk::Desk::new()).expect("a new session opens");
        let arrangement = Arrangement::of(&mixer);
        let chrome = chrome(&Facts {
            mixer: &mixer,
            arrangement: &arrangement,
            playing: false,
            recording: false,
            bpm: 120.0,
            windows: &Windows::new(),
        });
        let words: Vec<&str> = chrome
            .under
            .iter()
            .chain(chrome.windows.iter().flat_map(|w| w.back.iter()))
            .filter_map(|shape| match shape {
                Shape::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        for made_up in [
            "12%", "412 MB", "-3.2", "48 kHz", "Sampler", "64 smp", "808",
        ] {
            assert!(
                !words.iter().any(|w| w.contains(made_up)),
                "{made_up} is drawn: {words:?}"
            );
        }
        assert!(words.contains(&"120.000"));
        assert!(words.contains(&"No patterns"));
        assert_eq!(chrome.press(415.0, 40.0), Some(Press::Play));
    }

    #[test]
    fn a_long_chain_keeps_the_output_in_the_panel() {
        let mut desk = crate::desk::Desk::new();
        let track = crate::mixer::new_id();
        let made = desk.send(
            "track.create",
            serde_json::json!({"trackId": track, "name": "Keys", "kind": "audio"}),
        );
        assert_eq!(made.status, xyn_protocol::Status::Applied);
        for n in 0..14 {
            let added = desk.send(
                "fx.add",
                serde_json::json!({"trackId": track, "instanceId": crate::mixer::new_id(), "pluginId": format!("x:Fx {n}")}),
            );
            assert_eq!(
                added.status,
                xyn_protocol::Status::Applied,
                "{:?}",
                added.error
            );
        }
        let mut mixer = Mixer::attach(desk).expect("the session opens");
        let index = mixer.index_of(&track).expect("the track has a strip");
        mixer.select(index);
        let arrangement = Arrangement::of(&mixer);
        let chrome = chrome(&Facts {
            mixer: &mixer,
            arrangement: &arrangement,
            playing: false,
            recording: false,
            bpm: 120.0,
            windows: &Windows::new(),
        });
        let foot = PANEL.y + PANEL.h;
        let mut said_more = false;
        for shape in &chrome.frame(Window::Mixer).unwrap().back {
            if let Shape::Text { text, at, .. } = shape {
                assert!(at.1 < foot, "{text} is below the panel");
                said_more |= text.contains("more plug-ins");
            }
        }
        assert!(said_more, "the panel says how many plug-ins it leaves out");
        assert!(
            chrome
                .frame(Window::Mixer)
                .unwrap()
                .spots
                .iter()
                .any(|(rect, _)| rect.y + rect.h <= foot && rect.y > PANEL.y + 300.0)
        );
    }
}
