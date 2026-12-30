//! What the mixer's strips look like, as a list of plain shapes in the mockup's pixels, and what a pointer is on.
//!
//! The shell draws this list and asks it these questions. (In the D06 spike both prototypes did, so that what
//! differed between them was the toolkit and not the drawing.) The measures are those of `design/preview/mixer.html` (the slim strips of its first
//! window), the colours and sizes come from `design/tokens/xyn.tokens.json`, and the keys, lights, fader caps and
//! knob bodies are the rendered sprites in `design/assets/skin`.
//!
//! Three things of the mockup are not in the list, because a list of plain shapes has no word for them: the soft
//! shadow inside a fader's well (three lines stand in for it), the glow around a lit light, and the spacing
//! between letters.

use std::sync::OnceLock;

use serde_json::Value;

use crate::mixer::{Kind, Mixer, Strip, db_text, db_to_fader};

const TOKENS: &str = include_str!("../../../design/tokens/xyn.tokens.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Colour {
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// `#RRGGBB` or `#RRGGBBAA`, as the tokens write a colour.
    pub fn hex(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        let part = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
        match digits.len() {
            6 => Some(Self::rgba(part(0)?, part(2)?, part(4)?, 255)),
            8 => Some(Self::rgba(part(0)?, part(2)?, part(4)?, part(6)?)),
            _ => None,
        }
    }

    /// This colour over black, at a share of its strength.
    pub fn dimmed(self, share: f32) -> Self {
        let part = |value: u8| (f32::from(value) * share).round() as u8;
        Self::rgba(part(self.r), part(self.g), part(self.b), self.a)
    }
}

const fn black(alpha: u8) -> Colour {
    Colour::rgba(0, 0, 0, alpha)
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn holds(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn shifted(&self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    pub fn grown(&self, by: f32) -> Self {
        Self::new(
            self.x - by,
            self.y - by,
            self.w + 2.0 * by,
            self.h + 2.0 * by,
        )
    }
}

/// A sheet of rendered sprites, three sheet pixels to one pixel of the mockup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sheet {
    Lights,
    Keys,
    FaderCap,
    KnobBody,
    /// The transport keys: up, down, playing and recording, 34 px cells holding a 28 px key.
    Buttons,
    /// The mockups' icons (`design/preview/icons.js`): a 16 px cell per icon, a row per colour.
    Icons,
    /// The channel rack's step buttons: off, lit and soft, in the slate group then the bronze one.
    Steps,
}

impl Sheet {
    pub const ALL: [Self; 7] = [
        Self::Lights,
        Self::Keys,
        Self::FaderCap,
        Self::KnobBody,
        Self::Buttons,
        Self::Icons,
        Self::Steps,
    ];

    /// The sheet as the design ships it: a PNG with straight alpha.
    pub fn png(self) -> &'static [u8] {
        match self {
            Self::Lights => include_bytes!("../../../design/assets/skin/leds@3x.png"),
            Self::Keys => include_bytes!("../../../design/assets/skin/strip_keys@3x.png"),
            Self::FaderCap => include_bytes!("../../../design/assets/skin/fader_cap@3x.png"),
            Self::KnobBody => include_bytes!("../../../design/assets/skin/knob_body@3x.png"),
            Self::Buttons => include_bytes!("../../../design/assets/skin/buttons@3x.png"),
            Self::Icons => include_bytes!("../../../design/assets/skin/icons@3x.png"),
            Self::Steps => include_bytes!("../../../design/assets/skin/steps@3x.png"),
        }
    }

    /// How wide one cell of the sheet is, in its own pixels: a sheet of one picture is one cell.
    pub fn cell(self) -> u32 {
        let (wide, high) = self.size();
        match self {
            Self::Lights | Self::Keys => high,
            Self::FaderCap | Self::KnobBody => wide,
            Self::Buttons => 102,
            Self::Icons => 48,
            // steps@3x.json: cells of 20 by 30 at three sheet pixels to one.
            Self::Steps => 60,
        }
    }

    /// Width and height in the sheet's own pixels, read from the PNG's header.
    pub fn size(self) -> (u32, u32) {
        let png = self.png();
        let word = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
        (word(16), word(20))
    }

    /// The sheet's pixels, row by row from the top: four bytes each, red, green, blue and straight alpha.
    pub fn pixels(self) -> Vec<u8> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(self.png()))
            .read_info()
            .expect("a sprite sheet is a PNG");
        let (colour, depth) = reader.output_color_type();
        assert_eq!(
            (colour, depth),
            (png::ColorType::Rgba, png::BitDepth::Eight),
            "a sprite sheet has four bytes a pixel"
        );
        let mut pixels = vec![
            0;
            reader
                .output_buffer_size()
                .expect("a sprite sheet fits in memory")
        ];
        let frame = reader
            .next_frame(&mut pixels)
            .expect("a sprite sheet decodes");
        pixels.truncate(frame.buffer_size());
        pixels
    }

    /// A part of the sheet (`from`, in its own pixels) as pixels of its own, and its width and height.
    pub fn cut(self, from: &Rect) -> (u32, u32, Vec<u8>) {
        self.cut_from(&self.pixels(), from)
    }

    /// As [`Sheet::cut`], from the sheet's pixels decoded once (`Sheet::pixels`), for cutting many cells.
    pub fn cut_from(self, pixels: &[u8], from: &Rect) -> (u32, u32, Vec<u8>) {
        let (sheet_wide, sheet_high) = self.size();
        let (left, top) = (from.x.round() as u32, from.y.round() as u32);
        let wide = (from.w.round() as u32).min(sheet_wide.saturating_sub(left));
        let high = (from.h.round() as u32).min(sheet_high.saturating_sub(top));
        let mut out = Vec::with_capacity((wide * high * 4) as usize);
        for row in top..top + high {
            let start = ((row * sheet_wide + left) * 4) as usize;
            out.extend_from_slice(&pixels[start..start + (wide * 4) as usize]);
        }
        (wide, high, out)
    }
}

const SHEET_SCALE: f32 = 3.0;
const LIGHT_CELL: f32 = 14.0;
const KEY_CELL: f32 = 22.0;

/// A cut of a font. The design names three families; a strip uses five cuts of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Label600,
    Label700,
    Mono400,
    Mono600,
    Ui400,
}

impl Face {
    pub const ALL: [Self; 5] = [
        Self::Label600,
        Self::Label700,
        Self::Mono400,
        Self::Mono600,
        Self::Ui400,
    ];

    /// The family as the font file names it. The repository's 600 cut of the label font names itself with its
    /// weight, because the file is a subset that kept only the older of the two name records.
    pub fn family(self) -> &'static str {
        match self {
            Self::Label600 => "Barlow Semi Condensed SemiBold",
            Self::Label700 => "Barlow Semi Condensed",
            Self::Mono400 | Self::Mono600 => "JetBrains Mono",
            Self::Ui400 => "Inter",
        }
    }

    pub fn weight(self) -> u16 {
        match self {
            Self::Label700 => 700,
            Self::Label600 | Self::Mono600 => 600,
            Self::Mono400 | Self::Ui400 => 400,
        }
    }

    /// The font file. The label cuts are the repository's own (`assets/fonts`, made from the WOFF2 files of
    /// `design/preview/fonts`). The mono and UI cuts are not in the repository: they are read from where the
    /// system keeps them, or from the folders `XYN_SHELL_FONTS` names (separated by `:`).
    pub fn bytes(self) -> Result<Vec<u8>, String> {
        let file = match self {
            Self::Label600 => {
                return Ok(
                    include_bytes!("../../assets/fonts/BarlowSemiCondensed-600.ttf").to_vec(),
                );
            }
            Self::Label700 => {
                return Ok(
                    include_bytes!("../../assets/fonts/BarlowSemiCondensed-700.ttf").to_vec(),
                );
            }
            Self::Mono400 => "JetBrainsMono-Regular.ttf",
            Self::Mono600 => "JetBrainsMono-SemiBold.ttf",
            Self::Ui400 => "Inter-Regular.otf",
        };
        let named = std::env::var("XYN_SHELL_FONTS").unwrap_or_default();
        let folders = named.split(':').filter(|folder| !folder.is_empty()).chain([
            "/usr/share/fonts/truetype/jetbrains-mono",
            "/usr/share/fonts/opentype/inter",
            "/run/current-system/sw/share/X11/fonts",
        ]);
        for folder in folders {
            if let Ok(bytes) = std::fs::read(std::path::Path::new(folder).join(file)) {
                return Ok(bytes);
            }
        }
        Err(format!(
            "{file} is in none of the font folders; name its folder in XYN_SHELL_FONTS"
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// The text begins at the point, and its middle line runs through it.
    Start,
    /// The middle of the text is on the point.
    Middle,
    /// The text ends at the point, and its middle line runs through it.
    End,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A filled rectangle; `radius` rounds its corners.
    Fill {
        rect: Rect,
        radius: f32,
        colour: Colour,
    },
    /// A part of a sprite sheet (`from`, in the sheet's own pixels) drawn into `to`.
    Sprite { sheet: Sheet, from: Rect, to: Rect },
    /// One line of text. With `up` it is turned a quarter to the left, so that it reads from the bottom to the top.
    Text {
        text: String,
        face: Face,
        size: f32,
        colour: Colour,
        at: (f32, f32),
        anchor: Anchor,
        up: bool,
    },
    /// Straight lines from point to point, with round ends and corners.
    Line {
        points: Vec<(f32, f32)>,
        width: f32,
        colour: Colour,
    },
    /// A part of a circle's edge with round ends. Angles are degrees clockwise from the top.
    Arc {
        centre: (f32, f32),
        radius: f32,
        from: f32,
        to: f32,
        width: f32,
        colour: Colour,
    },
    /// A filled circle.
    Disc {
        centre: (f32, f32),
        radius: f32,
        colour: Colour,
    },
    /// A filled triangle.
    Triangle {
        points: [(f32, f32); 3],
        colour: Colour,
    },
}

impl Shape {
    /// The same shape moved by `dx` across and `dy` down: a window drawn where the mockup has it, then put where
    /// it was moved to.
    pub fn shifted(mut self, dx: f32, dy: f32) -> Self {
        let point = |(x, y): &mut (f32, f32)| {
            *x += dx;
            *y += dy;
        };
        match &mut self {
            Self::Fill { rect, .. } | Self::Sprite { to: rect, .. } => *rect = rect.shifted(dx, dy),
            Self::Text { at, .. } => point(at),
            Self::Line { points, .. } => points.iter_mut().for_each(point),
            Self::Arc { centre, .. } | Self::Disc { centre, .. } => point(centre),
            Self::Triangle { points, .. } => points.iter_mut().for_each(point),
        }
        self
    }
}

/// The colours and sizes of the design's tokens that a strip uses.
#[derive(Debug, Clone)]
pub struct Design {
    pub chassis: Colour,
    pub raised: Colour,
    pub hover: Colour,
    pub panel: Colour,
    pub well: Colour,
    pub base: Colour,
    pub control: Colour,
    pub border: Colour,
    pub bevel_light: Colour,
    pub bevel_dark: Colour,
    pub select: Colour,
    pub select_fill: Colour,
    pub ok: Colour,
    pub grid_bar: Colour,
    pub grid_beat: Colour,
    pub grid_sub: Colour,
    pub grid_lane: Colour,
    pub grid_bar_alt: Colour,
    pub text: Colour,
    pub text_secondary: Colour,
    pub text_muted: Colour,
    pub on_accent: Colour,
    pub accent: Colour,
    pub play: Colour,
    pub record: Colour,
    pub info: Colour,
    pub cap: Colour,
    pub meter_low: Colour,
    pub meter_mid: Colour,
    pub meter_high: Colour,
    tracks: Vec<(String, Colour)>,
    pub strip: f32,
    pub band: f32,
    pub number: f32,
    pub key: f32,
    pub dock_gap: f32,
    pub travel: f32,
    pub cap_width: f32,
    pub cap_height: f32,
    pub slot: f32,
    pub bar: f32,
}

fn token<'a>(tokens: &'a Value, path: &str) -> &'a str {
    let mut at = tokens;
    for part in path.split('.') {
        at = &at[part];
    }
    at["$value"]
        .as_str()
        .unwrap_or_else(|| panic!("the design's tokens have no {path}"))
}

impl Design {
    /// The tokens as they were when this was built. Panics if one that a strip needs is gone.
    pub fn get() -> &'static Self {
        static DESIGN: OnceLock<Design> = OnceLock::new();
        DESIGN.get_or_init(Self::load)
    }

    fn load() -> Self {
        let tokens: Value = serde_json::from_str(TOKENS).expect("the design's tokens are JSON");
        let colour = |path: &str| {
            Colour::hex(token(&tokens, path))
                .unwrap_or_else(|| panic!("the token {path} is not a colour"))
        };
        let px = |path: &str| {
            token(&tokens, path)
                .strip_suffix("px")
                .and_then(|number| number.parse::<f32>().ok())
                .unwrap_or_else(|| panic!("the token {path} is not a size in px"))
        };
        let tracks = tokens["color"]["track"]
            .as_object()
            .expect("the design's tokens have track colours")
            .iter()
            .filter_map(|(name, held)| Some((name.clone(), Colour::hex(held["$value"].as_str()?)?)))
            .collect();
        Self {
            chassis: colour("color.bg.chassis"),
            raised: colour("color.bg.raised"),
            hover: colour("color.bg.hover"),
            panel: colour("color.bg.panel"),
            well: colour("color.bg.well"),
            base: colour("color.bg.base"),
            control: colour("color.bg.control"),
            border: colour("color.border.strong"),
            bevel_light: colour("color.bevel.light"),
            bevel_dark: colour("color.bevel.dark"),
            select: colour("color.select.base"),
            select_fill: colour("color.select.fill"),
            ok: colour("color.state.ok"),
            grid_bar: colour("color.grid.bar"),
            grid_beat: colour("color.grid.beat"),
            grid_sub: colour("color.grid.sub"),
            grid_lane: colour("color.grid.lane"),
            grid_bar_alt: colour("color.grid.barAlt"),
            text: colour("color.text.primary"),
            text_secondary: colour("color.text.secondary"),
            text_muted: colour("color.text.muted"),
            on_accent: colour("color.text.onAccent"),
            accent: colour("color.accent.base"),
            play: colour("color.state.play"),
            record: colour("color.state.record"),
            info: colour("color.state.info"),
            cap: colour("color.cap.base"),
            meter_low: colour("color.meter.low"),
            meter_mid: colour("color.meter.mid"),
            meter_high: colour("color.meter.high"),
            tracks,
            strip: px("size.mixerStrip.slim"),
            band: px("size.mixerStrip.band"),
            number: px("size.mixerStrip.number"),
            key: px("size.mixerStrip.key"),
            dock_gap: px("size.mixer.dockGap"),
            travel: px("size.fader.travel"),
            cap_width: px("size.fader.capWidth"),
            cap_height: px("size.fader.capHeight"),
            slot: px("size.fader.slot"),
            bar: px("size.meter.bar"),
        }
    }

    /// A track colour by its name in the tokens, such as `teal`.
    pub fn track(&self, name: &str) -> Colour {
        self.tracks
            .iter()
            .find(|(held, _)| held == name)
            .map_or(self.hover, |&(_, colour)| colour)
    }
}

/// Where the rows of a strip are: top and height of each, as the mockup's column of boxes with 4 px between them.
#[derive(Debug, Clone, Copy)]
struct Rows {
    number: f32,
    cap: f32,
    plate: f32,
    light: f32,
    pan: f32,
    separation: f32,
    keys: f32,
    zone: f32,
    travel: f32,
    value: f32,
    arm: f32,
    receive: f32,
    height: f32,
}

const ROW_GAP: f32 = 4.0;
const CAP_BAND: f32 = 4.0;
const PLATE: f32 = 48.0;
const LIGHT: f32 = 8.0;
const PAN: f32 = 24.0;
const SEPARATION: f32 = 16.0;
const ZONE_PAD: f32 = 15.0;
const VALUE: f32 = 10.0;
const RECEIVE: f32 = 16.0;

impl Rows {
    fn of(design: &Design) -> Self {
        let number = design.band;
        let cap = number + design.number;
        let plate = cap + CAP_BAND + ROW_GAP;
        let light = plate + PLATE + ROW_GAP;
        let pan = light + LIGHT + ROW_GAP;
        let separation = pan + PAN + ROW_GAP;
        let keys = separation + SEPARATION + ROW_GAP;
        let zone = keys + design.key + ROW_GAP;
        let travel = zone + ZONE_PAD;
        let value = travel + design.travel + ZONE_PAD + ROW_GAP;
        let arm = value + VALUE + ROW_GAP;
        let receive = arm + design.key + ROW_GAP;
        Self {
            number,
            cap,
            plate,
            light,
            pan,
            separation,
            keys,
            zone,
            travel,
            value,
            arm,
            receive,
            height: receive + RECEIVE + ROW_GAP,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    /// The large meter of the selected strip, beside the scale every meter shares.
    Scale,
    /// A strip, by its place in [`Mixer::strips`].
    Strip(usize),
    /// The gap between two docks.
    Gap,
    /// The column that adds a track.
    Add,
}

/// What a pointer is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// The well of a strip's fader. [`Layout::fader_at`] turns the pointer's height into a position.
    Fader(usize),
    Arm(usize),
    /// The light: on is heard, out is muted.
    Light(usize),
    /// The number, colour band or name of a strip.
    Select(usize),
    /// The column that adds a track.
    Add,
    /// A control the design draws and the control API has no call for yet.
    Unwired(usize, Control),
}

/// The strip's controls that the control API cannot change yet (docs/design/08-tracks.md, "What the engine cannot
/// hold yet").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Pan,
    Separation,
    Phase,
    Swap,
    Effects,
}

impl Control {
    /// What the bar says when it is pressed.
    pub fn words(self) -> &'static str {
        match self {
            Self::Pan => "Pan has no engine call yet",
            Self::Separation => "Stereo separation has no engine call yet",
            Self::Phase => "Invert phase has no engine call yet",
            Self::Swap => "Swap left and right has no engine call yet",
            Self::Effects => "The effects key has no engine call yet",
        }
    }
}

/// Where each column of the mixer stands: the master on the left, then buses and tracks, then the returns.
#[derive(Debug, Clone)]
pub struct Layout {
    columns: Vec<(f32, Column)>,
    width: f32,
    rows: Rows,
}

impl Layout {
    pub fn of(mixer: &Mixer) -> Self {
        let design = Design::get();
        let docked = |kinds: &[Kind]| {
            mixer
                .strips()
                .iter()
                .enumerate()
                .filter(|(_, strip)| kinds.contains(&strip.look.kind))
                .map(|(index, _)| Column::Strip(index))
                .collect::<Vec<_>>()
        };
        let mut order = vec![Column::Scale];
        order.extend(docked(&[Kind::Master]));
        order.push(Column::Gap);
        order.extend(docked(&[Kind::Bus, Kind::Instrument, Kind::Audio]));
        order.push(Column::Add);
        order.push(Column::Gap);
        order.extend(docked(&[Kind::Return]));
        let mut x = 0.0;
        let mut columns = Vec::with_capacity(order.len());
        for column in order {
            columns.push((x, column));
            x += if column == Column::Gap {
                design.dock_gap
            } else {
                design.strip
            };
        }
        Self {
            columns,
            width: x,
            rows: Rows::of(design),
        }
    }

    pub fn size(&self) -> (f32, f32) {
        (self.width, self.rows.height)
    }

    pub fn columns(&self) -> &[(f32, Column)] {
        &self.columns
    }

    /// What is under a point, if it is something a press does something to.
    pub fn hit(&self, mixer: &Mixer, x: f32, y: f32) -> Option<Hit> {
        let design = Design::get();
        let adds = self.columns.iter().any(|&(left, column)| {
            column == Column::Add
                && Rect::new(left + 6.0, self.rows.light + 28.0, 24.0, 24.0).holds(x, y)
        });
        if adds {
            return Some(Hit::Add);
        }
        let (left, index) = self
            .columns
            .iter()
            .rev()
            .find_map(|&(left, column)| match column {
                Column::Strip(index) if x >= left && x < left + design.strip => Some((left, index)),
                _ => None,
            })?;
        let rows = &self.rows;
        // The fader's lane: its cap and the slot under it, and not the two meters beside them.
        let zone = Rect::new(
            left + 2.0,
            rows.zone,
            design.cap_width + 2.0,
            design.travel + 2.0 * ZONE_PAD,
        );
        let arm = Rect::new(left + 2.0, rows.arm, design.key, design.key);
        let records = matches!(
            mixer.strips()[index].look.kind,
            Kind::Instrument | Kind::Audio
        );
        let key = |dx: f32, top: f32| Rect::new(left + dx, top, design.key, design.key);
        let unwired = [
            (Rect::new(left + 6.0, rows.pan, PAN, PAN), Control::Pan),
            (
                Rect::new(left + 10.0, rows.separation, SEPARATION, SEPARATION),
                Control::Separation,
            ),
            (key(2.0, rows.keys), Control::Phase),
            (key(20.0, rows.keys), Control::Swap),
            (key(20.0, rows.arm), Control::Effects),
        ];
        let light = Rect::new(left + 11.0, rows.light - 3.0, LIGHT + 6.0, LIGHT + 6.0);
        if zone.holds(x, y) {
            Some(Hit::Fader(index))
        } else if arm.holds(x, y) && records {
            Some(Hit::Arm(index))
        } else if light.holds(x, y) {
            Some(Hit::Light(index))
        } else if let Some((_, control)) = unwired.iter().find(|(rect, _)| rect.holds(x, y)) {
            Some(Hit::Unwired(index, *control))
        } else if y >= 0.0 && y < rows.light - ROW_GAP {
            Some(Hit::Select(index))
        } else {
            None
        }
    }

    /// The fader position a pointer at this height asks for: 1 at the top of the travel, 0 at its foot.
    pub fn fader_at(&self, y: f32) -> f32 {
        let design = Design::get();
        ((self.rows.travel + design.travel - y) / design.travel).clamp(0.0, 1.0)
    }

    /// Everything but the moving parts of the meters.
    pub fn still(&self, mixer: &Mixer) -> Vec<Shape> {
        let design = Design::get();
        let mut out = Vec::with_capacity(self.columns.len() * 48);
        let chosen = &mixer.strips()[mixer.selected()];
        for &(x, column) in &self.columns {
            let mut pen = Pen {
                out: &mut out,
                design,
                rows: &self.rows,
                x,
            };
            match column {
                Column::Scale => pen.scale(chosen),
                Column::Strip(index) => {
                    let strip = &mixer.strips()[index];
                    pen.strip(strip, index == mixer.selected(), receives(strip, chosen));
                }
                Column::Gap => pen.gap(),
                Column::Add => pen.add(),
            }
        }
        out
    }

    /// Without a live feed the wells are empty except in the
    /// demo. With a clock (seconds) the levels move around the demo's; without one they are the demo's own.
    pub fn meters(&self, mixer: &Mixer, clock: Option<f32>) -> Vec<Shape> {
        self.meter_shapes(mixer, clock, |_| None)
    }

    pub fn meter_shapes(
        &self,
        mixer: &Mixer,
        clock: Option<f32>,
        live: impl Fn(&str) -> Option<f32>,
    ) -> Vec<Shape> {
        let design = Design::get();
        let mut out = Vec::with_capacity(self.columns.len() * 8);
        let level = |index: usize| {
            let strip = &mixer.strips()[index];
            if let Some(peak) = live(&strip.id) {
                return (peak, true);
            }
            let level = strip.look.level;
            (
                clock.map_or(level, |clock| {
                    let swing = (clock * (1.7 + 0.13 * index as f32) + index as f32)
                        .sin()
                        .abs();
                    level * (0.55 + 0.45 * swing)
                }),
                false,
            )
        };
        for &(x, column) in &self.columns {
            let mut pen = Pen {
                out: &mut out,
                design,
                rows: &self.rows,
                x,
            };
            match column {
                Column::Scale => pen.levels(19.0, 6.0, 7.0, level(mixer.selected())),
                Column::Strip(index) => pen.levels(24.0, design.bar, 5.0, level(index)),
                Column::Gap | Column::Add => {}
            }
        }
        out
    }
}

/// Whether a strip shows a receive key while `chosen` is selected, and whether the key is lit: it is lit on the
/// strip the selected track plays into or sends to, as the session reports its routes and sends. (The mockup also
/// draws a send's level beside the key. The shell leaves that knob out.)
fn receives(strip: &Strip, chosen: &Strip) -> Option<bool> {
    let takes = matches!(strip.look.kind, Kind::Bus | Kind::Return | Kind::Master);
    if !takes || strip.id == chosen.id || chosen.look.kind == Kind::Master {
        return None;
    }
    Some(
        chosen.held.output.as_deref() == Some(strip.id.as_str())
            || chosen.held.sends.iter().any(|send| send.target == strip.id),
    )
}

struct Pen<'a> {
    out: &'a mut Vec<Shape>,
    design: &'a Design,
    rows: &'a Rows,
    x: f32,
}

impl Pen<'_> {
    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, colour: Colour) {
        if w > 0.0 && h > 0.0 {
            self.out.push(Shape::Fill {
                rect: Rect::new(self.x + x, y, w, h),
                radius,
                colour,
            });
        }
    }

    fn text(&mut self, text: &str, face: Face, size: f32, colour: Colour, x: f32, y: f32) {
        self.out.push(Shape::Text {
            text: text.to_owned(),
            face,
            size,
            colour,
            at: (self.x + x, y),
            anchor: Anchor::Middle,
            up: false,
        });
    }

    /// A name on its plate: it reads upwards and ends at the top of the plate.
    fn plate(&mut self, text: &str, colour: Colour) {
        self.out.push(Shape::Text {
            text: text.to_owned(),
            face: Face::Label600,
            size: 12.0,
            colour,
            at: (self.x + 18.0, self.rows.plate),
            anchor: Anchor::End,
            up: true,
        });
    }

    fn sprite(&mut self, sheet: Sheet, cell: f32, side: f32, to: Rect) {
        self.out.push(Shape::Sprite {
            sheet,
            from: Rect::new(
                cell * side * SHEET_SCALE,
                0.0,
                side * SHEET_SCALE,
                side * SHEET_SCALE,
            ),
            to: Rect::new(self.x + to.x, to.y, to.w, to.h),
        });
    }

    /// A small rendered key: `cell` is up (0), down (1), on (2), armed (3) or off (4).
    fn key(&mut self, x: f32, y: f32, cell: f32) {
        let key = Rect::new(x, y, self.design.key, self.design.key);
        self.sprite(
            Sheet::Keys,
            cell,
            KEY_CELL,
            key.grown((KEY_CELL - self.design.key) / 2.0),
        );
    }

    /// A mark of the mockup's icon set: points in its 16 by 16 box, drawn `size` wide with its corner at (x, y).
    fn mark(&mut self, x: f32, y: f32, size: f32, lines: &[&[(f32, f32)]], colour: Colour) {
        let scale = size / 16.0;
        let left = self.x + x;
        for line in lines {
            self.out.push(Shape::Line {
                points: line
                    .iter()
                    .map(|&(px, py)| (left + px * scale, y + py * scale))
                    .collect(),
                width: 1.5 * scale,
                colour,
            });
        }
    }

    /// The mockup's knob: a track from seven o'clock round to five, an arc from the top to where it points, a
    /// body and a pointer. A knob of 24 has a rendered body. A smaller one is drawn.
    fn knob(&mut self, x: f32, y: f32, size: f32, value: f32, colour: Colour) {
        let design = self.design;
        let half = size / 2.0;
        let centre = (self.x + x + half, y + half);
        let width = (size / 12.0).max(1.5);
        let radius = half - width / 2.0 - 0.5;
        let body = radius - width - if size < 20.0 { 0.5 } else { 1.0 };
        let angle = -135.0 + 270.0 * value;
        let rendered = size >= 24.0;
        self.out.push(Shape::Arc {
            centre,
            radius,
            from: -135.0,
            to: 135.0,
            width,
            colour: design.well,
        });
        if angle.abs() >= 0.5 {
            self.out.push(Shape::Arc {
                centre,
                radius,
                from: angle.min(0.0),
                to: angle.max(0.0),
                width,
                colour,
            });
        }
        if rendered {
            let (wide, high) = Sheet::KnobBody.size();
            self.out.push(Shape::Sprite {
                sheet: Sheet::KnobBody,
                from: Rect::new(0.0, 0.0, wide as f32, high as f32),
                to: Rect::new(self.x + x, y, size, size),
            });
        } else {
            self.out.push(Shape::Disc {
                centre,
                radius: body + 0.5,
                colour: design.border,
            });
            self.out.push(Shape::Disc {
                centre,
                radius: body - 0.5,
                colour: design.cap,
            });
        }
        let (sin, cos) = angle.to_radians().sin_cos();
        let at = |reach: f32| (centre.0 + reach * sin, centre.1 - reach * cos);
        let (near, far) = if rendered {
            (size * 0.07, size * 0.23)
        } else {
            (body * 0.3, body - 1.5)
        };
        self.out.push(Shape::Line {
            points: vec![at(near), at(far)],
            width: (size / 16.0).max(1.3),
            colour: design.text,
        });
    }

    /// The frame of a column: its ground, the line on its right, and the band, number and colour at its top.
    fn head(&mut self, ground: Colour, band: Colour, number_ground: Colour, colour: Colour) {
        let (design, rows) = (self.design, *self.rows);
        let inner = design.strip - 1.0;
        self.fill(0.0, 0.0, inner, rows.height, 0.0, ground);
        self.fill(inner, 0.0, 1.0, rows.height, 0.0, design.border);
        self.fill(0.0, 0.0, inner, design.band, 0.0, band);
        self.fill(
            0.0,
            rows.number,
            inner,
            design.number - 1.0,
            0.0,
            number_ground,
        );
        self.fill(0.0, rows.cap - 1.0, inner, 1.0, 0.0, design.border);
        self.fill(0.0, rows.cap, inner, CAP_BAND, 0.0, colour);
    }

    /// The well a fader and its meters sit in.
    fn zone(&mut self) {
        let (design, rows) = (self.design, *self.rows);
        let (wide, high) = (design.strip - 4.0, design.travel + 2.0 * ZONE_PAD);
        self.fill(2.0, rows.zone, wide, high, 3.0, design.border);
        self.fill(
            3.0,
            rows.zone + 1.0,
            wide - 2.0,
            high - 2.0,
            2.0,
            design.panel,
        );
        // The mockup's soft shadow inside the well, as three lines under its top edge.
        for (step, alpha) in [(1.0, 84), (2.0, 43), (3.0, 15)] {
            self.fill(3.0, rows.zone + step, wide - 2.0, 1.0, 0.0, black(alpha));
        }
        self.fill(
            4.0,
            rows.zone + high,
            wide - 4.0,
            1.0,
            0.0,
            design.bevel_light,
        );
    }

    fn meter_wells(&mut self, x: f32, bar: f32, step: f32) {
        let (design, rows) = (self.design, *self.rows);
        for side in [0.0, 1.0] {
            self.fill(
                x + side * step,
                rows.travel,
                bar,
                design.travel,
                1.0,
                design.well,
            );
        }
    }

    /// Both bars show the track maximum for a live feed. Only the demo
    /// simulates a stereo offset and higher peak marks.
    fn levels(&mut self, x: f32, bar: f32, step: f32, (level, live): (f32, bool)) {
        // No level reported: the wells stay empty, with no peak mark.
        if level <= 0.0 {
            return;
        }
        let (design, rows) = (self.design, *self.rows);
        let foot = rows.travel + design.travel;
        let (amber, hot) = (design.travel * 0.8, design.travel * 0.95);
        let bars = if live {
            [(x, level, level), (x + step, level, level)]
        } else {
            [
                (x, level, (level + 0.06).min(1.0)),
                (x + step, level * 0.93, (level + 0.03).min(1.0)),
            ]
        };
        for (x, level, peak) in bars {
            let high = level.clamp(0.0, 1.0) * design.travel;
            self.fill(
                x,
                foot - high.min(amber),
                bar,
                high.min(amber),
                0.0,
                design.meter_low,
            );
            self.fill(
                x,
                foot - high.min(hot),
                bar,
                high.min(hot) - amber,
                0.0,
                design.meter_mid,
            );
            self.fill(x, foot - high, bar, high - hot, 0.0, design.meter_high);
            self.fill(
                x,
                foot - peak * design.travel - 1.0,
                bar,
                1.0,
                0.0,
                design.text,
            );
        }
    }

    fn strip(&mut self, strip: &Strip, selected: bool, receives: Option<bool>) {
        let (design, rows) = (self.design, *self.rows);
        let look = &strip.look;
        let inner = design.strip - 1.0;
        let band = look.group.map_or(design.raised, |name| design.track(name));
        self.head(
            if selected {
                design.hover
            } else {
                design.chassis
            },
            band,
            if selected {
                design.select
            } else {
                design.raised
            },
            design.track(look.colour),
        );
        if selected {
            // The ring of the selected strip, where the head does not cover it.
            let below = rows.cap + CAP_BAND;
            self.fill(0.0, below, 1.0, rows.height - below, 0.0, design.select);
            self.fill(
                inner - 1.0,
                below,
                1.0,
                rows.height - below,
                0.0,
                design.select,
            );
            self.fill(0.0, rows.height - 1.0, inner, 1.0, 0.0, design.select);
        } else {
            let below = rows.cap + CAP_BAND;
            self.fill(
                0.0,
                below,
                1.0,
                rows.height - below,
                0.0,
                design.bevel_light,
            );
        }
        let (face, ink) = if selected {
            (Face::Mono600, design.on_accent)
        } else {
            (Face::Mono400, design.text_secondary)
        };
        self.text(
            &look.number,
            face,
            10.0,
            ink,
            inner / 2.0,
            rows.number + (design.number - 1.0) / 2.0,
        );
        self.plate(
            &strip.held.name,
            if strip.held.muted {
                design.text_muted
            } else {
                design.text
            },
        );
        let light = Rect::new(14.0, rows.light, LIGHT, LIGHT);
        self.sprite(
            Sheet::Lights,
            if strip.held.muted { 0.0 } else { 1.0 },
            LIGHT_CELL,
            light.grown((LIGHT_CELL - LIGHT) / 2.0),
        );
        self.knob(6.0, rows.pan, PAN, look.pan, design.select);
        self.knob(
            10.0,
            rows.separation,
            SEPARATION,
            0.5 + look.separation / 2.0,
            design.info,
        );
        // Phase and swap: a key each, with the mockup's mark on it.
        let on = |lit: bool| {
            if lit {
                (2.0, design.on_accent)
            } else {
                (0.0, design.text_secondary)
            }
        };
        let (cell, ink) = on(look.phase);
        self.key(2.0, rows.keys, cell);
        self.out.push(Shape::Arc {
            centre: (self.x + 9.0, rows.keys + 7.0),
            radius: 2.5,
            from: -180.0,
            to: 180.0,
            width: 1.5 * 10.0 / 16.0,
            colour: ink,
        });
        self.mark(
            4.0,
            rows.keys + 2.0,
            10.0,
            &[&[(3.5, 13.5), (12.5, 2.5)]],
            ink,
        );
        let (cell, ink) = on(look.swapped);
        self.key(20.0, rows.keys, cell);
        self.mark(
            22.0,
            rows.keys + 2.0,
            10.0,
            &[
                &[(2.5, 5.5), (12.5, 5.5)],
                &[(10.0, 3.0), (12.5, 5.5), (10.0, 8.0)],
                &[(13.5, 10.5), (3.5, 10.5)],
                &[(6.0, 8.0), (3.5, 10.5), (6.0, 13.0)],
            ],
            ink,
        );
        // The fader in its well: the slot, the lit part under the cap, the cap, and the wells of the two meters.
        self.zone();
        let slot = 3.0 + (design.cap_width - design.slot) / 2.0;
        let foot = rows.travel + design.travel;
        let at = rows.travel + (1.0 - db_to_fader(strip.held.gain_db)) * design.travel;
        self.fill(
            slot - 1.0,
            rows.travel - 1.0,
            design.slot + 2.0,
            design.travel + 2.0,
            3.0,
            design.border,
        );
        self.fill(
            slot,
            rows.travel,
            design.slot,
            design.travel,
            2.0,
            design.well,
        );
        self.fill(
            slot + 1.0,
            at,
            design.slot - 2.0,
            foot - at,
            0.0,
            design.accent,
        );
        let (wide, high) = Sheet::FaderCap.size();
        let (cap_wide, cap_high) = (wide as f32 / SHEET_SCALE, high as f32 / SHEET_SCALE);
        self.out.push(Shape::Sprite {
            sheet: Sheet::FaderCap,
            from: Rect::new(0.0, 0.0, wide as f32, high as f32),
            to: Rect::new(
                self.x + 3.0 + (design.cap_width - cap_wide) / 2.0,
                at - cap_high / 2.0,
                cap_wide,
                cap_high,
            ),
        });
        // The wells of the meters come after the cap, as in the mockup, where they lie over its shadow.
        self.meter_wells(24.0, design.bar, 5.0);
        self.text(
            &db_text(strip.held.gain_db),
            Face::Mono400,
            9.0,
            design.text_secondary,
            18.0,
            rows.value + VALUE / 2.0,
        );
        // Arm, on the tracks that can record, and the effects key.
        if matches!(look.kind, Kind::Instrument | Kind::Audio) {
            let armed = strip.held.armed;
            self.key(2.0, rows.arm, if armed { 3.0 } else { 0.0 });
            // The mockup's dot is a letter, a little above the middle of the key: measured 6.7 px across.
            self.out.push(Shape::Disc {
                centre: (self.x + 9.0, rows.arm + 6.85),
                radius: 3.35,
                colour: if armed {
                    design.on_accent
                } else {
                    design.record.dimmed(0.6)
                },
            });
        }
        self.key(20.0, rows.arm, if look.effects_held { 4.0 } else { 0.0 });
        let ink = if look.effects_held {
            design.text_muted
        } else {
            design.play
        };
        let middle = rows.arm + design.key / 2.0;
        self.text("FX", Face::Label700, 9.0, ink, 27.0, middle);
        if look.effects_held {
            // Effects that are held off are struck through.
            self.fill(23.0, middle, 8.0, 1.0, 0.0, ink);
        }
        if let Some(lit) = receives {
            self.key(11.0, rows.receive + 1.0, if lit { 2.0 } else { 4.0 });
            let (scale, left) = (8.0 / 16.0, self.x + 14.0);
            let corner = |px: f32, py: f32| (left + px * scale, rows.receive + 4.0 + py * scale);
            self.out.push(Shape::Triangle {
                points: [corner(8.0, 4.0), corner(13.0, 12.0), corner(3.0, 12.0)],
                colour: if lit {
                    design.on_accent
                } else {
                    design.text_muted
                },
            });
        }
    }

    fn scale(&mut self, chosen: &Strip) {
        let (design, rows) = (self.design, *self.rows);
        let inner = design.strip - 1.0;
        self.head(
            design.raised,
            design.raised,
            design.raised,
            design.track(chosen.look.colour),
        );
        self.text(
            "dB",
            Face::Mono400,
            10.0,
            design.text_secondary,
            inner / 2.0,
            rows.number + (design.number - 1.0) / 2.0,
        );
        self.plate(
            &format!("{} · {}", chosen.look.number, chosen.held.name),
            design.text_secondary,
        );
        // Where the meter is tapped: a word and a box, above the well.
        self.text(
            "TAP",
            Face::Ui400,
            10.0,
            design.text_secondary,
            18.0,
            rows.keys - 10.0,
        );
        self.fill(3.0, rows.keys, 30.0, design.key, 3.0, design.border);
        self.fill(
            4.0,
            rows.keys + 1.0,
            28.0,
            design.key - 2.0,
            2.0,
            design.well,
        );
        self.text(
            "POST",
            Face::Mono400,
            9.0,
            design.text_secondary,
            18.0,
            rows.keys + design.key / 2.0,
        );
        self.zone();
        for (label, at) in [
            ("0", 1.0),
            ("6", 0.9),
            ("12", 0.8),
            ("24", 0.6),
            ("36", 0.4),
            ("48", 0.2),
        ] {
            let y = rows.travel + (1.0 - at) * design.travel;
            self.out.push(Shape::Text {
                text: label.to_owned(),
                face: Face::Mono400,
                size: 8.0,
                colour: design.text_secondary,
                at: (self.x + 15.0, y),
                anchor: Anchor::End,
                up: false,
            });
            self.fill(16.0, y, 2.0, 1.0, 0.0, design.text_muted);
        }
        self.meter_wells(19.0, 6.0, 7.0);
        // The engine reports no levels yet: with none, the reading is a dash, not a made-up number.
        let level = chosen.look.level;
        let peak = if level <= 0.0 {
            "—".to_owned()
        } else {
            format!("{:.1}", ((level + 0.06).min(1.0) - 1.0) * 60.0)
        };
        self.text(
            &peak,
            Face::Mono400,
            9.0,
            design.text_secondary,
            18.0,
            rows.value + VALUE / 2.0,
        );
        self.text(
            "PEAK",
            Face::Ui400,
            10.0,
            design.text_secondary,
            18.0,
            rows.arm + design.key / 2.0,
        );
    }

    fn gap(&mut self) {
        let (design, rows) = (self.design, *self.rows);
        self.fill(
            0.0,
            0.0,
            design.dock_gap - 1.0,
            rows.height,
            0.0,
            design.base,
        );
        self.fill(
            design.dock_gap - 1.0,
            0.0,
            1.0,
            rows.height,
            0.0,
            design.border,
        );
    }

    fn add(&mut self) {
        let (design, rows) = (self.design, *self.rows);
        self.head(design.raised, design.raised, design.raised, design.raised);
        let top = rows.light + 28.0;
        self.fill(6.0, top, 24.0, 24.0, 3.0, design.border);
        self.fill(7.0, top + 1.0, 22.0, 22.0, 2.0, design.control);
        self.fill(8.0, top + 1.0, 20.0, 1.0, 0.0, design.bevel_light);
        self.fill(8.0, top + 21.0, 20.0, 2.0, 0.0, design.bevel_dark);
        self.mark(
            12.0,
            top + 6.0,
            12.0,
            &[&[(8.0, 3.0), (8.0, 13.0)], &[(3.0, 8.0), (13.0, 8.0)]],
            design.text_secondary,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_columns_stand_where_the_mockups_do() {
        let mixer = Mixer::demo();
        let layout = Layout::of(&mixer);
        // Lefts of the first window's columns in design/preview/mixer.html, measured in Chromium.
        let measured = [
            0.0, 36.0, 72.0, 76.0, 112.0, 148.0, 184.0, 220.0, 256.0, 292.0, 328.0, 364.0, 400.0,
            436.0, 472.0, 508.0, 544.0, 548.0, 584.0,
        ];
        let lefts: Vec<f32> = layout.columns().iter().map(|&(x, _)| x).collect();
        assert_eq!(lefts, measured);
        assert_eq!(layout.size(), (620.0, 362.0));
        assert_eq!(layout.columns()[1].1, Column::Strip(0));
        assert_eq!(layout.columns()[15].1, Column::Add);
    }

    #[test]
    fn a_pointer_lands_on_what_the_service_can_change_and_on_nothing_else() {
        let mixer = Mixer::demo();
        let layout = Layout::of(&mixer);
        // Strip 2 is Kick, the third strip's column, at 112.
        assert_eq!(layout.hit(&mixer, 112.0 + 12.0, 230.0), Some(Hit::Fader(2)));
        assert_eq!(layout.hit(&mixer, 112.0 + 21.5, 230.0), Some(Hit::Fader(2)));
        // The two meters beside the fader are not the fader.
        assert_eq!(layout.hit(&mixer, 112.0 + 25.0, 231.0), None);
        assert_eq!(layout.hit(&mixer, 112.0 + 31.0, 231.0), None);
        assert_eq!(layout.hit(&mixer, 112.0 + 9.0, 331.0), Some(Hit::Arm(2)));
        assert_eq!(layout.hit(&mixer, 112.0 + 18.0, 40.0), Some(Hit::Select(2)));
        // The master has no arm key. The light mutes; the knobs and the other keys have no engine call yet.
        assert_eq!(layout.hit(&mixer, 36.0 + 9.0, 331.0), None);
        assert_eq!(layout.hit(&mixer, 112.0 + 18.0, 82.0), Some(Hit::Light(2)));
        assert_eq!(
            layout.hit(&mixer, 112.0 + 18.0, 100.0),
            Some(Hit::Unwired(2, Control::Pan))
        );
        assert_eq!(
            layout.hit(&mixer, 112.0 + 27.0, 331.0),
            Some(Hit::Unwired(2, Control::Effects))
        );
        // The scale and a gap are no strip; the add column's key adds a track, and the rest of it nothing.
        assert_eq!(layout.hit(&mixer, 18.0, 230.0), None);
        assert_eq!(layout.hit(&mixer, 74.0, 230.0), None);
        assert_eq!(layout.hit(&mixer, 508.0 + 18.0, 230.0), None);
        assert_eq!(layout.hit(&mixer, 508.0 + 18.0, 120.0), Some(Hit::Add));
        assert_eq!(layout.hit(&mixer, 700.0, 230.0), None);
        // The travel is 120 px from 171: the top is all the way up, and 0 dB is three quarters up.
        assert_eq!(layout.fader_at(171.0), 1.0);
        assert_eq!(layout.fader_at(201.0), 0.75);
        assert_eq!(layout.fader_at(291.0), 0.0);
        assert_eq!(layout.fader_at(500.0), 0.0);
    }

    #[test]
    fn the_colours_and_sizes_are_the_tokens() {
        let design = Design::get();
        assert_eq!(design.chassis, Colour::rgba(0x45, 0x4f, 0x59, 0xff));
        assert_eq!(design.bevel_light, Colour::rgba(0xff, 0xff, 0xff, 0x2b));
        assert_eq!(design.track("teal"), Colour::rgba(0x39, 0xc3, 0xae, 0xff));
        assert_eq!(
            (design.strip, design.travel, design.key),
            (36.0, 120.0, 14.0)
        );
        assert_eq!(Colour::hex("#12"), None);
    }

    #[test]
    fn a_cut_of_a_sheet_is_that_part_of_it() {
        for sheet in Sheet::ALL {
            let (wide, high) = sheet.size();
            assert_eq!(sheet.pixels().len(), (wide * high * 4) as usize);
        }
        // The lights are four cells of 42 sheet pixels: the second is the lit one, and its middle is bright green.
        let (wide, high, lit) = Sheet::Lights.cut(&Rect::new(42.0, 0.0, 42.0, 42.0));
        assert_eq!((wide, high, lit.len()), (42, 42, 42 * 42 * 4));
        let middle = &lit[(21 * 42 + 21) * 4..][..4];
        assert!(
            middle[1] > 200 && middle[1] > middle[0] && middle[3] == 255,
            "{middle:?}"
        );
        let (_, _, dark) = Sheet::Lights.cut(&Rect::new(0.0, 0.0, 42.0, 42.0));
        assert!(dark[(21 * 42 + 21) * 4 + 1] < 120);
        // A cut that reaches over the edge is clipped to the sheet.
        assert_eq!(Sheet::Lights.cut(&Rect::new(150.0, 0.0, 42.0, 42.0)).0, 18);
    }

    #[test]
    fn every_shape_is_inside_the_mixer_and_every_sprite_inside_its_sheet() {
        let mixer = Mixer::demo();
        let layout = Layout::of(&mixer);
        let (wide, high) = layout.size();
        let mut shapes = layout.still(&mixer);
        shapes.extend(layout.meters(&mixer, None));
        shapes.extend(layout.meters(&mixer, Some(3.7)));
        assert!(shapes.len() > 600, "only {} shapes", shapes.len());
        // A fader cap's shadow may reach 5 px over the edge of its strip.
        let inside = |rect: &Rect| {
            rect.x >= -5.0
                && rect.y >= 0.0
                && rect.x + rect.w <= wide + 5.0
                && rect.y + rect.h <= high
        };
        for shape in &shapes {
            match shape {
                Shape::Fill { rect, .. } => assert!(inside(rect), "{shape:?}"),
                Shape::Sprite { sheet, from, to } => {
                    let (sheet_wide, sheet_high) = sheet.size();
                    assert!(inside(to), "{shape:?}");
                    assert!(
                        from.x >= 0.0
                            && from.y >= 0.0
                            && from.x + from.w <= sheet_wide as f32
                            && from.y + from.h <= sheet_high as f32,
                        "{shape:?}"
                    );
                }
                Shape::Text { at, .. } => {
                    assert!(at.0 > 0.0 && at.0 < wide && at.1 > 0.0 && at.1 < high)
                }
                Shape::Line { points, .. } => {
                    assert!(
                        points
                            .iter()
                            .all(|&(x, y)| x > 0.0 && x < wide && y > 0.0 && y < high)
                    );
                }
                Shape::Arc { centre, .. } | Shape::Disc { centre, .. } => {
                    assert!(centre.0 > 0.0 && centre.0 < wide && centre.1 > 0.0 && centre.1 < high);
                }
                Shape::Triangle { points, .. } => {
                    assert!(
                        points
                            .iter()
                            .all(|&(x, y)| x > 0.0 && x < wide && y > 0.0 && y < high)
                    );
                }
            }
        }
    }

    #[test]
    fn a_moved_fader_moves_its_cap_and_nothing_else_of_the_strip() {
        let mut mixer = Mixer::demo();
        let layout = Layout::of(&mixer);
        let before = layout.still(&mixer);
        let drag = mixer.begin_drag();
        mixer
            .set_fader(2, 1.0, Some(drag))
            .expect("the session takes +6 dB");
        let after = layout.still(&mixer);
        assert_eq!(before.len(), after.len());
        let changed: Vec<&Shape> = before
            .iter()
            .zip(&after)
            .filter(|(old, new)| old != new)
            .map(|(_, new)| new)
            .collect();
        // The lit part of the slot, the cap and the level in words.
        assert_eq!(changed.len(), 3, "{changed:?}");
        assert!(
            changed
                .iter()
                .any(|shape| matches!(shape, Shape::Text { text, .. } if text == "+6.0"))
        );
        assert!(changed.iter().any(
            |shape| matches!(shape, Shape::Sprite { sheet: Sheet::FaderCap, to, .. } if to.y == 171.0 - 19.0)
        ));
    }

    #[test]
    fn the_receive_key_is_lit_on_the_strip_the_selected_track_plays_into() {
        let mut mixer = Mixer::demo();
        let lit = |mixer: &Mixer| {
            let chosen = &mixer.strips()[mixer.selected()];
            mixer
                .strips()
                .iter()
                .filter(|strip| receives(strip, chosen) == Some(true))
                .map(|strip| strip.look.number.clone())
                .collect::<Vec<_>>()
        };
        // The demo selects the 808, which plays into the master.
        assert_eq!(lit(&mixer), ["M"]);
        mixer.select(2); // Kick is in the Drums folder.
        assert_eq!(lit(&mixer), ["B1"]);
        mixer.select(10); // Melody plays into the master and sends to the first return.
        assert_eq!(lit(&mixer), ["M", "R1"]);
        mixer.select(0); // With the master selected no strip shows a key.
        assert!(
            mixer
                .strips()
                .iter()
                .all(|strip| receives(strip, &mixer.strips()[0]).is_none())
        );
    }
}
