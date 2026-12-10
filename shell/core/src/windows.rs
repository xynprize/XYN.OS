//! The shell's windows inside the one XynOS window, as FL Studio keeps them: the playlist, the channel rack, the
//! piano roll and the mixer each float on the workspace between the toolbar and the status bar, and each can be
//! opened, closed, moved by its title bar, resized from its corner, made to fill the workspace and brought to the
//! front. The browser is docked down the left side and can be shown or hidden.
//!
//! The F keys work as FL Studio's do ([`Windows::toggle`]): a closed window opens in front; an open window behind
//! another comes to the front; the window in front closes. A window opens where it was last left, or where
//! `design/preview/layout.html` draws it the first time.
//!
//! Positions are on the 1920 by 1080 page the shell draws and scales to its window. Nothing here draws: the shell
//! asks [`Windows::frame`] where a window is and [`Windows::hit`] what a press is on. [`Windows::save`] and
//! [`Windows::load`] keep the arrangement between runs (`~/.config/xyn/windows.json`).

use serde::{Deserialize, Serialize};

use crate::paint::Rect;

/// The page the windows are laid out on.
pub const PAGE_W: f32 = 1920.0;
pub const PAGE_H: f32 = 1080.0;
/// The toolbar's foot and the status bar's top: the workspace lies between.
pub const TOOLBAR: f32 = 64.0;
pub const STATUS: f32 = 1058.0;
/// The docked browser's width (`layout.html`).
pub const BROWSER_W: f32 = 244.0;
/// A window's title bar, which it is moved by.
pub const TITLE: f32 = 29.0;
/// The size of the corner a window is resized from.
pub const GRIP: f32 = 14.0;
/// The buttons at the right of a title bar: close, and fill the workspace.
pub const BUTTON: f32 = 20.0;
/// How much of a window's title bar stays on the workspace when it is dragged off an edge.
const KEEP: f32 = 80.0;
/// The width at the right of Settings' title row that holds its keys rather than moving it.
pub const SETTINGS_KEYS: f32 = 200.0;

/// A window of the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Window {
    Playlist,
    ChannelRack,
    PianoRoll,
    Mixer,
    /// A channel's settings (its sampler), opened by a right-click on its rack button.
    Channel,
    /// Settings (F10): audio, MIDI, folders, plug-ins.
    Settings,
}

impl Window {
    pub const ALL: [Self; 6] = [
        Self::Playlist,
        Self::ChannelRack,
        Self::PianoRoll,
        Self::Mixer,
        Self::Channel,
        Self::Settings,
    ];

    /// Its name on its title bar and in the hint line.
    pub fn name(self) -> &'static str {
        match self {
            Self::Playlist => "Playlist",
            Self::ChannelRack => "Channel rack",
            Self::PianoRoll => "Piano roll",
            Self::Mixer => "Mixer",
            Self::Channel => "Channel settings",
            Self::Settings => "Settings",
        }
    }

    /// The keymap's action that shows or hides it (`crates/xyn-input/keymaps`).
    pub fn action(self) -> &'static str {
        match self {
            Self::Playlist => "view:arrange",
            Self::ChannelRack => "view:channel-rack",
            Self::PianoRoll => "view:piano-roll",
            Self::Mixer => "view:mixer",
            Self::Channel => "view:channel",
            Self::Settings => "view:settings",
        }
    }

    /// Where `layout.html` draws it (the piano roll, which that page does not show, at `pianoroll.html`'s size,
    /// over the playlist's grid).
    pub fn home(self) -> Rect {
        match self {
            Self::Playlist => Rect::new(244.0, 68.0, 1672.0, 986.0),
            Self::ChannelRack => Rect::new(516.0, 748.0, 553.0, 306.0),
            Self::PianoRoll => Rect::new(380.0, 140.0, 1424.0, 794.0),
            Self::Mixer => Rect::new(1088.0, 662.0, 818.0, 392.0),
            // Over the playlist's corner, at `channel::WIDTH` by `channel::HEIGHT`.
            Self::Channel => Rect::new(284.0, 84.0, crate::channel::WIDTH, crate::channel::HEIGHT),
            // In the middle of the page under the menu row, at the app's `settings::SIZE`.
            Self::Settings => Rect::new(570.0, 220.0, 780.0, 640.0),
        }
    }

    /// The smallest it may be made: its title bar's controls and some of its content.
    pub fn least(self) -> (f32, f32) {
        match self {
            // Wide enough for its title bar's snap, rows and buttons.
            Self::Playlist => (820.0, 200.0),
            Self::ChannelRack => (400.0, 120.0),
            // Wide enough for its tools, its snap and the two buttons.
            Self::PianoRoll => (620.0, 200.0),
            Self::Mixer | Self::Channel | Self::Settings => {
                let home = self.home();
                (home.w, home.h)
            }
        }
    }

    /// The height of its title bar, which moves it. The channel rack's header and the piano roll's tool bar are their title bars.
    pub fn title(self) -> f32 {
        match self {
            Self::ChannelRack => crate::rack::HEADER,
            Self::PianoRoll => crate::roll::TOOLBAR,
            Self::Channel => crate::channel::TITLE,
            // Its title row: the tab's name, Refresh and Close.
            Self::Settings => 44.0,
            _ => TITLE,
        }
    }

    /// Whether its corner resizes it. The mixer's strips and panel are drawn at fixed sizes, so it only moves.
    pub fn resizable(self) -> bool {
        !matches!(self, Self::Mixer | Self::Channel | Self::Settings)
    }

    /// How much of its title bar stays on the workspace when it is dragged off an edge: enough to take hold of
    /// again. Settings' right end holds its Refresh and Close keys, which do not move it.
    pub fn keep(self) -> f32 {
        match self {
            Self::Settings => KEEP + SETTINGS_KEYS,
            _ => KEEP,
        }
    }

    /// Whether it draws its own frame and close key, and has no fill key: the channel settings and Settings
    /// windows. They are moved by their title bars and brought forward like the others.
    pub fn own_frame(self) -> bool {
        matches!(self, Self::Channel | Self::Settings)
    }

    /// Open when the shell first starts, as `layout.html` draws it.
    fn open_at_first(self) -> bool {
        matches!(self, Self::Playlist | Self::ChannelRack | Self::Mixer)
    }
}

/// Which part of a window a point is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// The title bar, away from its buttons: pressed and dragged, the window moves; pressed twice, it fills the
    /// workspace or goes back.
    Title,
    Close,
    Maximize,
    /// The lower right corner: dragged, the window is resized.
    Grip,
    /// Everything under the title bar: the window's own canvas.
    Body,
}

/// One window's place and state.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub window: Window,
    pub open: bool,
    #[serde(with = "rect")]
    pub rect: Rect,
    /// Where it was before it filled the workspace, while it does.
    #[serde(default, with = "maybe_rect")]
    pub restore: Option<Rect>,
}

/// What a drag on a title bar or a corner is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Drag {
    /// Moving a window: where the press was, and where the window was then.
    Move {
        window: Window,
        from: (f32, f32),
        start: Rect,
    },
    Resize {
        window: Window,
        from: (f32, f32),
        start: Rect,
    },
}

/// The windows, front to back order and the docked browser.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Windows {
    /// Back to front: the last is in front and has the keys.
    order: Vec<Placed>,
    pub browser: bool,
    #[serde(skip)]
    drag: Option<Drag>,
}

impl Default for Windows {
    fn default() -> Self {
        Self::new()
    }
}

impl Windows {
    /// As `layout.html` draws them: the playlist behind, the channel rack and the mixer floating over it, the piano
    /// roll closed and the browser shown.
    pub fn new() -> Self {
        // Back to front: playlist, piano roll (closed), channel rack, mixer.
        let order = [
            Window::Playlist,
            Window::PianoRoll,
            Window::ChannelRack,
            Window::Mixer,
            Window::Channel,
            Window::Settings,
        ]
        .map(|window| Placed {
            window,
            open: window.open_at_first(),
            rect: window.home(),
            restore: None,
        })
        .to_vec();
        Self {
            order,
            browser: true,
            drag: None,
        }
    }

    /// The part of the page windows live on: under the toolbar, over the status bar, right of the browser when it
    /// is shown.
    pub fn workspace(&self) -> Rect {
        let left = if self.browser { BROWSER_W } else { 0.0 };
        Rect::new(left, TOOLBAR, PAGE_W - left, STATUS - TOOLBAR)
    }

    fn placed(&self, window: Window) -> &Placed {
        self.order
            .iter()
            .find(|placed| placed.window == window)
            .expect("every window has a place")
    }

    fn placed_mut(&mut self, window: Window) -> &mut Placed {
        self.order
            .iter_mut()
            .find(|placed| placed.window == window)
            .expect("every window has a place")
    }

    pub fn is_open(&self, window: Window) -> bool {
        self.placed(window).open
    }

    /// Where a window is, whether open or not.
    pub fn frame(&self, window: Window) -> Rect {
        self.placed(window).rect
    }

    pub fn is_maximized(&self, window: Window) -> bool {
        self.placed(window).restore.is_some()
    }

    /// The open windows, back to front: the order to draw them in.
    pub fn shown(&self) -> impl Iterator<Item = &Placed> {
        self.order.iter().filter(|placed| placed.open)
    }

    /// The open window in front, which takes the keys.
    pub fn front(&self) -> Option<Window> {
        self.order
            .iter()
            .rev()
            .find(|placed| placed.open)
            .map(|placed| placed.window)
    }

    /// Brings a window to the front, opening it if it is closed.
    pub fn focus(&mut self, window: Window) {
        let at = self
            .order
            .iter()
            .position(|placed| placed.window == window)
            .expect("every window has a place");
        let mut placed = self.order.remove(at);
        placed.open = true;
        self.order.push(placed);
    }

    pub fn close(&mut self, window: Window) {
        self.placed_mut(window).open = false;
        if self.drag.is_some_and(|drag| drag.window() == window) {
            self.drag = None;
        }
    }

    /// What the F keys do, as in FL Studio: closed, it opens in front; open behind another, it comes to the front;
    /// in front, it closes.
    pub fn toggle(&mut self, window: Window) {
        if self.front() == Some(window) {
            self.close(window);
        } else {
            self.focus(window);
        }
    }

    /// Closes every window (FL Studio's F12).
    pub fn close_all(&mut self) {
        for placed in &mut self.order {
            placed.open = false;
        }
        self.drag = None;
    }

    pub fn toggle_browser(&mut self) {
        self.browser = !self.browser;
        self.fit();
    }

    /// Fills the workspace with a window, or puts it back where it was.
    pub fn toggle_maximize(&mut self, window: Window) {
        if window.own_frame() {
            return;
        }
        let workspace = self.workspace();
        let placed = self.placed_mut(window);
        match placed.restore.take() {
            Some(rect) => placed.rect = rect,
            None => {
                placed.restore = Some(placed.rect);
                if window.resizable() {
                    placed.rect = workspace;
                } else {
                    // The mixer keeps its size, centred.
                    placed.rect.x = workspace.x + (workspace.w - placed.rect.w) / 2.0;
                    placed.rect.y = workspace.y + (workspace.h - placed.rect.h) / 2.0;
                }
            }
        }
        self.fit();
        self.focus(window);
    }

    /// Puts every window back where `layout.html` draws it.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// What a point is on: the front-most open window that holds it, and which part.
    pub fn hit(&self, x: f32, y: f32) -> Option<(Window, Zone)> {
        let placed = self
            .order
            .iter()
            .rev()
            .find(|placed| placed.open && placed.rect.holds(x, y))?;
        let rect = placed.rect;
        let zone = if y < rect.y + placed.window.title() && placed.window.own_frame() {
            Zone::Title
        } else if y < rect.y + placed.window.title() {
            let right = rect.x + rect.w;
            if x >= right - 4.0 - BUTTON {
                Zone::Close
            } else if x >= right - 4.0 - 2.0 * BUTTON {
                Zone::Maximize
            } else {
                Zone::Title
            }
        } else if placed.window.resizable()
            && x >= rect.x + rect.w - GRIP
            && y >= rect.y + rect.h - GRIP
        {
            Zone::Grip
        } else {
            Zone::Body
        };
        Some((placed.window, zone))
    }

    /// The close and fill buttons' boxes on a window's title bar, for drawing.
    pub fn buttons(&self, window: Window) -> (Rect, Rect) {
        let rect = self.frame(window);
        let right = rect.x + rect.w - 4.0;
        let y = rect.y + (window.title() - BUTTON) / 2.0;
        (
            Rect::new(right - BUTTON, y, BUTTON, BUTTON),
            Rect::new(right - 2.0 * BUTTON, y, BUTTON, BUTTON),
        )
    }

    /// A press on a window's title bar or corner: the window comes to the front and a move or a resize starts.
    /// A press in its body only brings it to the front. Returns the window and zone pressed, if any.
    pub fn press(&mut self, x: f32, y: f32) -> Option<(Window, Zone)> {
        let (window, zone) = self.hit(x, y)?;
        self.focus(window);
        let start = self.frame(window);
        self.drag = match zone {
            Zone::Title => Some(Drag::Move {
                window,
                from: (x, y),
                start,
            }),
            Zone::Grip => Some(Drag::Resize {
                window,
                from: (x, y),
                start,
            }),
            _ => None,
        };
        Some((window, zone))
    }

    pub fn dragging(&self) -> Option<Drag> {
        self.drag
    }

    /// The pointer moved while a title bar or corner is held.
    pub fn drag_to(&mut self, x: f32, y: f32) -> bool {
        let Some(drag) = self.drag else {
            return false;
        };
        let workspace = self.workspace();
        match drag {
            Drag::Move {
                window,
                from,
                start,
            } => {
                let placed = self.placed_mut(window);
                // A window dragged out of filling the workspace goes back to its own size.
                if let Some(restore) = placed.restore.take() {
                    placed.rect.w = restore.w;
                    placed.rect.h = restore.h;
                }
                placed.rect.x = start.x + x - from.0;
                placed.rect.y = start.y + y - from.1;
                placed.rect = keep_on(placed.rect, workspace, window.keep());
            }
            Drag::Resize {
                window,
                from,
                start,
            } => {
                let (least_w, least_h) = window.least();
                let placed = self.placed_mut(window);
                placed.restore = None;
                placed.rect.w = (start.w + x - from.0)
                    .max(least_w)
                    .min(workspace.x + workspace.w - start.x);
                placed.rect.h = (start.h + y - from.1)
                    .max(least_h)
                    .min(workspace.y + workspace.h - start.y);
            }
        }
        true
    }

    /// The held title bar or corner was let go. Returns whether a drag ended.
    pub fn release(&mut self) -> bool {
        self.drag.take().is_some()
    }

    /// Keeps every window's title bar on the workspace, as after the browser is shown or the layout read from a
    /// file made on another screen.
    pub fn fit(&mut self) {
        let workspace = self.workspace();
        for placed in &mut self.order {
            if placed.restore.is_some() && placed.window.resizable() {
                placed.rect = workspace;
            }
            placed.rect = keep_on(placed.rect, workspace, placed.window.keep());
        }
    }

    /// The arrangement as JSON, for `~/.config/xyn/windows.json`.
    pub fn save(&self) -> String {
        serde_json::to_string_pretty(self).expect("windows serialize")
    }

    /// An arrangement saved by [`Windows::save`]. A window the file does not name keeps its first place; a file
    /// that does not parse gives the first arrangement.
    pub fn load(text: &str) -> Self {
        let Ok(read) = serde_json::from_str::<Self>(text) else {
            return Self::new();
        };
        let mut windows = Self::new();
        let mut order: Vec<Placed> = Vec::new();
        for placed in read.order {
            if !order.iter().any(|seen| seen.window == placed.window) {
                // What these show is the session's and the person's of the moment: they open when asked.
                let mut placed = placed;
                if placed.window.own_frame() {
                    placed.open = false;
                }
                let (least_w, least_h) = placed.window.least();
                placed.rect.w = placed.rect.w.max(least_w);
                placed.rect.h = placed.rect.h.max(least_h);
                if !placed.window.resizable() {
                    let home = placed.window.home();
                    placed.rect.w = home.w;
                    placed.rect.h = home.h;
                }
                order.push(placed);
            }
        }
        for placed in windows.order.drain(..) {
            if !order.iter().any(|seen| seen.window == placed.window) {
                order.insert(0, placed);
            }
        }
        windows.order = order;
        windows.browser = read.browser;
        windows.fit();
        windows
    }
}

impl Drag {
    pub fn window(self) -> Window {
        match self {
            Self::Move { window, .. } | Self::Resize { window, .. } => window,
        }
    }
}

/// A window moved so that its title bar stays reachable: its top on the workspace, and at least [`KEEP`] pixels of
/// it across.
fn keep_on(mut rect: Rect, workspace: Rect, keep: f32) -> Rect {
    rect.w = rect.w.min(workspace.w);
    rect.h = rect.h.min(workspace.h);
    let (left, right) = (workspace.x, workspace.x + workspace.w);
    rect.x = rect.x.clamp(left - rect.w + keep, right - keep);
    rect.y = rect.y.clamp(workspace.y, workspace.y + workspace.h - TITLE);
    rect
}

mod rect {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::paint::Rect;

    pub fn serialize<S: Serializer>(rect: &Rect, out: S) -> Result<S::Ok, S::Error> {
        [rect.x, rect.y, rect.w, rect.h].serialize(out)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Rect, D::Error> {
        let [x, y, w, h] = <[f32; 4]>::deserialize(input)?;
        Ok(Rect::new(x, y, w, h))
    }
}

mod maybe_rect {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::paint::Rect;

    pub fn serialize<S: Serializer>(rect: &Option<Rect>, out: S) -> Result<S::Ok, S::Error> {
        rect.map(|rect| [rect.x, rect.y, rect.w, rect.h])
            .serialize(out)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Rect>, D::Error> {
        Ok(Option::<[f32; 4]>::deserialize(input)?.map(|[x, y, w, h]| Rect::new(x, y, w, h)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_arrangement_is_the_layout_page() {
        let windows = Windows::new();
        let shown: Vec<Window> = windows.shown().map(|placed| placed.window).collect();
        assert_eq!(
            shown,
            [Window::Playlist, Window::ChannelRack, Window::Mixer]
        );
        assert_eq!(windows.front(), Some(Window::Mixer));
        // The channel rack floats over the playlist.
        let (rack, playlist) = (
            windows.frame(Window::ChannelRack),
            windows.frame(Window::Playlist),
        );
        assert!(playlist.holds(rack.x, rack.y));
        assert_eq!(
            windows.hit(rack.x + 50.0, rack.y + 100.0),
            Some((Window::ChannelRack, Zone::Body))
        );
    }

    #[test]
    fn the_f_keys_open_bring_forward_and_close_as_fl_studio_does() {
        let mut windows = Windows::new();
        // Closed: opens in front.
        windows.toggle(Window::PianoRoll);
        assert_eq!(windows.front(), Some(Window::PianoRoll));
        // Open behind another: comes to the front, stays open.
        windows.toggle(Window::Playlist);
        assert!(windows.is_open(Window::Playlist));
        assert_eq!(windows.front(), Some(Window::Playlist));
        // In front: closes, and the one behind it has the keys.
        windows.toggle(Window::Playlist);
        assert!(!windows.is_open(Window::Playlist));
        assert_eq!(windows.front(), Some(Window::PianoRoll));
        windows.close_all();
        assert_eq!(windows.front(), None);
        assert_eq!(windows.hit(900.0, 500.0), None);
    }

    #[test]
    fn a_title_bar_moves_its_window_and_the_corner_resizes_it() {
        let mut windows = Windows::new();
        let rack = windows.frame(Window::ChannelRack);
        let grab = (rack.x + 100.0, rack.y + 10.0);
        assert_eq!(
            windows.press(grab.0, grab.1),
            Some((Window::ChannelRack, Zone::Title))
        );
        assert_eq!(windows.front(), Some(Window::ChannelRack));
        assert!(windows.drag_to(grab.0 - 200.0, grab.1 - 300.0));
        assert!(windows.release());
        let moved = windows.frame(Window::ChannelRack);
        assert_eq!((moved.x, moved.y), (rack.x - 200.0, rack.y - 300.0));
        assert_eq!((moved.w, moved.h), (rack.w, rack.h));
        // The corner.
        let corner = (moved.x + moved.w - 3.0, moved.y + moved.h - 3.0);
        assert_eq!(
            windows.press(corner.0, corner.1),
            Some((Window::ChannelRack, Zone::Grip))
        );
        windows.drag_to(corner.0 + 120.0, corner.1 + 60.0);
        windows.release();
        let grown = windows.frame(Window::ChannelRack);
        assert_eq!((grown.w, grown.h), (moved.w + 120.0, moved.h + 60.0));
        // Not smaller than it can be drawn.
        windows.press(grown.x + grown.w - 3.0, grown.y + grown.h - 3.0);
        windows.drag_to(0.0, 0.0);
        windows.release();
        let least = windows.frame(Window::ChannelRack);
        assert_eq!((least.w, least.h), Window::ChannelRack.least());
    }

    #[test]
    fn a_window_cannot_be_lost_off_the_workspace() {
        let mut windows = Windows::new();
        let mixer = windows.frame(Window::Mixer);
        windows.press(mixer.x + 100.0, mixer.y + 10.0);
        windows.drag_to(5000.0, 5000.0);
        windows.release();
        let moved = windows.frame(Window::Mixer);
        let workspace = windows.workspace();
        assert!(moved.x <= workspace.x + workspace.w - KEEP);
        assert!(moved.y + TITLE <= workspace.y + workspace.h);
        windows.press(moved.x + 40.0, moved.y + 10.0);
        windows.drag_to(-5000.0, -5000.0);
        windows.release();
        let moved = windows.frame(Window::Mixer);
        assert!(moved.x + moved.w >= workspace.x + KEEP);
        assert_eq!(moved.y, workspace.y);
        // The mixer's corner does not resize it.
        let corner = (moved.x + moved.w - 3.0, moved.y + moved.h - 3.0);
        assert_eq!(
            windows.hit(corner.0, corner.1),
            Some((Window::Mixer, Zone::Body))
        );
    }

    #[test]
    fn filling_the_workspace_and_back() {
        let mut windows = Windows::new();
        let (_, fill) = windows.buttons(Window::ChannelRack);
        let first = windows.frame(Window::ChannelRack);
        assert_eq!(
            windows.hit(fill.x + 5.0, fill.y + 5.0),
            Some((Window::ChannelRack, Zone::Maximize))
        );
        windows.toggle_maximize(Window::ChannelRack);
        assert_eq!(windows.frame(Window::ChannelRack), windows.workspace());
        assert!(windows.is_maximized(Window::ChannelRack));
        // Hiding the browser gives the filled window its room.
        windows.toggle_browser();
        assert_eq!(windows.frame(Window::ChannelRack).x, 0.0);
        windows.toggle_browser();
        windows.toggle_maximize(Window::ChannelRack);
        assert_eq!(windows.frame(Window::ChannelRack), first);
        let (close, _) = windows.buttons(Window::ChannelRack);
        assert_eq!(
            windows.hit(close.x + 5.0, close.y + 5.0),
            Some((Window::ChannelRack, Zone::Close))
        );
    }

    #[test]
    fn the_arrangement_is_kept_between_runs() {
        let mut windows = Windows::new();
        windows.toggle(Window::PianoRoll);
        windows.press(600.0, 760.0);
        windows.drag_to(700.0, 400.0);
        windows.release();
        windows.toggle_browser();
        let read = Windows::load(&windows.save());
        assert_eq!(read, windows);
        // A file from an older shell, or a broken one, still gives every window a place.
        let old = Windows::load(
            r#"{"order":[{"window":"mixer","open":false,"rect":[0,0,10,10]}],"browser":true}"#,
        );
        assert!(!old.is_open(Window::Mixer));
        assert_eq!(old.frame(Window::Mixer).w, Window::Mixer.home().w);
        assert!(old.is_open(Window::Playlist));
        assert_eq!(Windows::load("not json"), Windows::new());
    }
}
