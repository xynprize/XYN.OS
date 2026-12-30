//! The XynOS shell: the DAOS's own window, in Iced (chosen in the D06 spike, `spikes/shell-toolkit/SPIKE.md`).
//! Today it is the playlist over the mixer's strips, on the control service `xynd`, with the transport in the bar
//! at the top.
//!
//! The playlist (`xyn_shell_core::playlist`) is one canvas: a row for each track with the project's clips on a
//! timeline of bars. The ruler moves the playhead, a press on an empty part of a row places a pattern there, and
//! the wheel scrolls it (with Shift, sideways).
//!
//! The strips are one canvas that draws the shared list of shapes (`xyn_shell_core::paint`). The part that
//! does not move is kept in canvas caches and drawn again only when the mixer changes. The meters are drawn
//! every frame. The bar over the strips is made of Iced's own widgets.
//!
//! Iced draws what a layer holds in a fixed order: its shapes, then its pictures, then its text, whatever order
//! they were added in, and every frame of a canvas goes into the same layer. A mark that lies on a picture (the
//! sign on a key, the pointer on a rendered knob) therefore needs a layer above the picture's. So the list is
//! sorted into layers, each layer is a canvas of its own, and the canvases are stacked, with the meters on top.
//!
//! The shell reaches the control service through its socket, as the `xyn` command line does:
//! `$XDG_RUNTIME_DIR/xyn/control.sock`, or the path after `--socket`. The strips are the service's tracks, every
//! change goes to the service, and the shell reads the project again four times a second, so that a change made
//! elsewhere shows. The poll runs off the UI thread. Only a change wakes the window.
//! A separate meter subscription drives the strips while levels fall.
//! If the service does not answer yet, the shell keeps asking for ten seconds, then gives up.
//! `--demo` gives the shell a session of its own with the mockup's demo project instead.
//!
//! `XYN_SHELL_ANIMATE=1` moves the meters, sixty times a second, and `XYN_SHELL_UNCACHED=1` draws the still part
//! again every frame as well. Every sixty frames a line on stderr says how many have been drawn.
//!
//! `XYN_SHELL_EDITOR=1` is for the editor-window test (`editor-probe`): the shell prints its window's X11 id on
//! stdout, as a host would hand it to a plugin, and writes each press and key it gets to stderr.

mod hint;

use std::cell::Cell;
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use iced::widget::canvas::{self, Canvas, Frame, Geometry, LineCap, LineJoin, Path, Stroke, path};
use iced::widget::text::{LineHeight, Shaping};
use iced::widget::{Stack, container, image, pin, scrollable};
use iced::{
    Background, Color, Element, Event, Font, Length, Point, Radians, Rectangle, Renderer, Size,
    Subscription, Task, Theme, Vector, alignment, font, keyboard, mouse, window,
};
use xyn_shell_core::channel::Channel;
use xyn_shell_core::chrome::{self, Chrome, Facts, Press};
use xyn_shell_core::desk::Desk;
use xyn_shell_core::hint::{Button, Line, Now, Over, action, describe};
use xyn_shell_core::keys::{Chord, Key as KeyName, Keys, scope};
use xyn_shell_core::mixer::{Kind, Mixer, Refresh, db_to_fader, fader_to_db};
use xyn_shell_core::paint::{
    Anchor, Colour, Control, Design, Face, Hit, Layout, Rect as PaintRect, Shape, Sheet,
};
use xyn_shell_core::playlist::{Arrangement, BAR_WIDTH, Spot, Transport, View};
use xyn_shell_core::rack::{Key, Rack};
use xyn_shell_core::roll::{BEAT, KEY_H};
use xyn_shell_core::roll::{Edit, Roll, Sheet as Notes, Tool};
use xyn_shell_core::windows::{Window, Windows, Zone};

mod browser;
mod channel;
mod editors;
mod settings;
mod watch;

/// The height of the scroll bar over the foot of the strips.
const SCROLL: f32 = 6.0;

/// The page's size, which the window opens at (maximized, and the page scaled to fit).
fn chrome_size() -> Size {
    Size::new(chrome::WIDTH, chrome::HEIGHT)
}

/// The smallest the window may be made: half the page.
const LEAST: Size = Size::new(960.0, 540.0);

/// How often the moving parts are drawn while they move.
const FRAME: Duration = Duration::from_micros(16_667);
/// How often a shell wired to a control service reads the project again.
const POLL: Duration = Duration::from_millis(250);

/// The mixer `main` opened, for the application to take when it starts.
static OPENED: Mutex<Option<Mixer>> = Mutex::new(None);

/// Whether the shell is on the `xynd` user service's own socket, the service Settings' Apply restarts.
static ON_SERVICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Debug, Clone, PartialEq)]
enum Message {
    /// A fader was taken hold of, at this position.
    Grabbed(usize, f32),
    Moved(f32),
    Released,
    Arm(usize),
    Mute(usize),
    Select(usize),
    /// A control the engine has no call for yet: the bar says so.
    Unwired(Control),
    AddTrack,
    Play,
    Stop,
    /// Space: plays if stopped, stops if playing.
    Toggle,
    /// FL Studio's PAT and SONG, and its L that switches between them.
    PatternMode,
    SongMode,
    SwitchMode,
    /// The picker's pattern, stepped by this many.
    StepPattern(i32),
    /// The ruler was pressed at this tick.
    Seek(u64),
    /// An empty part of a track's row was pressed, in the bar that starts at this tick: a pattern goes there.
    Place(usize, u64),
    /// Restarts the control service, when its engine stopped answering.
    RestartEngine,
    Undo,
    /// The window is open (`XYN_SHELL_EDITOR`).
    Opened(window::Id),
    /// Time to read the control service's project again.
    Poll,
    Meters(watch::Peaks),
    /// The mixer's strips were scrolled sideways to this far.
    StripsScrolled(f32),
    /// Starts recording on the armed tracks.
    Record,
    /// The window was laid out at this size, at this scale of the page: the page is scaled to fill it.
    Fit(Size, f32),
    /// The pointer came onto a control: the hint line names it.
    Hover(Over),
    /// The pointer left a control: the hint line forgets it, if it is still the one named.
    Unhover(Over),
    /// A key was pressed that no widget took: the keymap says what it does.
    Key(Chord),
    /// Opens a window in front, brings it forward, or closes it if it is in front (the F keys).
    Show(Window),
    /// Shows or hides the browser.
    Browser,
    /// A press in a window that is not in front: it comes forward once the press is let go.
    Focus(Window),
    /// A press on a window's title bar or resize corner, at this point of the page.
    WindowPress(f32, f32),
    /// The held title bar or corner was dragged here.
    WindowDrag(f32, f32),
    WindowRelease,
    /// Fills the workspace with a window, or puts it back.
    Fill(Window),
    /// Closes every window (F12).
    CloseAll,
    /// Puts every window back where the layout first has it.
    ResetWindows,
    /// The wheel on a fader or a level knob: moves it this much of its travel. Turns close together are one
    /// step for undo.
    Turn(usize, f32),
    /// A fader or level knob back to 0 dB.
    Reset(usize),
    /// FL Studio's right-click on a mute light: only this track heard, or all again.
    Solo(usize),
    /// Zooms an editor by these factors across and down, keeping the point at (x, y) of its canvas in place.
    Zoom(Window, f32, f32, f32, f32),
    /// A rack row's channel button: the piano roll edits its pattern. Pressed again, the piano roll opens.
    Choose(usize),
    /// A step of a rack row: (row, step).
    Step(usize, usize),
    /// What a press on a control with no engine call did, for the bar.
    Told(&'static str),
    /// A press or key in the piano roll.
    Roll(Edit),
    /// A rack row's channel button, right-clicked: its channel settings open.
    OpenChannel(usize),
    /// Something done in the channel settings window.
    Channel(channel::Act),
    /// Something in the Settings window.
    Settings(settings::Message),
    /// Something in the browser: a row pressed, a sample dragged or dropped.
    Library(browser::Act),
}

struct Shell {
    mixer: Mixer,
    layout: Layout,
    arrangement: Arrangement,
    /// The transport as last read, and when.
    transport: Transport,
    heard: Instant,
    /// The mixer's play mode switches the playhead last started from.
    switches: u64,
    /// The transport as the session last reported it; `transport` may run from a later point of the same loop.
    reported: Transport,
    /// The pattern and track the session last reported looping.
    looped: Option<(String, String)>,
    sprites: HashMap<(Sheet, u32, u32), image::Handle>,
    /// The part that does not move, cut into layers, and a cache for each layer.
    layers: Vec<Vec<Shape>>,
    caches: Vec<canvas::Cache>,
    /// The window's frame from the layout mockup, and its layers under and over the playlist, each cached.
    chrome: Chrome,
    under: Vec<Vec<Shape>>,
    under_caches: Vec<canvas::Cache>,
    /// How much the 1920 by 1080 page is scaled to fill the window.
    scale: f32,
    /// The track whose fader is held, and the number of its drag. By id, since a refresh may move its strip.
    held: Option<(String, u64)>,
    /// The mixer's shape the layout was made for.
    shape: u64,
    animate: bool,
    /// Prints the window's X11 id and logs presses and keys, for the editor-window test.
    editor: bool,
    /// Draws the still part again every frame too, to see what the caches save.
    uncached: bool,
    started: Instant,
    frames: Cell<u64>,
    observed: watch::Observed,
    meters: watch::Meters,
    tree_cache: canvas::Cache,
    chosen_cache: canvas::Cache,
    rack_cache: canvas::Cache,
    playlist_cache: canvas::Cache,
    cached_view: Cell<View>,
    /// The control the pointer is on, for the hint line.
    hovered: Option<Over>,
    /// Which chord does which action: what the shell acts on and the hint line shows.
    keys: Keys,
    /// The windows: which are open, where, and which is in front.
    windows: Windows,
    /// Each open window's frame, cut into layers, under and over its content, with their caches.
    window_layers: Vec<Layers>,
    /// How far each editor is scrolled. Kept here rather than in its canvas, since a window brought forward
    /// moves its canvas in the stack and Iced makes a moved canvas's state anew.
    scrolled: Scrolled,
    /// How far the mixer's strips are scrolled sideways, put back when a change of window order rebuilds them.
    strips_scrolled: f32,
    /// When a title bar was last pressed, for a double press.
    titled: Cell<Option<(Window, Instant)>>,
    /// Where the window arrangement is kept between runs.
    saved: Option<std::path::PathBuf>,
    /// The track a wheel last turned, the drag its turns share, and when.
    wheeled: Option<(String, u64, Instant)>,
    /// The Settings window (F10).
    settings: settings::Settings,
    /// The channel rack and the row the piano roll edits, by its key so that it stays chosen across refreshes.
    rack: Rack,
    focus: Option<Key>,
    /// The piano roll's tool, snap and selection, and what it shows.
    roll: Roll,
    sheet: Notes,
    /// The channel settings window, when open, and its corner in the pane.
    channel: Option<Channel>,
    /// The browser's sample folders, what is open and chosen.
    library: xyn_shell_core::library::Library,
    /// A sample held by the pointer, dragged from the browser.
    carry: Option<browser::Carry>,
    /// The player of the sample chosen last, and its file.
    player: Option<(watch::Player, usize)>,
    previewed: Option<std::path::PathBuf>,
}

impl std::fmt::Debug for Shell {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Shell")
            .field("mixer", &self.mixer)
            .finish_non_exhaustive()
    }
}

fn colour(colour: Colour) -> Color {
    Color::from_rgba8(colour.r, colour.g, colour.b, f32::from(colour.a) / 255.0)
}

fn face(face: Face) -> Font {
    Font {
        family: font::Family::Name(face.family()),
        weight: match face.weight() {
            700 => font::Weight::Bold,
            600 => font::Weight::Semibold,
            _ => font::Weight::Normal,
        },
        ..Font::DEFAULT
    }
}

/// The font files the strips need. A cut that is not on this machine is left out, and says so.
fn fonts() -> Vec<Vec<u8>> {
    Face::ALL
        .into_iter()
        .filter_map(|face| face.bytes().map_err(|why| eprintln!("{why}")).ok())
        .collect()
}

impl Shell {
    fn new() -> Self {
        let opened = OPENED.lock().ok().and_then(|mut opened| opened.take());
        let mut shell = Self::with(opened.unwrap_or_else(Mixer::demo));
        // The windows open where they were left (`~/.config/xyn/windows.json`).
        shell.saved = config_dir().map(|dir| dir.join("windows.json"));
        // The keys: XynOS's, with the person's own in `shell-keys.json` over them (not `keys.json`, which is the
        // terminal client's, in another form). `shell-keys.default.json` beside it lists every binding the shell
        // has, to start one from.
        if let Some(dir) = config_dir() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("shell-keys.default.json"), Keys::xynos().to_json());
            if let Ok(text) = std::fs::read_to_string(dir.join("shell-keys.json")) {
                let (keys, wrong) = Keys::with_overrides(&text);
                if !wrong.is_empty() {
                    shell
                        .mixer
                        .tell(format!("shell-keys.json: left out {}", wrong.join("; ")));
                }
                shell.keys = keys;
            }
        }
        if let Some(text) = shell
            .saved
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
        {
            shell.windows = Windows::load(&text);
            shell.relayer();
        }
        shell
    }

    fn with(mixer: Mixer) -> Self {
        let layout = Layout::of(&mixer);
        let arrangement = Arrangement::of(&mixer);
        let transport = Transport::of(mixer.project());
        let (looped, switches) = (mixer.play_mode(), mixer.switches());
        let shape = mixer.shape();
        let rack = Rack::of(&mixer, None);
        let sheet = Notes::of(&mixer, &rack);
        // Every cell of every sheet, cut once. A canvas draws a whole image, so each cell is an image of its own.
        let mut sprites = HashMap::new();
        for sheet in Sheet::ALL {
            let (wide, high) = sheet.size();
            let side = sheet.cell();
            let decoded = sheet.pixels();
            // The icons are a row per colour; every other sheet is one row of cells as high as the sheet.
            let row_high = if sheet == Sheet::Icons { side } else { high };
            for top in (0..high.saturating_sub(row_high - 1).max(1)).step_by(row_high as usize) {
                for left in (0..wide).step_by(side as usize) {
                    let from = xyn_shell_core::paint::Rect::new(
                        left as f32,
                        top as f32,
                        side as f32,
                        row_high as f32,
                    );
                    let (cut_wide, cut_high, pixels) = sheet.cut_from(&decoded, &from);
                    sprites.insert(
                        (sheet, left, top),
                        image::Handle::from_rgba(cut_wide, cut_high, pixels),
                    );
                }
            }
        }
        let mut shell = Self {
            mixer,
            layout,
            arrangement,
            transport,
            heard: Instant::now(),
            switches,
            reported: transport,
            looped,
            sprites,
            layers: Vec::new(),
            caches: Vec::new(),
            chrome: Chrome::default(),
            under: Vec::new(),
            under_caches: Vec::new(),
            scale: 1.0,
            held: None,
            shape,
            animate: std::env::var_os("XYN_SHELL_ANIMATE").is_some(),
            editor: std::env::var_os("XYN_SHELL_EDITOR").is_some(),
            uncached: std::env::var_os("XYN_SHELL_UNCACHED").is_some(),
            started: Instant::now(),
            frames: Cell::new(0),
            observed: watch::Observed::default(),
            meters: watch::Meters::default(),
            tree_cache: canvas::Cache::new(),
            chosen_cache: canvas::Cache::new(),
            rack_cache: canvas::Cache::new(),
            playlist_cache: canvas::Cache::new(),
            cached_view: Cell::default(),
            hovered: None,
            keys: Keys::xynos(),
            windows: Windows::new(),
            window_layers: Vec::new(),
            scrolled: Scrolled::default(),
            strips_scrolled: 0.0,
            titled: Cell::new(None),
            saved: None,
            wheeled: None,
            settings: {
                let mut settings = settings::Settings::default();
                settings.managed = ON_SERVICE.load(std::sync::atomic::Ordering::Relaxed);
                settings
            },
            rack,
            focus: None,
            roll: Roll::default(),
            sheet,
            channel: None,
            library: xyn_shell_core::library::Library::default(),
            carry: None,
            player: None,
            previewed: None,
        };
        shell.library =
            xyn_shell_core::library::Library::new(shell.settings.browser_folders().to_vec());
        shell.relayer();
        shell
    }

    /// Sorts the still part of the strips and the window's frame into layers again, after anything changed.
    fn relayer(&mut self) {
        self.playlist_cache.clear();
        self.layers = layered(self.layout.still(&self.mixer));
        self.caches
            .resize_with(self.layers.len(), canvas::Cache::new);
        for cache in &self.caches {
            cache.clear();
        }
        self.chrome = chrome::chrome(&Facts {
            mixer: &self.mixer,
            arrangement: &self.arrangement,
            playing: self.transport.playing,
            recording: self.transport.recording,
            bpm: f64::from(self.transport.bpm),
            windows: &self.windows,
        });
        self.under = layered(std::mem::take(&mut self.chrome.under));
        self.under_caches
            .resize_with(self.under.len(), canvas::Cache::new);
        for cache in &self.under_caches {
            cache.clear();
        }
        self.window_layers = self.chrome.windows.iter_mut().map(Layers::of).collect();
    }

    /// Zooms the playlist or the piano roll, keeping what is under (x, y) of its canvas under it.
    fn zoom(&mut self, window: Window, across: f32, down: f32, x: f32, y: f32) {
        use xyn_shell_core::playlist::HEAD;
        use xyn_shell_core::roll::{KEYS, RULER, TOOLBAR};
        match window {
            Window::Playlist => {
                let was = self.scrolled.playlist_zoom.get();
                let zoom = (was * across).clamp(ZOOM.0, ZOOM.1);
                // From the view as it is shown, which may be scrolled less than was asked once zooming out
                // made the timeline narrower.
                let content = chrome::content(window, self.windows.frame(window));
                let (left, top) = self.scrolled.playlist.get();
                let shown = |arrangement: &xyn_shell_core::playlist::Arrangement, left: f32| {
                    View {
                        left,
                        top,
                        width: content.w,
                        height: content.h,
                    }
                    .clamped(arrangement)
                };
                self.arrangement.zoom = was;
                let view = shown(&self.arrangement, left);
                // The bar under the pointer, then where it lands at the new width.
                let bars = (x + view.left - HEAD) / (BAR_WIDTH * was);
                self.arrangement.zoom = zoom;
                let view = shown(&self.arrangement, HEAD + bars * BAR_WIDTH * zoom - x);
                self.scrolled.playlist_zoom.set(zoom);
                self.scrolled.playlist.set((view.left, view.top));
            }
            Window::PianoRoll => {
                let (was_x, was_y) = self.scrolled.roll_zoom.get();
                let zoom = (
                    (was_x * across).clamp(ZOOM.0, ZOOM.1),
                    (was_y * down).clamp(ZOOM.0, ZOOM.1),
                );
                let content = chrome::content(window, self.windows.frame(window));
                let view = editors::roll_view(self, content.w, content.h);
                let beats = (x - KEYS + view.left) / (BEAT * was_x);
                let keys = (y - TOOLBAR - RULER + view.top) / (KEY_H * was_y);
                let left = beats * BEAT * zoom.0 + KEYS - x;
                let top = keys * KEY_H * zoom.1 - (y - TOOLBAR - RULER);
                self.scrolled.roll_zoom.set(zoom);
                self.scrolled.roll.set(Some((left.max(0.0), top.max(0.0))));
            }
            _ => {}
        }
    }

    /// The channel rack's view at this size, scrolled as it was left.
    fn rack_view(&self, width: f32, height: f32) -> xyn_shell_core::rack::View {
        let (left, top) = self.scrolled.rack.get();
        self.rack.clamped(xyn_shell_core::rack::View {
            left,
            top,
            width,
            height,
        })
    }

    /// The layers of an open window's frame.
    fn layers(&self, window: Window) -> Option<&Layers> {
        self.window_layers
            .iter()
            .find(|layers| layers.window == window)
    }

    /// Writes the window arrangement where the next run reads it.
    fn save_windows(&self) {
        if let Some(path) = &self.saved {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(why) = std::fs::write(path, self.windows.save()) {
                eprintln!("the window arrangement could not be saved: {why}");
            }
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        if let Message::Meters(peaks) = message {
            self.meters.receive(peaks, Instant::now());
            return Task::none();
        }
        // The browser and rack can change on input without a full reshape.
        self.tree_cache.clear();
        self.chosen_cache.clear();
        self.rack_cache.clear();
        let order: Vec<Window> = self.windows.shown().map(|placed| placed.window).collect();
        let had = (self.settings.open, self.channel.is_some());
        let task = self.answer(message);
        let task = Task::batch([task, self.match_windows(had)]);
        // A change in the windows' order builds the mixer's strips anew, which forgets how far they were scrolled.
        let reordered = !self.windows.shown().map(|placed| placed.window).eq(order);
        // The frames are drawn for the windows shown; a message that returned early, or a window that opened or
        // closed itself, may leave them stale.
        let task = if reordered {
            Task::batch([task, self.reshape()])
        } else {
            task
        };
        if reordered && self.windows.is_open(Window::Mixer) {
            let back = iced::widget::operation::scroll_to(
                STRIPS_SCROLL,
                scrollable::AbsoluteOffset {
                    x: Some(self.strips_scrolled),
                    y: None,
                },
            );
            return Task::batch([task, back]);
        }
        task
    }

    /// What the Settings window asks of the shell.
    fn settings_effect(&mut self, effect: settings::Effect) -> Task<Message> {
        match effect {
            settings::Effect::None => Task::none(),
            settings::Effect::Task(task) => task.map(Message::Settings),
            settings::Effect::RestartEngine => self.update(Message::RestartEngine),
        }
    }

    /// Keeps the Settings and channel settings windows and the window arrangement saying the same: a window that
    /// opened or closed itself (its Close key, the AUDIO menu, a right-click on a rack button) comes forward or goes
    /// in the arrangement, and one the arrangement opened or closed (F10, F12) does so itself. `had` is whether
    /// each was open before the message.
    fn match_windows(&mut self, had: (bool, bool)) -> Task<Message> {
        let mut task = Task::none();
        let shown = self.windows.is_open(Window::Settings);
        if self.settings.open != had.0 {
            if self.settings.open {
                self.windows.focus(Window::Settings);
            } else {
                self.windows.close(Window::Settings);
            }
        } else if shown && !self.settings.open {
            let effect = self.settings.update(settings::Message::Toggle);
            task = self.settings_effect(effect);
        } else if !shown && self.settings.open {
            self.settings.open = false;
        }
        let shown = self.windows.is_open(Window::Channel);
        let has = self.channel.is_some();
        if has != had.1 {
            if has {
                self.windows.focus(Window::Channel);
            } else {
                self.windows.close(Window::Channel);
            }
        } else if shown && !has {
            // Nothing to show: a channel's settings open from the rack.
            self.windows.close(Window::Channel);
        } else if !shown && has {
            self.channel = None;
        }
        task
    }

    fn answer(&mut self, message: Message) -> Task<Message> {
        if message == Message::Poll {
            self.settings.tick();
            self.follow_settings();
            self.follow_preview();
        }
        if let Message::Library(act) = message {
            let edited = matches!(act, browser::Act::Imported(..));
            let task = self.library_act(act);
            return if edited {
                Task::batch([task, self.reshape()])
            } else {
                task
            };
        }
        // What the session refuses stays as it was, and the bar says why (`Mixer::status`).
        let _ = match message {
            // The pointer moving changes nothing but the hint line, so the strips are not drawn again.
            Message::Hover(over) => {
                self.hovered = Some(over);
                return Task::none();
            }
            Message::Unhover(over) => {
                if self.hovered == Some(over) {
                    self.hovered = None;
                }
                return Task::none();
            }
            Message::Key(chord) => {
                return match self.keys.target(chord).and_then(|target| self.act(target)) {
                    Some(message) => self.update(message),
                    None => Task::none(),
                };
            }
            Message::Grabbed(index, position) => {
                let drag = self.mixer.begin_drag();
                self.held = self
                    .mixer
                    .strips()
                    .get(index)
                    .map(|strip| (strip.id.clone(), drag));
                self.mixer.set_fader(index, position, Some(drag))
            }
            Message::Moved(position) => match &self.held {
                Some((id, drag)) => match self.mixer.index_of(id) {
                    Some(index) => self.mixer.set_fader(index, position, Some(*drag)),
                    // The track was removed elsewhere while its fader was held: the drag ends.
                    None => {
                        self.held = None;
                        Ok(())
                    }
                },
                None => Ok(()),
            },
            Message::Released => {
                self.held = None;
                Ok(())
            }
            Message::Arm(index) => self.mixer.toggle_arm(index),
            Message::Mute(index) => self.mixer.toggle_mute(index),
            Message::Select(index) => {
                self.mixer.select(index);
                // The piano roll follows the selected track.
                self.focus = self
                    .mixer
                    .strips()
                    .get(index)
                    .map(|strip| Key::Track(strip.id.clone()));
                Ok(())
            }
            Message::Unwired(control) => {
                self.mixer.tell(control.words());
                Ok(())
            }
            Message::AddTrack => self.mixer.add_track(),
            Message::StripsScrolled(x) => {
                self.strips_scrolled = x;
                return Task::none();
            }
            Message::Show(window) => {
                self.windows.toggle(window);
                self.save_windows();
                Ok(())
            }
            Message::Browser => {
                self.windows.toggle_browser();
                self.save_windows();
                Ok(())
            }
            Message::Focus(window) => {
                if self.windows.front() != Some(window) {
                    self.windows.focus(window);
                    self.save_windows();
                }
                Ok(())
            }
            Message::WindowPress(x, y) => {
                match self.windows.press(x, y) {
                    Some((window, Zone::Title)) => {
                        // A second press on the same title bar within a third of a second fills the workspace.
                        let now = Instant::now();
                        let bound = self
                            .keys
                            .target_in(scope::TITLE, Chord::plain(KeyName::DoubleClick))
                            == Some(action::FILL);
                        let double = bound
                            && self.titled.get().is_some_and(|(was, at)| {
                                was == window && now.duration_since(at) < DOUBLE
                            });
                        if double {
                            self.windows.release();
                            self.windows.toggle_maximize(window);
                            self.titled.set(None);
                        } else {
                            self.titled.set(Some((window, now)));
                        }
                    }
                    Some((window, Zone::Close)) => self.windows.close(window),
                    Some((window, Zone::Maximize)) => self.windows.toggle_maximize(window),
                    _ => {}
                }
                self.save_windows();
                Ok(())
            }
            Message::WindowDrag(x, y) => {
                if !self.windows.drag_to(x, y) {
                    return Task::none();
                }
                Ok(())
            }
            Message::WindowRelease => {
                if self.windows.release() {
                    self.save_windows();
                }
                Ok(())
            }
            Message::Fill(window) => {
                self.windows.toggle_maximize(window);
                self.save_windows();
                Ok(())
            }
            Message::CloseAll => {
                self.windows.close_all();
                self.save_windows();
                Ok(())
            }
            Message::Turn(index, by) => {
                let Some(strip) = self.mixer.strips().get(index) else {
                    return Task::none();
                };
                // A level past the fader's travel (set from the terminal) is left alone by a turn further out,
                // and a turn back brings it to the travel's end.
                let gain = strip.held.gain_db;
                if (gain < fader_to_db(0.0) && by < 0.0) || (gain > fader_to_db(1.0) && by > 0.0) {
                    return Task::none();
                }
                let (id, from) = (strip.id.clone(), db_to_fader(gain));
                let now = Instant::now();
                let drag = match &self.wheeled {
                    Some((was, drag, at))
                        if *was == id && now.duration_since(*at) < WHEEL_GESTURE =>
                    {
                        *drag
                    }
                    _ => self.mixer.begin_drag(),
                };
                self.wheeled = Some((id, drag, now));
                self.mixer
                    .set_fader(index, (from + by).clamp(0.0, 1.0), Some(drag))
            }
            Message::Reset(index) => self.mixer.reset_fader(index),
            Message::Solo(index) => self.mixer.solo(index),
            Message::Zoom(window, across, down, x, y) => {
                self.zoom(window, across, down, x, y);
                Ok(())
            }
            Message::ResetWindows => {
                self.windows.reset();
                self.save_windows();
                Ok(())
            }
            Message::Choose(line) => {
                if self.rack.focus == Some(line) {
                    self.windows.focus(Window::PianoRoll);
                }
                self.focus = self.rack.key(&self.mixer, line);
                if let Some(index) = self.rack.lines.get(line).and_then(|row| row.strip) {
                    self.mixer.select(index);
                }
                Ok(())
            }
            Message::Step(line, step) => match self.rack.press_step(&mut self.mixer, line, step) {
                Ok(key) => {
                    self.focus = key.or(self.focus.take());
                    Ok(())
                }
                Err(refusal) => Err(refusal),
            },
            Message::OpenChannel(line) => {
                let strip = self.rack.lines.get(line).and_then(|row| row.strip);
                match strip.and_then(|index| self.mixer.strips().get(index)) {
                    Some(strip) if strip.look.kind == Kind::Instrument => {
                        let id = strip.id.clone();
                        if self.channel.as_ref().is_none_or(|open| open.track != id) {
                            self.channel = Some(Channel::open(&self.mixer, &id));
                        }
                        self.windows.focus(Window::Channel);
                        Ok(())
                    }
                    _ => {
                        self.mixer
                            .tell("Channel settings are for instrument tracks: an audio track has no sampler");
                        Ok(())
                    }
                }
            }
            Message::Channel(act) => {
                self.act_on_channel(act);
                Ok(())
            }
            Message::Told(words) => {
                self.mixer.tell(words);
                Ok(())
            }
            // The keys for the selected note act only while the piano roll is shown.
            Message::Roll(Edit::Transpose(_) | Edit::RemoveSelected)
                if self.windows.front() != Some(Window::PianoRoll) =>
            {
                Ok(())
            }
            Message::Roll(edit) => match self.roll.apply(&mut self.mixer, &self.rack, edit) {
                Ok(Some(key)) => {
                    self.focus = Some(key);
                    Ok(())
                }
                Ok(None) => Ok(()),
                Err(refusal) => Err(refusal),
            },
            Message::Play => self.mixer.play(),
            Message::Record => self.mixer.record(),
            Message::Fit(size, at) => {
                // A size laid out at another scale is old: the layout at this one reports its own.
                if at == self.scale
                    && let Some(scale) = fitted(at, size)
                {
                    self.scale = scale;
                }
                return Task::none();
            }
            Message::Stop => self.mixer.stop(),
            Message::Toggle if self.transport.playing => self.mixer.stop(),
            Message::Toggle => self.mixer.play(),
            Message::PatternMode => self.mixer.play_pattern(),
            Message::SongMode => self.mixer.play_song(),
            Message::SwitchMode if self.mixer.play_mode().is_some() => self.mixer.play_song(),
            Message::SwitchMode => self.mixer.play_pattern(),
            Message::StepPattern(step) => self.mixer.step_brush(step),
            Message::Seek(tick) => self.mixer.seek(tick),
            Message::Place(index, tick) => {
                self.mixer.select(index);
                self.mixer.place(index, tick)
            }
            Message::RestartEngine => {
                // xynd opens the project it had again when it starts. systemctl waits for the restart, so it
                // runs beside the window; the polls find the service again when it answers.
                let started = std::process::Command::new("systemctl")
                    .args(["--user", "restart", "xynd.service"])
                    .spawn();
                self.mixer.tell(match started {
                    Ok(_) => "Restarting the engine…".to_owned(),
                    Err(why) => format!("The engine could not be restarted: {why}"),
                });
                Ok(())
            }
            // Taken above, before the edits.
            Message::Library(_) => Ok(()),
            Message::Settings(message) => {
                // The AUDIO menu asks for Settings in front, open or not.
                if matches!(message, settings::Message::Open(_)) {
                    self.windows.focus(Window::Settings);
                }
                let effect = self.settings.update(message);
                self.follow_settings();
                return self.settings_effect(effect);
            }
            Message::Meters(_) => unreachable!(),
            Message::Undo => self.mixer.undo(),
            // On a failure the bar says why (`Mixer::status`), and the next poll tries again.
            Message::Poll => match self.mixer.refresh() {
                Ok(Refresh::Same) => {
                    self.listen();
                    return Task::none();
                }
                Ok(_) => Ok(()),
                Err(refusal) => Err(refusal),
            },
            Message::Opened(id) => {
                // What a host hands a plugin to put its editor in: the window's native handle.
                return window::run(id, |window| {
                    use window::raw_window_handle::RawWindowHandle;
                    match window.window_handle().map(|handle| handle.as_raw()) {
                        Ok(RawWindowHandle::Xlib(handle)) => {
                            println!("x11 window {}", handle.window)
                        }
                        Ok(RawWindowHandle::Xcb(handle)) => {
                            println!("x11 window {}", handle.window)
                        }
                        other => println!("not an X11 window: {other:?}"),
                    }
                })
                .discard();
            }
        };
        self.reshape()
    }

    /// Draws the still part again, after any message. If the mixer's strips were made anew, by a refresh or by the
    /// answer to any command (an Undo may take back a track made elsewhere), the layout is made anew first, and
    /// the window is asked to fit it.
    fn reshape(&mut self) -> Task<Message> {
        self.arrangement = Arrangement::of(&self.mixer);
        self.arrangement.zoom = self.scrolled.playlist_zoom.get();
        self.rack = Rack::of(&self.mixer, self.focus.as_ref());
        self.sheet = Notes::of(&self.mixer, &self.rack);
        self.sheet.zoom = self.scrolled.roll_zoom.get();
        // A selected note that is gone (taken back, or removed elsewhere) is forgotten.
        let notes = self
            .sheet
            .pattern
            .as_ref()
            .map_or(&[][..], |p| p.notes.as_slice());
        if let Some(id) = &self.roll.selected
            && !notes.iter().any(|note| note.id == *id)
        {
            self.roll.selected = None;
        }
        self.listen();
        if self.mixer.shape() != self.shape {
            self.shape = self.mixer.shape();
            self.layout = Layout::of(&self.mixer);
        }
        self.relayer();
        Task::none()
    }

    /// What an action of the keymap does in the shell, by its target id. An action the shell does not have yet
    /// does nothing (the keymap presets bind more than the shell has).
    fn act(&self, target: &str) -> Option<Message> {
        match target {
            action::TRANSPORT_TOGGLE => Some(Message::Toggle),
            action::UNDO => Some(Message::Undo),
            action::ARRANGE => Some(Message::Show(Window::Playlist)),
            action::CHANNEL_RACK => Some(Message::Show(Window::ChannelRack)),
            action::PIANO_ROLL => Some(Message::Show(Window::PianoRoll)),
            action::MIXER => Some(Message::Show(Window::Mixer)),
            action::BROWSER => Some(Message::Browser),
            action::CLOSE_ALL => Some(Message::CloseAll),
            action::RESET_WINDOWS => Some(Message::ResetWindows),
            action::FILL => self.windows.front().map(Message::Fill),
            action::TOOL_DRAW => Some(Message::Roll(Edit::Tool(Tool::Draw))),
            action::TOOL_DELETE => Some(Message::Roll(Edit::Tool(Tool::Delete))),
            action::NOTE_DELETE => Some(Message::Roll(Edit::RemoveSelected)),
            action::NOTE_UP => Some(Message::Roll(Edit::Transpose(1))),
            action::NOTE_DOWN => Some(Message::Roll(Edit::Transpose(-1))),
            action::SETTINGS => Some(Message::Show(Window::Settings)),
            action::PLAY_MODE => Some(Message::SwitchMode),
            action::PATTERN_NEXT => Some(Message::StepPattern(1)),
            action::PATTERN_PREVIOUS => Some(Message::StepPattern(-1)),
            _ => None,
        }
    }

    /// The hint line's words for what the pointer is over now.
    fn hint(&self) -> Option<Line> {
        let now = Now {
            mixer: &self.mixer,
            arrangement: &self.arrangement,
            transport: &self.transport,
            playhead: self.playhead(),
            rack: &self.rack,
            sheet: &self.sheet,
            roll: &self.roll,
            windows: &self.windows,
            channel: self.channel.as_ref(),
        };
        let hint = describe(self.hovered?, now)?;
        Some(Line::of(&hint, &self.keys))
    }

    /// Takes the transport the session last reported; the playhead runs on from it while playing.
    fn listen(&mut self) {
        let transport = Transport::of(self.mixer.project());
        let looped = self.mixer.play_mode();
        // A switch made here, or one made elsewhere (another pattern or track in what the session reports).
        let switched = self.mixer.switches() != self.switches || looped != self.looped;
        if transport == self.reported && !switched {
            return;
        }
        // A pattern that grows or shrinks while it loops changes only where the loop ends: the engine plays on
        // from where it is, so the playhead does too, from where it is now in the new loop.
        let resized = !switched
            && transport.playing
            && self.transport.playing
            && transport.wrap > 0
            && self.transport.wrap > 0
            && Transport {
                wrap: self.reported.wrap,
                ..transport
            } == self.reported;
        let phase = self.playhead() as u64;
        self.reported = transport;
        self.looped = looped;
        self.switches = self.mixer.switches();
        self.transport = if resized {
            // Past the new end, the engine starts the loop again from its start.
            Transport {
                position: if phase < transport.wrap { phase } else { 0 },
                ..transport
            }
        } else {
            // A switch of play mode starts the playhead again from 0, though the transport may read the same.
            transport
        };
        self.heard = Instant::now();
    }

    /// Where the playhead is now, in ticks.
    fn playhead(&self) -> f64 {
        self.transport.at(self.heard.elapsed().as_secs_f32())
    }

    fn subscription(&self) -> Subscription<Message> {
        // Keys no widget took go to the keymap (`Shell::act`), which says what each does.
        let keys = keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed { key, modifiers, .. } => {
                hint::chord(&key, modifiers).map(Message::Key)
            }
            _ => None,
        });
        let mut all = vec![keys];
        if let Some(path) = self.mixer.socket() {
            all.push(watch::project(self, path));
            if self.windows.is_open(Window::Mixer) {
                all.push(watch::levels(path));
            }
        }
        if self.editor {
            all.push(window::open_events().map(Message::Opened));
        }
        if self.carry.is_some() {
            all.push(iced::event::listen_with(browser::carried));
        }
        Subscription::batch(all)
    }

    fn strips(&self) -> Element<'_, Message> {
        let (wide, high) = self.layout.size();
        let part = |layer: Option<usize>| {
            Canvas::new(Strips { shell: self, layer })
                .width(Length::Fixed(wide))
                .height(Length::Fixed(high))
        };
        let mut stacked = Stack::new();
        for layer in 0..self.layers.len() {
            stacked = stacked.push(part(Some(layer)));
        }
        // A project wider than the window scrolls sideways; the canvases still get the pointer in their own
        // coordinates, so what a press is on does not change.
        scrollable(stacked.push(part(None)))
            .id(STRIPS_SCROLL)
            .on_scroll(|viewport| Message::StripsScrolled(viewport.absolute_offset().x))
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new()
                    .width(SCROLL)
                    .scroller_width(SCROLL),
            ))
            .width(Length::Fixed(chrome::STRIPS.w))
            .height(Length::Fixed(chrome::STRIPS.h))
            .into()
    }

    /// The window as the layout mockup draws it, on a 1920 by 1080 page scaled to the window: the frame, the
    /// playlist in its window, and the mixer floating over it with its strips and the selected track's panel.
    fn view(&self) -> Element<'_, Message> {
        // A window may be dragged partly off the page, so its content is pinned at its place, which may be less
        // than nothing.
        fn place(content: Element<'_, Message>, at: PaintRect) -> Element<'_, Message> {
            pin(content).position(Point::new(at.x, at.y)).into()
        }
        let frame = |part: Part| {
            Canvas::new(Framed { shell: self, part })
                .width(Length::Fixed(chrome::WIDTH))
                .height(Length::Fixed(chrome::HEIGHT))
        };
        let sized = |at: PaintRect| (Length::Fixed(at.w.max(0.0)), Length::Fixed(at.h.max(0.0)));
        let mut page = Stack::new();
        for layer in 0..self.under.len() {
            page = page.push(frame(Part::Under(layer)));
        }
        page = page.push(frame(Part::Counter));
        page = page.push(frame(Part::Presses));
        // The browser's list and its chosen sample, over its panel and under every window.
        if self.windows.browser {
            let at = chrome::TREE;
            page = page.push(place(
                Canvas::new(browser::Tree { shell: self })
                    .width(Length::Fixed(at.w))
                    .height(Length::Fixed(at.h))
                    .into(),
                at,
            ));
            let at = chrome::CHOSEN;
            page = page.push(place(
                Canvas::new(browser::Chosen { shell: self })
                    .width(Length::Fixed(at.w))
                    .height(Length::Fixed(at.h))
                    .into(),
                at,
            ));
        }
        // The open windows, back to front. Each keeps the pointer from those behind it (`Part::Shield`), draws its
        // frame, its content, and over them its title bar's buttons and the presses on its frame (`Part::Handle`).
        for placed in self.windows.shown() {
            let window = placed.window;
            let Some(layers) = self.layers(window) else {
                continue;
            };
            page = page.push(frame(Part::Shield(window)));
            for layer in 0..layers.back.len() {
                page = page.push(frame(Part::Back(window, layer)));
            }
            let at = chrome::content(window, placed.rect);
            let (wide, high) = sized(at);
            let content: Element<'_, Message> = match window {
                Window::Playlist => Canvas::new(Playlist { shell: self })
                    .width(wide)
                    .height(high)
                    .into(),
                Window::ChannelRack => Canvas::new(editors::Rack { shell: self })
                    .width(wide)
                    .height(high)
                    .into(),
                Window::PianoRoll => Canvas::new(editors::Roll { shell: self })
                    .width(wide)
                    .height(high)
                    .into(),
                Window::Mixer => self.strips(),
                Window::Channel => Canvas::new(channel::Settings { shell: self })
                    .width(wide)
                    .height(high)
                    .into(),
                Window::Settings => self.settings.window(),
            };
            page = page.push(place(content, at));
            for layer in 0..layers.front.len() {
                page = page.push(frame(Part::Front(window, layer)));
            }
            page = page.push(frame(Part::Handle(window)));
        }
        // The hint line, in the menu row's sunk display.
        page = page.push(place(
            hint::line(self.hint(), self.mixer.status()),
            chrome::HINT,
        ));
        if let Some(name) = self.carried_name() {
            page = page.push(name);
        }
        let page = container(page)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_| container::Style {
                background: Some(Background::Color(colour(Design::get().chassis))),
                ..container::Style::default()
            });
        // Under the page, the gauge that measures the window as it is laid out, at the scale it is laid out at.
        Stack::new()
            .push(
                Canvas::new(Gauge { scale: self.scale })
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .push(page)
            .into()
    }

    fn paint(&self, frame: &mut Frame, shapes: &[Shape]) {
        for shape in shapes {
            match shape {
                Shape::Fill {
                    rect,
                    radius,
                    colour: ink,
                } => {
                    let (corner, size) = (Point::new(rect.x, rect.y), Size::new(rect.w, rect.h));
                    if *radius == 0.0 {
                        frame.fill_rectangle(corner, size, colour(*ink));
                    } else {
                        frame.fill(
                            &Path::rounded_rectangle(corner, size, (*radius).into()),
                            colour(*ink),
                        );
                    }
                }
                Shape::Sprite { sheet, from, to } => {
                    if let Some(cell) = self.sprites.get(&(*sheet, from.x as u32, from.y as u32)) {
                        frame.draw_image(
                            Rectangle::new(Point::new(to.x, to.y), Size::new(to.w, to.h)),
                            canvas::Image::new(cell.clone()),
                        );
                    }
                }
                Shape::Text {
                    text,
                    face: cut,
                    size,
                    colour: ink,
                    at,
                    anchor,
                    up,
                } => {
                    let words = canvas::Text {
                        content: text.clone(),
                        position: Point::ORIGIN,
                        max_width: f32::INFINITY,
                        color: colour(*ink),
                        size: (*size).into(),
                        line_height: LineHeight::default(),
                        font: face(*cut),
                        align_x: match anchor {
                            Anchor::Start => iced::widget::text::Alignment::Left,
                            Anchor::Middle => iced::widget::text::Alignment::Center,
                            Anchor::End => iced::widget::text::Alignment::Right,
                        },
                        align_y: alignment::Vertical::Center,
                        shaping: Shaping::Basic,
                    };
                    frame.with_save(|frame| {
                        frame.translate(Vector::new(at.0, at.1));
                        if *up {
                            frame.rotate(Radians(-FRAC_PI_2));
                        }
                        frame.fill_text(words);
                    });
                }
                Shape::Line {
                    points,
                    width,
                    colour: ink,
                } => {
                    let line = Path::new(|line| {
                        for (index, &(x, y)) in points.iter().enumerate() {
                            if index == 0 {
                                line.move_to(Point::new(x, y));
                            } else {
                                line.line_to(Point::new(x, y));
                            }
                        }
                    });
                    frame.stroke(&line, round(*width, *ink));
                }
                Shape::Arc {
                    centre,
                    radius,
                    from,
                    to,
                    width,
                    colour: ink,
                } => {
                    let arc = Path::new(|arc| {
                        arc.arc(path::Arc {
                            center: Point::new(centre.0, centre.1),
                            radius: *radius,
                            start_angle: Radians((from - 90.0).to_radians()),
                            end_angle: Radians((to - 90.0).to_radians()),
                        });
                    });
                    frame.stroke(&arc, round(*width, *ink));
                }
                Shape::Disc {
                    centre,
                    radius,
                    colour: ink,
                } => frame.fill(
                    &Path::circle(Point::new(centre.0, centre.1), *radius),
                    colour(*ink),
                ),
                Shape::Triangle {
                    points,
                    colour: ink,
                } => {
                    let triangle = Path::new(|triangle| {
                        triangle.move_to(Point::new(points[0].0, points[0].1));
                        triangle.line_to(Point::new(points[1].0, points[1].1));
                        triangle.line_to(Point::new(points[2].0, points[2].1));
                        triangle.close();
                    });
                    frame.fill(&triangle, colour(*ink));
                }
            }
        }
    }
}

/// Sorts shapes into layers. Within one layer Iced draws shapes first, then pictures, then text, whatever their
/// order: a shape goes one layer above whatever lies under it that Iced would draw after it.
fn layered(shapes: Vec<Shape>) -> Vec<Vec<Shape>> {
    let rank = |shape: &Shape| match shape {
        Shape::Sprite { .. } => 1,
        Shape::Text { .. } => 2,
        _ => 0,
    };
    let reaches: Vec<[f32; 4]> = shapes.iter().map(reach).collect();
    let mut on: Vec<usize> = Vec::with_capacity(shapes.len());
    for (index, shape) in shapes.iter().enumerate() {
        let [left, top, right, bottom] = reaches[index];
        let layer = (0..index)
            .filter(|&under| {
                let [l, t, r, b] = reaches[under];
                l < right && left < r && t < bottom && top < b
            })
            .map(|under| on[under] + usize::from(rank(&shapes[under]) > rank(shape)))
            .max()
            .unwrap_or(0);
        on.push(layer);
    }
    let count = on.iter().max().map_or(0, |top| top + 1);
    let mut layers = vec![Vec::new(); count];
    for (shape, layer) in shapes.into_iter().zip(on) {
        layers[layer].push(shape);
    }
    layers
}

fn round(width: f32, ink: Colour) -> Stroke<'static> {
    Stroke::default()
        .with_color(colour(ink))
        .with_width(width)
        .with_line_cap(LineCap::Round)
        .with_line_join(LineJoin::Round)
}

/// The box a shape covers, for sorting into layers. A picture counts without the clear margin its sheet leaves
/// around a key, a light or a fader cap, so that a margin reaching over the next strip does not lift that strip.
fn reach(shape: &Shape) -> [f32; 4] {
    let around = |points: &[(f32, f32)], by: f32| {
        let mut reach = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for &(x, y) in points {
            reach = [
                reach[0].min(x),
                reach[1].min(y),
                reach[2].max(x),
                reach[3].max(y),
            ];
        }
        [reach[0] - by, reach[1] - by, reach[2] + by, reach[3] + by]
    };
    match shape {
        Shape::Fill { rect, .. } => [rect.x, rect.y, rect.x + rect.w, rect.y + rect.h],
        Shape::Sprite { sheet, to, .. } => {
            let margin = match sheet {
                Sheet::Lights => 3.0,
                Sheet::Keys => 4.0,
                Sheet::FaderCap => 5.0,
                Sheet::KnobBody | Sheet::Buttons | Sheet::Icons => 0.0,
                Sheet::Steps => 3.0,
            };
            [
                to.x + margin,
                to.y + margin,
                to.x + to.w - margin,
                to.y + to.h - margin,
            ]
        }
        Shape::Text {
            text,
            size,
            at,
            anchor,
            up,
            ..
        } => {
            // No letter of these fonts is wider than five eighths of its size.
            let (long, half) = (text.chars().count() as f32 * size * 0.62, size * 0.7);
            match (up, anchor) {
                (true, _) => [at.0 - half, at.1, at.0 + half, at.1 + long],
                (false, Anchor::Middle) => [
                    at.0 - long / 2.0,
                    at.1 - half,
                    at.0 + long / 2.0,
                    at.1 + half,
                ],
                (false, Anchor::End) => [at.0 - long, at.1 - half, at.0, at.1 + half],
                (false, Anchor::Start) => [at.0, at.1 - half, at.0 + long, at.1 + half],
            }
        }
        Shape::Line { points, width, .. } => around(points, *width),
        Shape::Arc {
            centre,
            radius,
            width,
            ..
        } => around(&[*centre], radius + width),
        Shape::Disc { centre, radius, .. } => around(&[*centre], *radius),
        Shape::Triangle { points, .. } => around(points, 0.0),
    }
}

/// One canvas of the stack: a layer of the still part, or with no layer the meters, which lie on top and take
/// the pointer. Its own state is whether a fader is held, so that it knows to follow the pointer, and what the
/// pointer was last over, for the hint line.
#[derive(Debug)]
struct Strips<'a> {
    shell: &'a Shell,
    layer: Option<usize>,
}

#[derive(Debug, Default)]
struct Pointer {
    held: bool,
    over: Option<Over>,
}

/// Tells the shell when what the pointer is over changes: the hint line names the new control, or forgets the old.
fn hover(last: &mut Option<Over>, now: Option<Over>) -> Option<canvas::Action<Message>> {
    if *last == now {
        return None;
    }
    let message = match (now, last.take()) {
        (Some(over), _) => Message::Hover(over),
        (None, Some(gone)) => Message::Unhover(gone),
        (None, None) => return None,
    };
    *last = now;
    Some(canvas::Action::publish(message))
}

impl canvas::Program<Message> for Strips<'_> {
    type State = Pointer;

    fn update(
        &self,
        pointer: &mut Pointer,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let shell = self.shell;
        if self.layer.is_some() {
            return None;
        }
        if shell.editor {
            match event {
                // Iced counts the pointer as gone while it is over a child window, so a press may come without a place.
                Event::Mouse(mouse::Event::ButtonPressed(button)) => match cursor.position() {
                    Some(at) => eprintln!("shell press {button:?} at {} {}", at.x, at.y),
                    None => eprintln!("shell press {button:?} at no place"),
                },
                Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) => {
                    eprintln!("shell key {key:?}")
                }
                _ => {}
            }
        }
        match event {
            // The wheel turns a fader; elsewhere it scrolls the strips sideways.
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let at = cursor.position_in(bounds)?;
                let Some(Hit::Fader(index)) = shell.layout.hit(&shell.mixer, at.x, at.y) else {
                    return None;
                };
                let message = turn(shell, index, delta)?;
                Some(canvas::Action::publish(message).and_capture())
            }
            // Right-click on a mute light solos, on a fader puts it back to 0 dB (the keymap's light and control
            // lines).
            Event::Mouse(mouse::Event::ButtonPressed(button)) if *button != mouse::Button::Left => {
                let at = cursor.position_in(bounds)?;
                let key = button_key(*button)?;
                let message = match shell.layout.hit(&shell.mixer, at.x, at.y)? {
                    Hit::Light(index) => light_press(shell, index, key),
                    Hit::Fader(index) => control_press(shell, index, key),
                    _ => None,
                };
                Some(match message {
                    Some(message) => canvas::Action::publish(message).and_capture(),
                    None => canvas::Action::capture(),
                })
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let at = cursor.position_in(bounds)?;
                let message = match shell.layout.hit(&shell.mixer, at.x, at.y)? {
                    Hit::Fader(index) => {
                        pointer.held = true;
                        Message::Grabbed(index, shell.layout.fader_at(at.y))
                    }
                    Hit::Arm(index) => Message::Arm(index),
                    Hit::Light(index) => Message::Mute(index),
                    Hit::Select(index) => Message::Select(index),
                    Hit::Add => Message::AddTrack,
                    Hit::Unwired(_, control) => Message::Unwired(control),
                };
                Some(canvas::Action::publish(message).and_capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if pointer.held => {
                // A held fader follows the pointer past the strips too, where the scrolling area hands the
                // position on as "levitating" rather than as over the canvas.
                let at = cursor.land().position()?;
                let position = shell.layout.fader_at(at.y - bounds.y);
                Some(canvas::Action::publish(Message::Moved(position)).and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if pointer.held => {
                pointer.held = false;
                Some(canvas::Action::publish(Message::Released))
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let now = cursor
                    .position_in(bounds)
                    .and_then(|at| shell.layout.hit(&shell.mixer, at.x, at.y))
                    .map(Over::Strip);
                hover(&mut pointer.over, now)
            }
            Event::Mouse(mouse::Event::CursorLeft) => hover(&mut pointer.over, None),
            Event::Window(window::Event::RedrawRequested(now)) => shell
                .meters
                .next(*now, shell.animate)
                .map(canvas::Action::request_redraw_at),
            _ => None,
        }
    }

    fn draw(
        &self,
        _pointer: &Pointer,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let shell = self.shell;
        if let Some(layer) = self.layer {
            let cache = &shell.caches[layer];
            if shell.uncached {
                cache.clear();
            }
            return vec![cache.draw(renderer, bounds.size(), |frame| {
                shell.paint(frame, &shell.layers[layer]);
            })];
        }
        let clock = shell.animate.then(|| shell.started.elapsed().as_secs_f32());
        let mut moving = Frame::new(renderer, bounds.size());
        let now = Instant::now();
        let levels = shell
            .layout
            .meter_shapes(&shell.mixer, clock, |id| shell.meters.level(id, now));
        shell.paint(&mut moving, &levels);
        let frames = shell.frames.get() + 1;
        shell.frames.set(frames);
        if frames.is_multiple_of(60) {
            eprintln!(
                "frames {frames} after {:.2} s",
                shell.started.elapsed().as_secs_f32()
            );
        }
        vec![moving.into_geometry()]
    }
}

/// A part of the window's frame (`xyn_shell_core::chrome`).
#[derive(Debug, Clone, Copy)]
enum Part {
    /// A layer of the frame under every window: the toolbar, the browser, the status bar.
    Under(usize),
    /// The counter's figures, drawn every frame while playing.
    Counter,
    /// Draws nothing: takes the presses on the toolbar, the browser and the status bar, and follows the
    /// modifier keys for the wheel.
    Presses,
    /// Draws nothing: keeps every press, the wheel and the pointer that a window's content does not take from
    /// what lies behind the window.
    Shield(Window),
    /// A layer of a window's frame under its content.
    Back(Window, usize),
    /// A layer of a window's frame over its content: its title bar's buttons and resize corner.
    Front(Window, usize),
    /// Draws nothing: a window's title bar (moves it), its buttons, its corner (resizes it) and the presses on its
    /// frame. A press anywhere in it brings it forward once let go.
    Handle(Window),
}

/// An open window's frame, cut into layers, with a cache for each.
#[derive(Debug)]
struct Layers {
    window: Window,
    back: Vec<Vec<Shape>>,
    front: Vec<Vec<Shape>>,
    back_caches: Vec<canvas::Cache>,
    front_caches: Vec<canvas::Cache>,
}

impl Layers {
    fn of(frame: &mut chrome::Frame) -> Self {
        let back = layered(std::mem::take(&mut frame.back));
        let front = layered(std::mem::take(&mut frame.front));
        Self {
            window: frame.window.expect("a window's frame names it"),
            back_caches: back.iter().map(|_| canvas::Cache::new()).collect(),
            front_caches: front.iter().map(|_| canvas::Cache::new()).collect(),
            back,
            front,
        }
    }
}

/// How far the playlist, the channel rack and the piano roll are scrolled (the roll: none until first drawn, when
/// it goes to the notes).
#[derive(Debug)]
struct Scrolled {
    playlist: Cell<(f32, f32)>,
    rack: Cell<(f32, f32)>,
    roll: Cell<Option<(f32, f32)>>,
    /// The playlist's zoom across, and the piano roll's across and down (1 is the mockup's size).
    playlist_zoom: Cell<f32>,
    roll_zoom: Cell<(f32, f32)>,
}

impl Default for Scrolled {
    fn default() -> Self {
        Self {
            playlist: Cell::default(),
            rack: Cell::default(),
            roll: Cell::default(),
            playlist_zoom: Cell::new(1.0),
            roll_zoom: Cell::new((1.0, 1.0)),
        }
    }
}

/// How far the editors zoom out and in.
const ZOOM: (f32, f32) = (0.25, 8.0);
/// A wheel notch zooms by this much.
const ZOOM_STEP: f32 = 1.15;
/// A wheel notch on a fader or knob moves it this much of its travel, or the fine step with Ctrl.
const TURN_STEP: f32 = 0.02;
const TURN_FINE: f32 = 0.004;
/// Turns of the wheel on one fader closer together than this are one step for undo.
const WHEEL_GESTURE: Duration = Duration::from_millis(800);

/// The chord a mouse gesture makes with the modifier keys held now, for the keymap.
pub(crate) fn gesture(key: KeyName) -> Chord {
    let held = modifiers();
    Chord {
        key,
        ctrl: held.control(),
        shift: held.shift(),
        alt: held.alt(),
    }
}

/// Which way and how far the wheel turned, in notches: up or away is more. A wheel turned sideways counts too.
pub(crate) fn notches(delta: &mouse::ScrollDelta) -> f32 {
    let (x, y) = match delta {
        mouse::ScrollDelta::Lines { x, y } => (*x, *y),
        mouse::ScrollDelta::Pixels { x, y } => (x / 48.0, y / 48.0),
    };
    if y != 0.0 { y } else { x }
}

/// What a wheel turn over a fader or knob does, as the keymap's control scope binds it.
pub(crate) fn turn(shell: &Shell, index: usize, delta: &mouse::ScrollDelta) -> Option<Message> {
    // A wheel turned sideways scrolls what holds the control instead.
    let up = match delta {
        mouse::ScrollDelta::Lines { y, .. } => *y,
        mouse::ScrollDelta::Pixels { y, .. } => y / 48.0,
    };
    if up == 0.0 {
        return None;
    }
    let step = match shell
        .keys
        .target_in(scope::CONTROL, gesture(KeyName::Wheel))?
    {
        action::TURN => TURN_STEP,
        action::TURN_FINE => TURN_FINE,
        _ => return None,
    };
    Some(Message::Turn(index, up * step))
}

/// What a wheel turn over the pattern picker does, as the keymap's picker scope binds it: a turn down steps to
/// the next pattern for `view:pattern.next`, and to the one before for `view:pattern.previous`.
fn pick(shell: &Shell, delta: &mouse::ScrollDelta) -> Option<Message> {
    let up = match delta {
        mouse::ScrollDelta::Lines { y, .. } => *y,
        mouse::ScrollDelta::Pixels { y, .. } => *y,
    };
    if up == 0.0 {
        return None;
    }
    let down = if up < 0.0 { 1 } else { -1 };
    match shell
        .keys
        .target_in(scope::PICKER, gesture(KeyName::Wheel))?
    {
        action::PATTERN_NEXT => Some(Message::StepPattern(down)),
        action::PATTERN_PREVIOUS => Some(Message::StepPattern(-down)),
        _ => None,
    }
}

/// The scale that fits the 1920 by 1080 page whole in a window laid out at `size` with the page at `scale`, or
/// None if `scale` fits it already. The size is in the page's units at that scale, so the screen's own pixels are
/// the size times the scale.
fn fitted(scale: f32, size: Size) -> Option<f32> {
    if size.width <= 0.0 || size.height <= 0.0 {
        return None;
    }
    let fit = (size.width * scale / chrome::WIDTH)
        .min(size.height * scale / chrome::HEIGHT)
        .max(0.25);
    ((fit - scale).abs() > scale * 0.002).then_some(fit)
}

/// Draws nothing and fills the window: on any event it measures the window as laid out, and asks for the scale
/// that fits the page if this one does not. The window manager's own resize events are not used, since each
/// gives the size at the scale of when it was sent, which may be older than the scale it is read at: a window
/// opened and maximized at once could be left with the page small in a corner until it was resized again.
struct Gauge {
    scale: f32,
}

impl canvas::Program<Message> for Gauge {
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        _event: &Event,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        fitted(self.scale, bounds.size())
            .map(|_| canvas::Action::publish(Message::Fit(bounds.size(), self.scale)))
    }

    fn draw(
        &self,
        _state: &(),
        _renderer: &Renderer,
        _theme: &Theme,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        Vec::new()
    }
}

/// What a right or middle press on a fader or knob does.
pub(crate) fn control_press(shell: &Shell, index: usize, key: KeyName) -> Option<Message> {
    (shell.keys.target_in(scope::CONTROL, gesture(key)) == Some(action::RESET))
        .then_some(Message::Reset(index))
}

/// What a right press on a mute light does.
pub(crate) fn light_press(shell: &Shell, index: usize, key: KeyName) -> Option<Message> {
    (shell.keys.target_in(scope::LIGHT, gesture(key)) == Some(action::SOLO))
        .then_some(Message::Solo(index))
}

/// The key of a mouse button, for the keymap.
pub(crate) fn button_key(button: mouse::Button) -> Option<KeyName> {
    match button {
        mouse::Button::Right => Some(KeyName::RightClick),
        mouse::Button::Middle => Some(KeyName::MiddleClick),
        _ => None,
    }
}

/// Two presses on a title bar closer than this fill the workspace.
const DOUBLE: Duration = Duration::from_millis(350);

/// The strips' scrolling area, by name, so that it keeps its place when the mixer is brought forward.
const STRIPS_SCROLL: &str = "xyn-strips";

thread_local! {
    /// The modifier keys held, for the wheel and the presses.
    static MODIFIERS: Cell<keyboard::Modifiers> = const { Cell::new(keyboard::Modifiers::empty()) };
}

/// The modifier keys held now.
pub(crate) fn modifiers() -> keyboard::Modifiers {
    MODIFIERS.with(Cell::get)
}

struct Framed<'a> {
    shell: &'a Shell,
    part: Part,
}

/// A part's own state: what the pointer was last over, for the hint line, and whether a press began in its window
/// (`Part::Handle`), to bring it forward when let go.
#[derive(Debug, Default)]
struct FrameState {
    over: Option<Over>,
    pressed: bool,
}

impl canvas::Program<Message> for Framed<'_> {
    type State = FrameState;

    fn update(
        &self,
        state: &mut FrameState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let shell = self.shell;
        match (self.part, event) {
            (Part::Presses, Event::Keyboard(keyboard::Event::ModifiersChanged(held))) => {
                MODIFIERS.with(|modifiers| modifiers.set(*held));
                None
            }
            (Part::Presses, Event::Mouse(mouse::Event::CursorMoved { .. })) => {
                let now = cursor
                    .position_in(bounds)
                    .and_then(|at| shell.chrome.over(at.x, at.y))
                    .map(Over::Bar);
                hover(&mut state.over, now)
            }
            (Part::Presses, Event::Mouse(mouse::Event::WheelScrolled { delta })) => {
                let at = cursor.position_in(bounds)?;
                (shell.chrome.over(at.x, at.y)? == Button::Picker)
                    .then(|| pick(shell, delta))
                    .flatten()
                    .map(|message| canvas::Action::publish(message).and_capture())
            }
            (Part::Presses, Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))) => {
                let at = cursor.position_in(bounds)?;
                let message = press(shell.chrome.press(at.x, at.y)?);
                Some(canvas::Action::publish(message).and_capture())
            }
            (Part::Counter, Event::Window(window::Event::RedrawRequested(now))) => shell
                .transport
                .playing
                .then(|| canvas::Action::request_redraw_at(*now + FRAME)),
            (
                Part::Shield(window),
                // A release is let through: a drag begun in a window behind (a fader, a knob, a note) ends wherever the
                // button is let go.
                Event::Mouse(mouse::Event::ButtonPressed(_) | mouse::Event::WheelScrolled { .. }),
            ) => {
                let at = cursor.position_in(bounds)?;
                let frame = shell.windows.frame(window);
                frame.holds(at.x, at.y).then(canvas::Action::capture)
            }
            (Part::Shield(window), Event::Mouse(mouse::Event::CursorMoved { .. })) => {
                // Over the window but on nothing of its content: its frame's keys, or nothing.
                let now = cursor
                    .position_in(bounds)
                    .filter(|at| shell.windows.frame(window).holds(at.x, at.y))
                    .and_then(|at| shell.chrome.over(at.x, at.y))
                    .map(Over::Bar);
                hover(&mut state.over, now)
            }
            (Part::Handle(window), event) => handle(shell, window, state, event, bounds, cursor),
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        _state: &FrameState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        let Some(at) = cursor.position_in(bounds) else {
            return mouse::Interaction::None;
        };
        match self.part {
            // What lies behind a window does not see the pointer over it.
            Part::Shield(window) if self.shell.windows.frame(window).holds(at.x, at.y) => {
                mouse::Interaction::Idle
            }
            Part::Handle(window) => match self.shell.windows.dragging() {
                Some(drag) if drag.window() == window => match drag {
                    xyn_shell_core::windows::Drag::Move { .. } => mouse::Interaction::Grabbing,
                    xyn_shell_core::windows::Drag::Resize { .. } => {
                        mouse::Interaction::ResizingDiagonallyDown
                    }
                },
                Some(_) => mouse::Interaction::None,
                None => match self.shell.windows.hit(at.x, at.y) {
                    Some((hit, Zone::Grip)) if hit == window => {
                        mouse::Interaction::ResizingDiagonallyDown
                    }
                    Some((hit, Zone::Close | Zone::Maximize)) if hit == window => {
                        mouse::Interaction::Pointer
                    }
                    _ => mouse::Interaction::None,
                },
            },
            _ => mouse::Interaction::None,
        }
    }

    fn draw(
        &self,
        _state: &FrameState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let shell = self.shell;
        let (cache, shapes) = match self.part {
            Part::Under(layer) => (&shell.under_caches[layer], &shell.under[layer]),
            Part::Back(window, layer) => {
                let Some(layers) = shell.layers(window) else {
                    return Vec::new();
                };
                (&layers.back_caches[layer], &layers.back[layer])
            }
            Part::Front(window, layer) => {
                let Some(layers) = shell.layers(window) else {
                    return Vec::new();
                };
                (&layers.front_caches[layer], &layers.front[layer])
            }
            Part::Presses | Part::Shield(_) | Part::Handle(_) => return Vec::new(),
            Part::Counter => {
                let mut frame = Frame::new(renderer, bounds.size());
                let words = Transport::clock(
                    shell.playhead(),
                    shell.arrangement.beats_per_bar,
                    shell.arrangement.beat_ticks,
                );
                shell.paint(&mut frame, &[chrome::counter(&words)]);
                return vec![frame.into_geometry()];
            }
        };
        if shell.uncached {
            cache.clear();
        }
        vec![cache.draw(renderer, bounds.size(), |frame| shell.paint(frame, shapes))]
    }
}

/// The message for a press on the frame.
fn press(press: Press) -> Message {
    match press {
        Press::Play => Message::Play,
        Press::Stop => Message::Stop,
        Press::Record => Message::Record,
        Press::RestartEngine => Message::RestartEngine,
        Press::Show(window) => Message::Show(window),
        Press::Browser => Message::Browser,
        Press::Settings => Message::Settings(settings::Message::Open(settings::Tab::Audio)),
        Press::Tell(words) => Message::Told(words),
        Press::Pattern => Message::PatternMode,
        Press::Song => Message::SongMode,
    }
}

/// What a window's handle does with an event: moves and resizes it by its title bar and corner, presses its
/// buttons and its frame's keys, and brings it forward when a press in it is let go.
fn handle(
    shell: &Shell,
    window: Window,
    state: &mut FrameState,
    event: &Event,
    bounds: Rectangle,
    cursor: mouse::Cursor,
) -> Option<canvas::Action<Message>> {
    let dragging = shell
        .windows
        .dragging()
        .is_some_and(|drag| drag.window() == window);
    match event {
        Event::Mouse(mouse::Event::CursorMoved { .. }) if dragging => {
            // The pointer may leave the page while it drags; it is still followed.
            let at = cursor.land().position()?;
            Some(
                canvas::Action::publish(Message::WindowDrag(at.x - bounds.x, at.y - bounds.y))
                    .and_capture(),
            )
        }
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if dragging => {
            state.pressed = false;
            Some(canvas::Action::publish(Message::WindowRelease).and_capture())
        }
        Event::Mouse(mouse::Event::ButtonPressed(button)) => {
            let at = cursor.position_in(bounds)?;
            let (hit, zone) = shell.windows.hit(at.x, at.y)?;
            if hit != window {
                return None;
            }
            state.pressed = shell.windows.front() != Some(window);
            // A right-click on a rack's channel button opens its settings in front; the rack stays behind them.
            if window == Window::ChannelRack && *button == mouse::Button::Right {
                let content = chrome::content(window, shell.windows.frame(window));
                let spot = shell.rack.spot(
                    shell.rack_view(content.w, content.h),
                    at.x - content.x,
                    at.y - content.y,
                );
                if matches!(spot, Some(xyn_shell_core::rack::Spot::Choose(_))) {
                    state.pressed = false;
                }
            }
            if *button != mouse::Button::Left {
                return None;
            }
            // The title bar's buttons and the resize corner come before anything drawn under them.
            if matches!(zone, Zone::Close | Zone::Maximize | Zone::Grip) {
                state.pressed = false;
                return Some(
                    canvas::Action::publish(Message::WindowPress(at.x, at.y)).and_capture(),
                );
            }
            if let Some(press) = shell
                .chrome
                .frame(window)
                .and_then(|_| shell.chrome.press(at.x, at.y))
            {
                return Some(canvas::Action::publish(self::press(press)).and_capture());
            }
            let on_control = |at: Point| match window {
                // The rack's header is its title bar, but its swing slider is pressed, not dragged.
                Window::ChannelRack => {
                    let content = chrome::content(window, shell.windows.frame(window));
                    shell
                        .rack
                        .spot(
                            shell.rack_view(content.w, content.h),
                            at.x - content.x,
                            at.y - content.y,
                        )
                        .is_some()
                }
                // So are the piano roll's tools and snap.
                Window::PianoRoll => {
                    let content = chrome::content(window, shell.windows.frame(window));
                    let view = editors::roll_view(shell, content.w, content.h);
                    shell
                        .sheet
                        .spot(&shell.roll, view, at.x - content.x, at.y - content.y)
                        .is_some()
                }
                // The channel settings' close key is on its title bar.
                Window::Channel => {
                    let frame = shell.windows.frame(window);
                    shell.channel.as_ref().is_some_and(|open| {
                        open.hit(at.x - frame.x, at.y - frame.y)
                            != Some(xyn_shell_core::channel::Hit::Title)
                    })
                }
                // Settings' Refresh and Close keys are at the right of its title row.
                Window::Settings => {
                    let frame = shell.windows.frame(window);
                    at.x > frame.x + frame.w - xyn_shell_core::windows::SETTINGS_KEYS
                }
                _ => false,
            };
            match zone {
                Zone::Title if on_control(at) => None,
                Zone::Title | Zone::Close | Zone::Maximize | Zone::Grip => {
                    state.pressed = false;
                    Some(canvas::Action::publish(Message::WindowPress(at.x, at.y)).and_capture())
                }
                Zone::Body => None,
            }
        }
        Event::Mouse(mouse::Event::ButtonReleased(_)) if state.pressed => {
            state.pressed = false;
            Some(canvas::Action::publish(Message::Focus(window)))
        }
        Event::Mouse(mouse::Event::CursorMoved { .. }) => {
            let at = cursor.position_in(bounds);
            let now = at
                .filter(|at| {
                    shell
                        .windows
                        .hit(at.x, at.y)
                        .is_some_and(|(hit, _)| hit == window)
                })
                .and_then(|at| shell.chrome.over(at.x, at.y))
                .map(Over::Bar);
            // Only the window's own frame keys: its content names its own controls.
            if now.is_none() && state.over.is_none() {
                return None;
            }
            hover(&mut state.over, now)
        }
        _ => None,
    }
}

/// The playlist's canvas. Its own state is how far it is scrolled, and what the pointer was last over.
#[derive(Debug)]
struct Playlist<'a> {
    shell: &'a Shell,
}

impl Playlist<'_> {
    fn view(&self, bounds: Rectangle) -> View {
        let scrolled = self.shell.scrolled.playlist.get();
        View {
            left: scrolled.0,
            top: scrolled.1,
            width: bounds.width,
            height: bounds.height,
        }
        .clamped(&self.shell.arrangement)
    }

    /// What the pointer is on, as a press there would find it: the hint line and a press ask the same question.
    fn under(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<Spot> {
        let at = cursor.position_in(bounds)?;
        let view = self.view(bounds);
        self.shell
            .arrangement
            .spot(&self.shell.mixer, view, at.x, at.y)
    }
}

impl canvas::Program<Message> for Playlist<'_> {
    type State = Option<Over>;

    fn update(
        &self,
        over: &mut Option<Over>,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let shell = self.shell;
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                hover(over, self.under(bounds, cursor).map(Over::Lane))
            }
            Event::Mouse(mouse::Event::CursorLeft) => hover(over, None),
            Event::Mouse(mouse::Event::ButtonPressed(button)) if *button != mouse::Button::Left => {
                let key = button_key(*button)?;
                let message = match self.under(bounds, cursor)? {
                    Spot::Light(index) => light_press(shell, index, key),
                    Spot::Clip(_)
                        if shell.keys.target_in(scope::PLAYLIST, gesture(key))
                            == Some(action::DELETE) =>
                    {
                        Some(Message::Told("Removing a clip has no engine call yet"))
                    }
                    _ => None,
                }?;
                Some(canvas::Action::publish(message).and_capture())
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let message = match self.under(bounds, cursor)? {
                    Spot::Seek(tick) => Message::Seek(tick),
                    Spot::Light(index) => Message::Mute(index),
                    Spot::Arm(index) => Message::Arm(index),
                    Spot::Select(index) | Spot::Clip(index) => Message::Select(index),
                    Spot::Place(index, tick) => Message::Place(index, tick),
                    Spot::Add => Message::AddTrack,
                };
                Some(canvas::Action::publish(message).and_capture())
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let at = cursor.position_in(bounds)?;
                let (x, y) = match delta {
                    mouse::ScrollDelta::Lines { x, y } => (x * 48.0, y * 48.0),
                    mouse::ScrollDelta::Pixels { x, y } => (*x, *y),
                };
                // What the wheel does is the keymap's: it scrolls the rows, with Shift the bars, with Ctrl it zooms.
                let (x, y) = match shell
                    .keys
                    .target_in(scope::PLAYLIST, gesture(KeyName::Wheel))
                {
                    Some(action::ZOOM_X) => {
                        let factor = ZOOM_STEP.powf(notches(delta));
                        return Some(
                            canvas::Action::publish(Message::Zoom(
                                Window::Playlist,
                                factor,
                                1.0,
                                at.x,
                                at.y,
                            ))
                            .and_capture(),
                        );
                    }
                    Some(action::SCROLL_X) => (y + x, 0.0),
                    Some(action::SCROLL_Y) => (x, y),
                    _ => return Some(canvas::Action::capture()),
                };
                let was = self.view(bounds);
                let view = View {
                    left: was.left - x,
                    top: was.top - y,
                    ..was
                }
                .clamped(&shell.arrangement);
                shell.scrolled.playlist.set((view.left, view.top));
                // The pointer stays, the playlist moves under it: the hint line names what is there now.
                let now = self.under(bounds, cursor).map(Over::Lane);
                Some(
                    hover(over, now)
                        .unwrap_or_else(canvas::Action::request_redraw)
                        .and_capture(),
                )
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                // A change under a resting pointer (a pattern placed, a track added elsewhere) changes what a
                // press there does: the hint line follows it.
                let under = self.under(bounds, cursor).map(Over::Lane);
                if let Some(changed) = hover(over, under) {
                    return Some(changed);
                }
                shell
                    .transport
                    .playing
                    .then(|| canvas::Action::request_redraw_at(*now + FRAME))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _over: &Option<Over>,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let shell = self.shell;
        let view = self.view(bounds);
        if shell.cached_view.replace(view) != view || shell.uncached {
            shell.playlist_cache.clear();
        }
        let still = shell.playlist_cache.draw(renderer, bounds.size(), |frame| {
            frame.with_clip(Rectangle::with_size(bounds.size()), |frame| {
                shell.paint(frame, &shell.arrangement.still(&shell.mixer, view));
            });
        });
        let mut moving = Frame::new(renderer, bounds.size());
        moving.with_clip(Rectangle::with_size(bounds.size()), |frame| {
            shell.paint(frame, &shell.arrangement.playhead(view, shell.playhead()));
        });
        vec![still, moving.into_geometry()]
    }
}

fn theme() -> Theme {
    let design = Design::get();
    Theme::custom(
        "Xyn",
        iced::theme::Palette {
            background: colour(design.base),
            text: colour(design.text),
            primary: colour(design.accent),
            success: colour(design.play),
            warning: colour(design.meter_mid),
            danger: colour(design.record),
        },
    )
}

/// How long the shell waits for the control service at start: `xynd` may still be opening the engine.
const WAIT: Duration = Duration::from_secs(10);

const USAGE: &str = "usage: xyn-shell [--socket PATH | --demo]";

/// Where the shell keeps its settings: `$XDG_CONFIG_HOME/xyn`, or `~/.config/xyn`.
fn config_dir() -> Option<std::path::PathBuf> {
    // The tests never read or write the person's own arrangement.
    if cfg!(test) {
        return None;
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
        })
        .map(|dir| dir.join("xyn"))
}

/// The control service's socket, where the `xyn` command line looks for it too.
fn default_socket() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(|dir| std::path::PathBuf::from(dir).join("xyn/control.sock"))
}

/// The service's project, asked for again every half second until it answers or `WAIT` has passed.
fn attach(socket: std::path::PathBuf) -> Mixer {
    let started = Instant::now();
    loop {
        match Mixer::attach(Desk::connect(&socket)) {
            Ok(mixer) => return mixer,
            Err(refusal) if started.elapsed() >= WAIT => {
                eprintln!(
                    "the shell cannot open the service's project: {}",
                    refusal.message
                );
                std::process::exit(1);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(500)),
        }
    }
}

fn main() -> iced::Result {
    let mut args = std::env::args().skip(1);
    let mixer = match (args.next().as_deref(), args.next(), args.next()) {
        (Some("--socket"), Some(path), None) => {
            // The service's own socket, named on the command line, is still the service Settings restarts.
            let path = std::path::PathBuf::from(path);
            if default_socket().is_some_and(|own| own == path) {
                ON_SERVICE.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            attach(path)
        }
        (Some("--demo"), None, None) => Mixer::demo(),
        (None, None, None) => match default_socket() {
            Some(socket) => {
                ON_SERVICE.store(true, std::sync::atomic::Ordering::Relaxed);
                attach(socket)
            }
            None => {
                eprintln!("set XDG_RUNTIME_DIR or pass --socket PATH\n{USAGE}");
                std::process::exit(2);
            }
        },
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    if let Ok(mut opened) = OPENED.lock() {
        *opened = Some(mixer);
    }
    let mut app = iced::application(Shell::new, Shell::update, Shell::view)
        .title("XynOS")
        .theme(|_: &Shell| theme())
        .subscription(Shell::subscription)
        .scale_factor(|shell: &Shell| shell.scale)
        .window(window::Settings {
            size: chrome_size(),
            min_size: Some(LEAST),
            maximized: true,
            resizable: true,
            ..window::Settings::default()
        });
    for file in fonts() {
        app = app.font(file);
    }
    app.run()
}

#[cfg(test)]
mod tests {
    use iced_test::Simulator;
    use serde_json::json;
    use xyn_control::unix::LocalListener;
    use xyn_shell_core::mixer::seed_with;
    use xyn_shell_core::paint::Column;

    use super::*;

    /// The stand-in control service, seeded with the demo, in a thread; its socket.
    fn service(name: &str) -> std::path::PathBuf {
        let directory =
            std::env::temp_dir().join(format!("xyn-shell-{}-{name}", std::process::id()));
        let listener = LocalListener::bind(&directory).unwrap();
        let socket = listener.path().to_owned();
        std::thread::spawn(move || {
            let mut desk = Desk::new();
            seed_with(&mut desk, false);
            desk.begin_here().unwrap();
            panic!("the service stopped: {}", desk.serve(&listener));
        });
        socket
    }

    fn redraw(shell: &Shell, now: Instant) -> (bool, bool) {
        use iced::widget::canvas::Program;
        let event = Event::Window(window::Event::RedrawRequested(now));
        let bounds = Rectangle::with_size(chrome_size());
        let cursor = mouse::Cursor::Unavailable;
        let counter = Framed {
            shell,
            part: Part::Counter,
        }
        .update(&mut FrameState::default(), &event, bounds, cursor);
        let strips =
            Strips { shell, layer: None }.update(&mut Pointer::default(), &event, bounds, cursor);
        (counter.is_some(), strips.is_some())
    }

    #[test]
    fn a_stopped_linked_shell_sleeps_after_the_meters_settle() {
        let mut shell = Shell::with(Mixer::attach(Desk::connect(service("settle"))).unwrap());
        shell.animate = false;
        let id = shell.mixer.strips()[0].id.clone();
        let _ = shell.update(Message::Meters(HashMap::from([(id, 1.0)])));
        let now = Instant::now();
        assert_eq!(redraw(&shell, now), (false, true));
        // Well past both the release and the former counter poll deadline.
        assert_eq!(redraw(&shell, now + 4 * POLL), (false, false));
    }

    #[test]
    fn fresh_meter_levels_wake_the_stopped_mixer() {
        let mut shell = Shell::with(Mixer::attach(Desk::connect(service("wake"))).unwrap());
        shell.animate = false;
        let id = shell.mixer.strips()[0].id.clone();
        assert_eq!(redraw(&shell, Instant::now()), (false, false));
        let _ = shell.update(Message::Meters(HashMap::from([(id.clone(), 0.75)])));
        let now = Instant::now();
        assert!(shell.meters.level(&id, now).unwrap() > 0.0);
        assert_eq!(redraw(&shell, now), (false, true));
        let _ = shell.update(Message::Play);
        assert_eq!(redraw(&shell, Instant::now() + 4 * POLL), (true, false));
    }

    #[test]
    fn an_undo_that_takes_back_a_track_made_elsewhere_gives_a_new_layout() {
        let socket = service("undo");
        let mut shell = Shell::with(Mixer::attach(Desk::connect(&socket)).unwrap());
        let made = Desk::connect(&socket).send(
            "track.create",
            json!({"trackId": "0d1c5d3e-5a4b-4e61-9d0a-6f1f2b3c4d5e", "name": "Vox", "kind": "audio"}),
        );
        assert_eq!(made.status, xyn_protocol::Status::Applied);
        let _ = shell.update(Message::Poll);
        assert_eq!(shell.mixer.strips().len(), 16);
        assert_eq!(shell.layout.size(), Layout::of(&shell.mixer).size());
        // The service's last step is the other client's track: Undo from the shell takes it back.
        let _ = shell.update(Message::Undo);
        assert_eq!(shell.mixer.strips().len(), 15);
        assert_eq!(shell.layout.size(), Layout::of(&shell.mixer).size());
        assert!(!shell.layers.is_empty());
    }

    #[test]
    fn a_held_fader_stays_on_its_track_when_a_strip_before_it_goes() {
        let socket = service("drag");
        let mut shell = Shell::with(Mixer::attach(Desk::connect(&socket)).unwrap());
        let name = |shell: &Shell, index: usize| shell.mixer.strips()[index].held.name.clone();
        assert_eq!(
            (name(&shell, 2), name(&shell, 3), name(&shell, 4)),
            ("Kick".into(), "Clap".into(), "Hat".into())
        );
        let (kick, hat) = (
            shell.mixer.strips()[2].id.clone(),
            shell.mixer.strips()[4].held.gain_db,
        );
        let _ = shell.update(Message::Grabbed(3, 0.5));
        // Kick plays into the Drums bus: its routes go first, as the session asks.
        let routes: Vec<String> = shell.mixer.project()["routes"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, route)| route["source"]["trackId"] == json!(kick))
            .map(|(id, _)| id.clone())
            .collect();
        for route in routes {
            let gone = Desk::connect(&socket).send("route.disconnect", json!({"routeId": route}));
            assert_eq!(
                gone.status,
                xyn_protocol::Status::Applied,
                "{:?}",
                gone.error
            );
        }
        let removed = Desk::connect(&socket).send("track.remove", json!({"trackId": kick}));
        assert_eq!(
            removed.status,
            xyn_protocol::Status::Applied,
            "{:?}",
            removed.error
        );
        let _ = shell.update(Message::Poll);
        assert_eq!(name(&shell, 3), "Hat", "Clap is one strip to the left now");
        let _ = shell.update(Message::Moved(0.25));
        let _ = shell.update(Message::Released);
        assert_eq!(name(&shell, 2), "Clap");
        assert_eq!(
            shell.mixer.strips()[2].held.gain_db,
            -12.0,
            "the drag moved Clap"
        );
        assert_eq!(
            shell.mixer.strips()[3].held.gain_db,
            hat,
            "and left Hat as it was"
        );
    }

    /// What a canvas published, less the hint line's messages, which every move of the pointer may send.
    fn acts(sent: Vec<Message>) -> Vec<Message> {
        sent.into_iter()
            .filter(|message| {
                !matches!(
                    message,
                    Message::Hover(_) | Message::Unhover(_) | Message::StripsScrolled(_)
                )
            })
            .collect()
    }

    fn settings() -> iced::Settings {
        iced::Settings {
            fonts: fonts().into_iter().map(Into::into).collect(),
            ..iced::Settings::default()
        }
    }

    fn press() -> Option<Event> {
        Some(Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        )))
    }

    fn release() -> Option<Event> {
        Some(Event::Mouse(mouse::Event::ButtonReleased(
            mouse::Button::Left,
        )))
    }

    /// Moves the pointer over the strips as a window would, with a press or a release at each stop if one is
    /// given, and then hands what the canvas published to the shell.
    fn act(shell: &mut Shell, stops: &[(f32, f32, Option<Event>)]) -> Vec<Message> {
        let (wide, high) = shell.layout.size();
        let mut ui = Simulator::with_size(settings(), Size::new(wide, high), shell.strips());
        for (x, y, event) in stops {
            let at = Point::new(*x, *y);
            ui.point_at(at);
            let moved = Event::Mouse(mouse::Event::CursorMoved { position: at });
            let _ = ui.simulate(std::iter::once(moved).chain(event.clone()));
        }
        let sent: Vec<Message> = ui.into_messages().collect();
        for message in &sent {
            let _ = shell.update(message.clone());
        }
        acts(sent)
    }

    #[test]
    fn the_rack_and_the_mixer_keep_presses_from_what_lies_under_them() {
        let mut shell = Shell::with(Mixer::demo_without_clips());
        let _ = shell.update(Message::Show(Window::ChannelRack));
        let tracks = shell.mixer.strips().len();
        let mut sent = Vec::new();
        for (at, button) in [
            // The rack's foot and its right button, over the playlist's rows.
            (Point::new(545.0, 1040.0), mouse::Button::Right),
            (Point::new(1000.0, 1040.0), mouse::Button::Left),
            // The mixer's title bar, over the playlist's lanes.
            (Point::new(1500.0, 676.0), mouse::Button::Right),
        ] {
            let mut ui = Simulator::with_size(settings(), chrome_size(), shell.view());
            ui.point_at(at);
            let _ = ui.simulate([
                Event::Mouse(mouse::Event::CursorMoved { position: at }),
                Event::Mouse(mouse::Event::ButtonPressed(button)),
            ]);
            sent.extend(acts(ui.into_messages().collect()));
        }
        assert!(sent.is_empty(), "{sent:?}");
        assert_eq!(shell.mixer.strips().len(), tracks);
    }

    /// Moves the pointer over the whole window and sends these events there, then hands what was published to the
    /// shell.
    fn act_on_window(shell: &mut Shell, at: Point, events: &[Event]) -> Vec<Message> {
        let mut ui = Simulator::with_size(settings(), chrome_size(), shell.view());
        ui.point_at(at);
        let _ = ui.simulate(
            std::iter::once(Event::Mouse(mouse::Event::CursorMoved { position: at }))
                .chain(events.iter().cloned()),
        );
        let sent: Vec<Message> = ui.into_messages().collect();
        for message in &sent {
            let _ = shell.update(message.clone());
        }
        acts(sent)
    }

    fn hold(modifiers: keyboard::Modifiers) {
        MODIFIERS.with(|held| held.set(modifiers));
    }

    fn wheel(lines: f32) -> Event {
        Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: lines },
        })
    }

    #[test]
    fn windows_move_by_their_title_bars_and_the_f_keys_open_and_close_them() {
        let mut shell = Shell::with(Mixer::demo_without_clips());
        let mixer = shell.windows.frame(Window::Mixer);
        let grab = Point::new(mixer.x + 400.0, mixer.y + 14.0);
        let sent = act_on_window(&mut shell, grab, &[press().unwrap()]);
        assert_eq!(sent, [Message::WindowPress(grab.x, grab.y)]);
        let to = Point::new(grab.x - 300.0, grab.y - 400.0);
        let sent = act_on_window(&mut shell, to, &[release().unwrap()]);
        assert_eq!(
            sent,
            [Message::WindowDrag(to.x, to.y), Message::WindowRelease]
        );
        let moved = shell.windows.frame(Window::Mixer);
        assert_eq!((moved.x, moved.y), (mixer.x - 300.0, mixer.y - 400.0));
        // The strips went with it: a press on its title bar's new place is on the mixer, not the playlist.
        assert_eq!(
            chrome::content(Window::Mixer, moved).x,
            chrome::STRIPS.x - 300.0
        );
        // F9: the mixer is in front, so it closes; again, it opens in front.
        let f9 = Chord::parse("F9").unwrap();
        let _ = shell.update(Message::Key(f9));
        assert!(!shell.windows.is_open(Window::Mixer));
        assert!(shell.layers(Window::Mixer).is_none());
        let _ = shell.update(Message::Key(f9));
        assert_eq!(shell.windows.front(), Some(Window::Mixer));
        // A press in the playlist's body (clear of the mixer, moved up) brings it forward when let go.
        let body = Point::new(1800.0, 200.0);
        let sent = act_on_window(
            &mut shell,
            body,
            &[
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)),
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Middle)),
            ],
        );
        assert_eq!(sent, [Message::Focus(Window::Playlist)]);
        assert_eq!(shell.windows.front(), Some(Window::Playlist));
        // F12 closes them all; Ctrl+Shift+H puts them back.
        let _ = shell.update(Message::Key(Chord::parse("F12").unwrap()));
        assert_eq!(shell.windows.front(), None);
        let _ = shell.update(Message::Key(Chord::parse("Ctrl+Shift+H").unwrap()));
        assert_eq!(shell.windows, Windows::new());
    }

    #[test]
    fn the_wheel_turns_faders_and_zooms_and_right_click_solos_and_resets() {
        let mut shell = Shell::with(Mixer::demo_without_clips());
        let strips = chrome::content(Window::Mixer, shell.windows.frame(Window::Mixer));
        let (wide, high) = shell.layout.size();
        // A fader of a track, found as a press would find it.
        let (index, x, y) = (0..wide as u32)
            .step_by(2)
            .flat_map(|x| {
                (0..high as u32)
                    .step_by(4)
                    .map(move |y| (x as f32, y as f32))
            })
            .filter(|&(x, _)| x < strips.w)
            .find_map(|(x, y)| match shell.layout.hit(&shell.mixer, x, y) {
                Some(Hit::Fader(index))
                    if matches!(
                        shell.mixer.strips()[index].look.kind,
                        xyn_shell_core::mixer::Kind::Instrument
                            | xyn_shell_core::mixer::Kind::Audio
                    ) =>
                {
                    Some((index, x, y))
                }
                _ => None,
            })
            .expect("a track's fader is in sight");
        let at = Point::new(strips.x + x, strips.y + y);
        let from = db_to_fader(shell.mixer.strips()[index].held.gain_db);
        hold(keyboard::Modifiers::empty());
        let sent = act_on_window(&mut shell, at, &[wheel(1.0), wheel(1.0)]);
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert!(matches!(sent[0], Message::Turn(i, by) if i == index && by > 0.0));
        let up = db_to_fader(shell.mixer.strips()[index].held.gain_db);
        assert!((up - (from + 2.0 * TURN_STEP)).abs() < 0.01, "{from} {up}");
        // Two notches close together are one step for undo.
        let _ = shell.update(Message::Undo);
        assert!((db_to_fader(shell.mixer.strips()[index].held.gain_db) - from).abs() < 0.01);
        // With Ctrl, fine steps.
        hold(keyboard::Modifiers::CTRL);
        let sent = act_on_window(&mut shell, at, &[wheel(1.0)]);
        assert!(matches!(sent[..], [Message::Turn(_, by)] if (by - TURN_FINE).abs() < 1e-6));
        hold(keyboard::Modifiers::empty());
        // Right-click puts it back to 0 dB.
        let sent = act_on_window(
            &mut shell,
            at,
            &[Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Right,
            ))],
        );
        assert_eq!(sent, [Message::Reset(index)]);
        assert_eq!(shell.mixer.strips()[index].held.gain_db, 0.0);
        // Ctrl and the wheel over the playlist zoom it about the pointer; the wheel alone scrolls it.
        let lanes = Point::new(1500.0, 300.0);
        hold(keyboard::Modifiers::CTRL);
        let sent = act_on_window(&mut shell, lanes, &[wheel(2.0)]);
        hold(keyboard::Modifiers::empty());
        assert!(
            matches!(sent[..], [Message::Zoom(Window::Playlist, factor, _, _, _)] if factor > 1.0)
        );
        assert!(shell.arrangement.zoom > 1.0);
        assert!(shell.arrangement.bar_width() > BAR_WIDTH);
        // Solo: a right-click on a mute light mutes the other tracks.
        let _ = shell.update(Message::Solo(index));
        let heard: Vec<bool> = shell
            .mixer
            .strips()
            .iter()
            .filter(|strip| {
                matches!(
                    strip.look.kind,
                    xyn_shell_core::mixer::Kind::Instrument | xyn_shell_core::mixer::Kind::Audio
                )
            })
            .map(|strip| !strip.held.muted)
            .collect();
        assert_eq!(heard.iter().filter(|heard| **heard).count(), 1);
    }

    #[test]
    fn the_frame_plays_and_keeps_presses_on_the_mixer_from_the_playlist() {
        let mut shell = Shell::new();
        let size = chrome_size();
        let mut sent = Vec::new();
        for at in [
            Point::new(412.0, 43.0),
            // An empty part of the mixer's title bar, over the playlist's lanes.
            Point::new(1500.0, 676.0),
        ] {
            let mut ui = Simulator::with_size(settings(), size, shell.view());
            ui.point_at(at);
            let _ = ui.simulate([
                Event::Mouse(mouse::Event::CursorMoved { position: at }),
                press().unwrap(),
            ]);
            sent.extend(ui.into_messages());
        }
        assert_eq!(
            acts(sent),
            [Message::Play, Message::WindowPress(1500.0, 676.0)]
        );
        let _ = shell.update(Message::Play);
        assert!(shell.transport.playing);
    }

    /// Presses the playlist, in a view of the given size, and hands what it published to the shell.
    fn press_playlist(shell: &mut Shell, size: Size, x: f32, y: f32) -> Vec<Message> {
        let playlist = Canvas::new(Playlist { shell })
            .width(Length::Fill)
            .height(Length::Fill);
        let mut ui = Simulator::with_size(settings(), size, playlist);
        let at = Point::new(x, y);
        ui.point_at(at);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
            press().unwrap(),
        ]);
        let sent: Vec<Message> = ui.into_messages().collect();
        for message in &sent {
            let _ = shell.update(message.clone());
        }
        acts(sent)
    }

    #[test]
    fn the_playlist_places_patterns_moves_the_playhead_and_mutes() {
        use xyn_shell_core::playlist::{ARM_AT, BAR_WIDTH, HEAD, KEYS_AT, LIGHT_AT, ROW, RULER};
        let socket = service("playlist");
        let mut shell = Shell::with(Mixer::attach(Desk::connect(&socket)).unwrap());
        let size = Size::new(1200.0, 600.0);
        let row_of = |shell: &Shell, name: &str| {
            shell
                .arrangement
                .rows
                .iter()
                .position(|&index| shell.mixer.strips()[index].held.name == name)
                .unwrap()
        };
        // Kick's row, the third bar: the project has no patterns, so one is made and placed there.
        let kick = row_of(&shell, "Kick");
        let middle = RULER + kick as f32 * ROW + ROW / 2.0;
        let sent = press_playlist(&mut shell, size, HEAD + 2.5 * BAR_WIDTH, middle);
        let index = shell.arrangement.rows[kick];
        assert_eq!(sent, [Message::Place(index, 2 * 3840)]);
        assert_eq!(shell.mixer.status(), "The session applied the last change");
        let blocks: Vec<_> = shell
            .arrangement
            .blocks
            .iter()
            .map(|block| (block.row, block.start, block.length))
            .collect();
        assert_eq!(blocks, [(kick, 2 * 3840, 3840)]);
        assert!(
            shell.arrangement.blocks[0].marks.is_empty(),
            "a new pattern is empty: the shell writes no steps of its own"
        );
        // The same pattern again, a bar later; a press on the clip itself only selects the track.
        let _ = press_playlist(&mut shell, size, HEAD + 3.5 * BAR_WIDTH, middle);
        assert_eq!(shell.arrangement.blocks.len(), 2);
        let patterns = shell.mixer.project()["patterns"].as_object().unwrap().len();
        assert_eq!(patterns, 1, "the brush keeps the pattern");
        assert_eq!(
            press_playlist(&mut shell, size, HEAD + 2.5 * BAR_WIDTH, middle),
            [Message::Select(index)]
        );
        assert_eq!(shell.arrangement.blocks.len(), 2);
        // The ruler moves the playhead, to the nearest beat.
        let sent = press_playlist(&mut shell, size, HEAD + 4.0 * BAR_WIDTH + 1.0, 10.0);
        assert_eq!(sent, [Message::Seek(4 * 3840)]);
        assert_eq!(shell.transport.position, 4 * 3840);
        // The light in Kick's header mutes it, in the session.
        assert!(!shell.mixer.strips()[index].held.muted);
        let keys = RULER + kick as f32 * ROW + KEYS_AT;
        let _ = ARM_AT;
        let sent = press_playlist(&mut shell, size, LIGHT_AT, keys);
        assert_eq!(sent, [Message::Mute(index)]);
        assert!(shell.mixer.strips()[index].held.muted);
        assert!(
            shell.mixer.project()["tracks"][&shell.mixer.strips()[index].id]["muted"]
                .as_bool()
                .unwrap()
        );
        // And the row under the tracks adds one.
        let count = shell.mixer.strips().len();
        let add = RULER + shell.arrangement.rows.len() as f32 * ROW + 10.0;
        assert_eq!(
            press_playlist(&mut shell, size, 30.0, add),
            [Message::AddTrack]
        );
        assert_eq!(shell.mixer.strips().len(), count + 1);
        assert_eq!(
            shell.mixer.strips()[shell.mixer.selected()].held.name,
            "Track 12",
            "the demo has eleven tracks that record"
        );
    }

    #[test]
    fn play_and_stop_reach_the_session() {
        let socket = service("transport");
        let mut shell = Shell::with(Mixer::attach(Desk::connect(&socket)).unwrap());
        assert!(!shell.transport.playing);
        let _ = shell.update(Message::Play);
        assert!(shell.transport.playing);
        let _ = shell.update(Message::Stop);
        assert!(!shell.transport.playing);
        // Space plays if stopped and stops if playing.
        let _ = shell.update(Message::Toggle);
        assert!(shell.transport.playing);
        let _ = shell.update(Message::Toggle);
        assert!(!shell.transport.playing);
    }

    #[test]
    fn the_last_strip_of_a_project_wider_than_the_window_is_reached_by_scrolling() {
        let socket = service("wide");
        let mut cli = Desk::connect(&socket);
        for n in 0..40 {
            let made = cli.send(
                "track.create",
                json!({"trackId": format!("0d1c5d3e-5a4b-4e61-9d0a-{n:012}"), "name": format!("T{n}"), "kind": "audio"}),
            );
            assert_eq!(
                made.status,
                xyn_protocol::Status::Applied,
                "{:?}",
                made.error
            );
        }
        let mut shell = Shell::with(Mixer::attach(Desk::connect(&socket)).unwrap());
        let (wide, high) = shell.layout.size();
        let seen = chrome::STRIPS.w;
        assert!(wide > seen, "{wide} is wider than the mixer window");
        let last = shell.mixer.strips().len() - 1;
        let left = shell
            .layout
            .columns()
            .iter()
            .find_map(|(left, column)| (*column == Column::Strip(last)).then_some(*left))
            .expect("the last strip has a column");
        assert!(left > seen, "the last strip starts out of sight");
        assert!(!shell.mixer.strips()[last].held.armed);
        let _ = shell.update(Message::Select(last));
        let number = shell.mixer.strips()[last].look.number.clone();
        let panel_says = shell.layers(Window::Mixer).unwrap().back.iter().flatten().any(
            |shape| matches!(shape, Shape::Text { text, .. } if *text == format!("TRACK {number}")),
        );
        assert!(panel_says, "the selected track's panel names it");
        // Scroll all the way to the right, then press the last strip's arm key where it shows now.
        let mut ui = Simulator::with_size(settings(), chrome_size(), shell.view());
        let (x, y) = (chrome::STRIPS.x, chrome::STRIPS.y);
        let over = Point::new(x + seen / 2.0, y + high / 2.0);
        ui.point_at(over);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position: over }),
            Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels {
                    x: -(wide * 2.0),
                    y: 0.0,
                },
            }),
        ]);
        let key = Point::new(x + left - (wide - seen) + 9.0, y + 331.0);
        ui.point_at(key);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position: key }),
            press().unwrap(),
        ]);
        let sent: Vec<Message> = ui.into_messages().collect();
        // How far the strips went is kept, to be put back when the windows' order builds them anew.
        for message in &sent {
            if let Message::StripsScrolled(_) = message {
                let _ = shell.update(message.clone());
            }
        }
        assert!(shell.strips_scrolled > 0.0, "the strips' scroll is kept");
        let sent = acts(sent);
        assert_eq!(sent, [Message::Arm(last)]);
        for message in sent {
            let _ = shell.update(message);
        }
        assert!(shell.mixer.strips()[last].held.armed);
    }

    #[test]
    fn a_press_on_a_strip_does_what_the_service_can_do_and_nothing_else() {
        let mut shell = Shell::new();
        // The arm key of Kick, the third strip (its column is at 112).
        assert!(!shell.mixer.strips()[2].held.armed);
        assert_eq!(
            act(&mut shell, &[(121.0, 331.0, press())]),
            [Message::Arm(2)]
        );
        assert!(shell.mixer.strips()[2].held.armed);
        assert!(shell.mixer.reported().expect("the session reports")[2].armed);
        // Its name selects it.
        assert_eq!(
            act(&mut shell, &[(130.0, 40.0, press())]),
            [Message::Select(2)]
        );
        assert_eq!(shell.mixer.selected(), 2);
        // Its light mutes it, in the session.
        assert_eq!(
            act(&mut shell, &[(130.0, 82.0, press())]),
            [Message::Mute(2)]
        );
        assert!(shell.mixer.strips()[2].held.muted);
        assert!(shell.mixer.reported().expect("the session reports")[2].muted);
        // Its knobs, its phase key and its effects key have no engine call yet: the bar says so, and nothing
        // changes.
        for (x, y, control) in [
            (130.0, 100.0, Control::Pan),
            (130.0, 126.0, Control::Separation),
            (121.0, 145.0, Control::Phase),
            (139.0, 145.0, Control::Swap),
            (139.0, 331.0, Control::Effects),
        ] {
            assert_eq!(
                act(&mut shell, &[(x, y, press())]),
                [Message::Unwired(control)],
                "at {x}, {y}"
            );
            assert_eq!(shell.mixer.status(), control.words());
        }
        // The column after the tracks adds one.
        let add = shell
            .layout
            .columns()
            .iter()
            .find_map(|&(left, column)| (column == Column::Add).then_some(left))
            .unwrap();
        let count = shell.mixer.strips().len();
        assert_eq!(
            act(&mut shell, &[(add + 18.0, 120.0, press())]),
            [Message::AddTrack]
        );
        assert_eq!(shell.mixer.strips().len(), count + 1);
        // Moving the pointer with nothing held publishes nothing either.
        assert_eq!(
            act(&mut shell, &[(124.0, 200.0, None), (124.0, 260.0, None)]),
            []
        );
    }

    #[test]
    fn a_drag_of_a_fader_follows_the_pointer_and_is_one_step_for_undo() {
        let mut shell = Shell::new();
        // Kick's fader: taken at the top of its travel, pulled to the middle and past the foot, then let go.
        let sent = act(
            &mut shell,
            &[
                (124.0, 171.0, press()),
                (124.0, 231.0, None),
                (300.0, 400.0, None),
                (124.0, 231.0, release()),
            ],
        );
        assert_eq!(
            sent,
            [
                Message::Grabbed(2, 1.0),
                Message::Moved(0.5),
                Message::Moved(0.0),
                Message::Moved(0.5),
                Message::Released
            ]
        );
        assert_eq!(shell.mixer.strips()[2].held.gain_db, -6.0);
        assert_eq!(
            shell.mixer.reported().expect("the session reports")[2].gain_db,
            -6.0
        );
        assert_eq!(shell.held, None);
        // One undo puts it back where the demo had it.
        let _ = shell.update(Message::Undo);
        let back = shell.mixer.strips()[2].held.gain_db;
        assert!((back - -0.72).abs() < 1e-4, "{back}");
    }

    /// The whole window, for a look beside the mockups: `target/shots/window-NAME.png`.
    fn shoot(shell: &Shell, name: &str) {
        let mut ui = Simulator::with_size(settings(), chrome_size(), shell.view());
        let shot = ui.snapshot(&theme()).expect("the window is drawn");
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/shots");
        let file = folder.join(format!("window-{name}"));
        for old in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if old
                .file_name()
                .to_string_lossy()
                .starts_with(&format!("window-{name}"))
            {
                std::fs::remove_file(old.path()).expect("the old picture can be removed");
            }
        }
        assert!(shot.matches_image(file).expect("the picture is written"));
    }

    #[test]
    fn the_window_is_drawn_for_the_demo_and_for_a_new_project() {
        let mut demo = Shell::new();
        let _ = demo.update(Message::Select(8));
        shoot(&demo, "demo");
        let socket = service("window");
        let mut fresh = Shell::with(Mixer::attach(Desk::connect(&socket)).unwrap());
        let _ = fresh.update(Message::Poll);
        let _ = fresh.update(Message::Place(2, 3840));
        let _ = fresh.update(Message::Place(2, 2 * 3840));
        shoot(&fresh, "service");
    }

    #[test]
    fn the_hint_line_names_what_the_pointer_is_on_and_follows_its_value() {
        let mut shell = Shell::new();
        let kick = shell.mixer.strips()[2].held.name.clone();
        // Onto Kick's fader: the hint line names it, with its level now.
        let sent = act(&mut shell, &[(124.0, 200.0, None)]);
        assert_eq!(sent, []);
        assert_eq!(shell.hovered, Some(Over::Strip(Hit::Fader(2))));
        let line = shell.hint().expect("a hint");
        assert_eq!(line.name, format!("{kick} volume"));
        let before = format!(
            "{} dB",
            xyn_shell_core::mixer::db_text(shell.mixer.strips()[2].held.gain_db)
        );
        assert!(line.rest.starts_with(&before), "{}", line.rest);
        // Dragged to the middle: the value follows, as the session applied it.
        let _ = act(
            &mut shell,
            &[(124.0, 171.0, press()), (124.0, 231.0, release())],
        );
        let line = shell.hint().expect("a hint");
        assert!(line.rest.starts_with("-6.0 dB"), "{}", line.rest);
        // Onto its light, then off the strips: the hint line names the light, then nothing.
        let _ = act(&mut shell, &[(130.0, 82.0, None)]);
        assert_eq!(shell.hovered, Some(Over::Strip(Hit::Light(2))));
        assert_eq!(
            shell.hint().unwrap().rest,
            "Heard · click to mute or unmute, right-click to solo"
        );
        let (wide, high) = shell.layout.size();
        let mut ui = Simulator::with_size(settings(), Size::new(wide, high), shell.strips());
        let at = Point::new(130.0, 82.0);
        ui.point_at(at);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
            Event::Mouse(mouse::Event::CursorLeft),
        ]);
        for message in ui.into_messages().collect::<Vec<_>>() {
            let _ = shell.update(message);
        }
        assert_eq!(shell.hovered, None);
        assert_eq!(shell.hint(), None);
    }

    #[test]
    fn the_hint_line_shows_the_keymaps_shortcut_and_the_keys_do_what_it_says() {
        let mut shell = Shell::new();
        let size = chrome_size();
        // The pointer on Play, in the transport row under the hint line.
        let mut ui = Simulator::with_size(settings(), size, shell.view());
        let at = Point::new(412.0, 43.0);
        ui.point_at(at);
        let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: at })]);
        let sent: Vec<Message> = ui.into_messages().collect();
        assert_eq!(sent, [Message::Hover(Over::Bar(Button::Play))]);
        let _ = shell.update(sent[0].clone());
        let line = shell.hint().expect("a hint");
        assert_eq!(
            (line.name.as_str(), line.rest.as_str()),
            ("Play", "Stopped")
        );
        assert_eq!(line.shortcut.as_deref(), Some("Space"));
        // The window as it looks with the hint showing, for the record.
        let mut ui = Simulator::with_size(settings(), size, shell.view());
        let shot = ui.snapshot(&theme()).expect("the window is drawn");
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/shots");
        let _ = shot.matches_image(folder.join("iced-hint-play"));
        drop(ui);
        // Space, which the hint names, plays; Ctrl+Z is Undo's.
        let space = Chord::parse("Space").unwrap();
        assert_eq!(
            shell.act(shell.keys.target(space).unwrap()),
            Some(Message::Toggle)
        );
        let _ = shell.update(Message::Key(space));
        let undo = Chord::parse("Ctrl+Z").unwrap();
        assert_eq!(
            shell.act(shell.keys.target(undo).unwrap()),
            Some(Message::Undo)
        );
        // Rebound, the key that works and the key the hint line names move together.
        shell.keys = Keys::from_bindings([("Enter", action::TRANSPORT_TOGGLE)]).unwrap();
        assert_eq!(shell.keys.target(space), None);
        // Space played, so the toggle's chord is now on Stop.
        assert!(shell.transport.playing, "Space played");
        shell.hovered = Some(Over::Bar(Button::Stop));
        assert_eq!(shell.hint().unwrap().shortcut.as_deref(), Some("Enter"));
        // A key with nothing bound does nothing.
        let _ = shell.update(Message::Key(Chord::parse("Q").unwrap()));
    }

    #[test]
    fn pat_and_song_switch_the_engine_and_the_picker_takes_the_wheel_and_keys() {
        let mut shell = Shell::new();
        let size = chrome_size();
        // The picker starts at the first pattern, so that the wheel has a next one to go to (the demo's last by
        // id, which the picker otherwise starts on, may be the last in its order).
        let order = shell.mixer.pattern_order();
        let _ = shell.update(Message::StepPattern(-(order.len() as i32)));
        let first = shell.mixer.brush().expect("the demo has patterns");
        assert_eq!(first, order[0]);
        // Pointed at PAT, the hint names it and L; a press loops the picked pattern.
        let mut ui = Simulator::with_size(settings(), size, shell.view());
        let pat = Point::new(336.0, 43.5);
        ui.point_at(pat);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position: pat }),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        ]);
        let sent: Vec<Message> = ui.into_messages().collect();
        assert_eq!(
            sent,
            [
                Message::Hover(Over::Bar(Button::Pattern)),
                Message::PatternMode
            ]
        );
        let _ = shell.update(sent[0].clone());
        let line = shell.hint().unwrap();
        assert_eq!(
            (line.name.as_str(), line.shortcut.as_deref()),
            ("Pattern mode", Some("L"))
        );
        assert!(line.rest.starts_with("Off"), "{}", line.rest);
        // Playing five seconds into the song, a switch starts the playhead again from 0, though the transport the
        // session reports reads the same as at Play; looping, it comes back round within the pattern.
        let _ = shell.update(Message::Play);
        shell.heard -= std::time::Duration::from_secs(5);
        assert!(shell.playhead() > 9000.0);
        let _ = shell.update(sent[1].clone());
        assert!(shell.playhead() < 960.0, "{}", shell.playhead());
        assert!(shell.transport.wrap > 0);
        shell.heard -= std::time::Duration::from_secs(60);
        assert!(shell.playhead() < shell.transport.wrap as f64);
        // The looped pattern made twice as long while it plays: the playhead goes on from where it was.
        let before = shell.playhead();
        let wrap = shell.transport.wrap;
        let steps = shell.mixer.project()["patterns"][&first]["steps"]
            .as_array()
            .unwrap()
            .clone();
        let doubled: Vec<_> = steps.iter().chain(steps.iter()).cloned().collect();
        shell
            .mixer
            .edit(
                "pattern.setSteps",
                json!({"patternId": first, "steps": doubled}),
            )
            .unwrap();
        let _ = shell.update(Message::Poll);
        assert_eq!(shell.transport.wrap, wrap * 2);
        assert!(
            (shell.playhead() - before).abs() < 240.0,
            "{before} {}",
            shell.playhead()
        );
        // Cut back to its length while the playhead is in the part cut off, the loop starts again from 0, as the
        // engine's does.
        let beats = wrap as f64 / 960.0;
        shell.heard -=
            std::time::Duration::from_secs_f64(beats * 60.0 / f64::from(shell.transport.bpm));
        assert!(shell.playhead() >= wrap as f64, "{}", shell.playhead());
        shell
            .mixer
            .edit(
                "pattern.setSteps",
                json!({"patternId": first, "steps": steps}),
            )
            .unwrap();
        let _ = shell.update(Message::Poll);
        assert_eq!(shell.transport.wrap, wrap);
        assert!(shell.playhead() < 240.0, "{}", shell.playhead());
        // A switch to another pattern made elsewhere starts from 0 too, though no switch was made here.
        shell.heard -= std::time::Duration::from_millis(500);
        let other = order[1].clone();
        let track = shell.mixer.pattern_track(&other).unwrap();
        shell
            .mixer
            .edit(
                "transport.setPlayMode",
                json!({"mode": "pattern", "patternId": other, "trackId": track}),
            )
            .unwrap();
        let _ = shell.update(Message::Poll);
        assert!(shell.playhead() < 240.0, "{}", shell.playhead());
        let _ = shell.update(Message::StepPattern(-1));
        let _ = shell.update(Message::Stop);
        assert_eq!(
            shell.mixer.play_mode().map(|(id, _)| id),
            Some(first.clone())
        );
        assert!(shell.hint().unwrap().rest.starts_with("On"));
        // The wheel turned down over the picker steps to the next pattern, and pattern mode follows it.
        let mut ui = Simulator::with_size(settings(), size, shell.view());
        let picker = Point::new(960.0, 43.5);
        ui.point_at(picker);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position: picker }),
            Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
            }),
        ]);
        let sent: Vec<Message> = ui.into_messages().collect();
        assert_eq!(
            sent,
            [
                Message::Hover(Over::Bar(Button::Picker)),
                Message::StepPattern(1)
            ]
        );
        for message in sent {
            let _ = shell.update(message);
        }
        let line = shell.hint().unwrap();
        assert_eq!(line.name, "Pattern");
        assert_eq!(line.shortcut.as_deref(), Some(". or Wheel"));
        let second = shell.mixer.brush().unwrap();
        assert_ne!(second, first);
        assert_eq!(shell.mixer.play_mode().map(|(id, _)| id), Some(second));
        // Comma steps back; L goes to song mode; a press on SONG keeps it there.
        let _ = shell.update(Message::Key(Chord::parse(",").unwrap()));
        assert_eq!(shell.mixer.brush(), Some(first.clone()));
        let _ = shell.update(Message::Key(Chord::parse("L").unwrap()));
        assert_eq!(shell.mixer.play_mode(), None);
        let _ = shell.update(Message::Key(Chord::parse("L").unwrap()));
        assert!(shell.mixer.play_mode().is_some());
        let mut ui = Simulator::with_size(settings(), size, shell.view());
        let song = Point::new(373.0, 43.5);
        ui.point_at(song);
        let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(
            mouse::Button::Left,
        ))]);
        for message in ui.into_messages().collect::<Vec<_>>() {
            let _ = shell.update(message);
        }
        assert_eq!(shell.mixer.play_mode(), None);
    }

    #[test]
    fn a_shell_opened_on_a_looping_pattern_keeps_its_playhead_running() {
        let mut mixer = Mixer::demo();
        mixer.play_pattern().unwrap();
        mixer.play().unwrap();
        let mut shell = Shell::with(mixer);
        shell.heard -= std::time::Duration::from_millis(250);
        let before = shell.playhead();
        assert!(before > 0.0);
        let _ = shell.update(Message::Poll);
        assert!(shell.playhead() >= before, "{before} {}", shell.playhead());
    }

    #[test]
    fn the_page_fits_the_window_as_it_is_laid_out_and_an_old_size_is_ignored() {
        // A window half the page's size, laid out at scale 1: the gauge asks for half.
        let mut shell = Shell::new();
        assert_eq!(shell.scale, 1.0);
        let half = Size::new(chrome::WIDTH / 2.0, chrome::HEIGHT / 2.0);
        let mut ui = Simulator::with_size(settings(), half, shell.view());
        let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved {
            position: Point::new(10.0, 10.0),
        })]);
        let sent: Vec<Message> = ui
            .into_messages()
            .filter(|message| matches!(message, Message::Fit(..)))
            .collect();
        assert_eq!(sent.first(), Some(&Message::Fit(half, 1.0)));
        for message in sent {
            let _ = shell.update(message);
        }
        assert_eq!(shell.scale, 0.5);
        // At that scale the same window is laid out page-sized: nothing more is asked.
        let page = Size::new(chrome::WIDTH, chrome::HEIGHT);
        assert_eq!(fitted(0.5, page), None);
        // A size measured at the old scale, read after the new one: it would shrink the page again, so it is left.
        let _ = shell.update(Message::Fit(half, 1.0));
        assert_eq!(shell.scale, 0.5);
        // A wider window fits by its height; an empty one asks nothing.
        assert_eq!(fitted(1.0, Size::new(3840.0, 1080.0)), None);
        assert_eq!(fitted(1.0, Size::new(3840.0, 2160.0)), Some(2.0));
        assert_eq!(fitted(1.0, Size::new(0.0, 0.0)), None);
        assert_eq!(fitted(1.0, Size::new(100.0, 100.0)), Some(0.25));
        assert_eq!(fitted(0.25, Size::new(400.0, 400.0)), None);
    }

    #[test]
    fn the_playlist_names_the_bar_a_press_would_land_on() {
        use xyn_shell_core::playlist::{BAR_WIDTH, HEAD, RULER};
        let mut shell = Shell::new();
        let size = Size::new(1200.0, 600.0);
        let mut ui = Simulator::with_size(settings(), size, shell.playlist());
        let at = Point::new(HEAD + 2.5 * BAR_WIDTH, RULER / 2.0);
        ui.point_at(at);
        let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: at })]);
        for message in ui.into_messages().collect::<Vec<_>>() {
            let _ = shell.update(message);
        }
        let line = shell.hint().expect("a hint");
        assert_eq!(line.name, "Song position");
        assert!(line.rest.starts_with("3."), "{}", line.rest);
        // Scrolled a bar sideways under the resting pointer: the hint names the bar a press there lands on now.
        let mut ui = Simulator::with_size(settings(), size, shell.playlist());
        ui.point_at(at);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
            Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels {
                    x: -BAR_WIDTH,
                    y: 0.0,
                },
            }),
        ]);
        let sent: Vec<Message> = ui.into_messages().collect();
        for message in &sent {
            let _ = shell.update(message.clone());
        }
        let line = shell.hint().expect("a hint");
        assert!(line.rest.starts_with("4."), "{} after {sent:?}", line.rest);
    }

    #[test]
    fn the_strips_are_drawn_and_the_picture_is_kept() {
        let shell = Shell::new();
        let (wide, high) = shell.layout.size();
        let mut ui = Simulator::with_size(settings(), Size::new(wide, high), shell.strips());
        let shot = ui.snapshot(&theme()).expect("the strips are drawn");
        // The picture goes beside the build, for the measure against the mockup (tools/measure.py).
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/shots");
        for old in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if old.file_name().to_string_lossy().starts_with("iced-strips") {
                std::fs::remove_file(old.path()).expect("the old picture can be removed");
            }
        }
        assert!(
            shot.matches_image(folder.join("iced-strips"))
                .expect("the picture is written")
        );
        assert!(shell.frames.get() >= 1);
        // Two layers: the strips, and the marks that lie on their pictures.
        assert_eq!(shell.layers.len(), 2);
    }

    impl Shell {
        /// The playlist's canvas alone, filling the view it is given.
        fn playlist(&self) -> Element<'_, Message> {
            Canvas::new(Playlist { shell: self })
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }

        /// What the shown pane draws, alone and filling the view it is given: the playlist, the rack or the roll.
        fn pane(&self) -> Element<'_, Message> {
            match self.windows.front() {
                Some(Window::ChannelRack) => Canvas::new(editors::Rack { shell: self })
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
                Some(Window::PianoRoll) => Canvas::new(editors::Roll { shell: self })
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into(),
                _ => self.playlist(),
            }
        }
    }

    /// Presses in the pane, in a view of the given size, at each stop, and hands what it published
    /// to the shell.
    fn act_in_pane(
        shell: &mut Shell,
        size: Size,
        stops: &[(f32, f32, Option<Event>)],
    ) -> Vec<Message> {
        let mut ui = Simulator::with_size(settings(), size, shell.pane());
        for (x, y, event) in stops {
            let at = Point::new(*x, *y);
            ui.point_at(at);
            let moved = Event::Mouse(mouse::Event::CursorMoved { position: at });
            let _ = ui.simulate(std::iter::once(moved).chain(event.clone()));
        }
        let sent: Vec<Message> = ui.into_messages().collect();
        for message in &sent {
            let _ = shell.update(message.clone());
        }
        acts(sent)
    }

    /// The whole window as it looks now, beside the build (`target/shots`), for the record.
    fn keep_shot(shell: &Shell, name: &str) {
        let size = chrome_size();
        let mut ui = Simulator::with_size(settings(), size, shell.view());
        let shot = ui.snapshot(&theme()).expect("the window is drawn");
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/shots");
        for old in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if old.file_name().to_string_lossy().starts_with(name) {
                let _ = std::fs::remove_file(old.path());
            }
        }
        let _ = shot.matches_image(folder.join(name));
    }

    #[test]
    fn settings_and_channel_settings_are_windows_like_the_others() {
        let mut shell = Shell::new();
        let f10 = Chord::parse("F10").unwrap();
        let _ = shell.update(Message::Key(f10));
        assert!(shell.settings.open);
        assert_eq!(shell.windows.front(), Some(Window::Settings));
        // Its own Close key closes its window too.
        let _ = shell.update(Message::Settings(settings::Message::Close));
        assert!(!shell.windows.is_open(Window::Settings));
        // The AUDIO menu opens it in front, drawn; another window brought forward puts it behind, the AUDIO menu
        // brings it forward again, and so does F10.
        let _ = shell.update(Message::Settings(settings::Message::Open(
            settings::Tab::Audio,
        )));
        assert_eq!(shell.windows.front(), Some(Window::Settings));
        assert!(
            shell.layers(Window::Settings).is_some(),
            "its frame is drawn"
        );
        let _ = shell.update(Message::Focus(Window::Playlist));
        let _ = shell.update(Message::Settings(settings::Message::Open(
            settings::Tab::Audio,
        )));
        assert_eq!(shell.windows.front(), Some(Window::Settings));
        let _ = shell.update(Message::Focus(Window::Mixer));
        let _ = shell.update(Message::Key(f10));
        assert!(shell.settings.open);
        assert_eq!(shell.windows.front(), Some(Window::Settings));
        // A channel's settings open in front from the rack, move by their title bar, and F12 closes everything.
        let _ = shell.update(Message::OpenChannel(row_of(&shell, "808")));
        assert_eq!(shell.windows.front(), Some(Window::Channel));
        let was = shell.windows.frame(Window::Channel);
        let _ = shell.update(Message::WindowPress(was.x + 100.0, was.y + 10.0));
        let _ = shell.update(Message::WindowDrag(was.x + 160.0, was.y + 70.0));
        let _ = shell.update(Message::WindowRelease);
        let now = shell.windows.frame(Window::Channel);
        assert_eq!((now.x, now.y), (was.x + 60.0, was.y + 60.0));
        let _ = shell.update(Message::CloseAll);
        assert!(shell.channel.is_none() && !shell.settings.open);
        // Nothing to show: F-key style toggles open no empty channel window.
        let _ = shell.update(Message::Show(Window::Channel));
        assert!(!shell.windows.is_open(Window::Channel));
    }

    #[test]
    fn f10_opens_settings_its_controls_act_and_each_tab_is_drawn() {
        use settings::{Message as Set, Tab};
        let mut shell = Shell::new();
        let (fixture, dir) = settings::tests::fixture("window");
        shell.settings = fixture;
        let f10 = Chord::parse("F10").unwrap();
        let _ = shell.update(Message::Key(f10));
        assert!(shell.settings.open, "F10 opens Settings");
        let size = chrome_size();
        // A press on the window's own keys reaches it: MIDI's tab, then the controller's light.
        let mut ui = Simulator::with_size(settings(), size, shell.view());
        ui.click("MIDI").expect("the MIDI tab is drawn");
        let sent: Vec<Message> = ui.into_messages().collect();
        assert!(
            sent.contains(&Message::Settings(Set::Tab(Tab::Midi))),
            "{sent:?}"
        );
        for message in sent {
            let _ = shell.update(message);
        }
        let mut ui = Simulator::with_size(settings(), size, shell.view());
        ui.click("Scarlett 2i2 USB MIDI 1")
            .expect("the controller is listed");
        let node = dir.join("dev/midiC1D0").display().to_string();
        assert!(
            ui.into_messages()
                .any(|message| message == Message::Settings(Set::Midi(node.clone()))),
            "a press on the light lights the input"
        );
        // Each tab, for the record.
        for (tab, name) in [
            (Tab::Audio, "settings-audio"),
            (Tab::Midi, "settings-midi"),
            (Tab::General, "settings-general"),
            (Tab::File, "settings-file"),
        ] {
            let _ = shell.update(Message::Settings(Set::Tab(tab)));
            keep_shot(&shell, name);
        }
        let plugins = dir.join("clap/Xyn/XynSampler.clap");
        settings::tests::put(&plugins, "");
        let _ = shell.update(Message::Settings(Set::Tab(Tab::Plugins)));
        let _ = shell.update(Message::Settings(Set::Found(
            xyn_shell_core::system::find_plugins(&[xyn_shell_core::system::PluginFolder {
                format: xyn_shell_core::system::Format::Clap,
                path: dir.join("clap"),
                on: true,
                added: true,
            }]),
        )));
        keep_shot(&shell, "settings-plugins");
        let _ = shell.update(Message::Key(f10));
        assert!(!shell.settings.open, "F10 closes it again");
    }

    fn row_of(shell: &Shell, name: &str) -> usize {
        shell
            .rack
            .lines
            .iter()
            .position(|line| {
                line.strip
                    .is_some_and(|index| shell.mixer.strips()[index].held.name == name)
            })
            .expect("the track has a rack row")
    }

    #[test]
    fn f6_shows_the_channel_rack_and_a_press_on_a_step_lights_it_in_the_session() {
        use xyn_shell_core::rack::{HEADER, LIT, ROW, STEP_PITCH, STEPS_X};
        let mut shell = Shell::with(Mixer::demo_without_clips());
        let _ = shell.update(Message::Key(Chord::parse("F6").unwrap()));
        assert_eq!(shell.windows.front(), Some(Window::ChannelRack));
        let size = Size::new(1240.0, 400.0);
        let kick = row_of(&shell, "Kick");
        let middle = HEADER + 6.0 + kick as f32 * ROW + ROW / 2.0;
        let sent = act_in_pane(
            &mut shell,
            size,
            &[(STEPS_X + 4.0 * STEP_PITCH + 5.0, middle, press())],
        );
        assert_eq!(sent, [Message::Step(kick, 4)]);
        let pattern = shell.rack.lines[kick]
            .pattern
            .as_ref()
            .expect("the press made Kick's pattern");
        assert_eq!(pattern.steps[4], LIT);
        // The session holds it: the pattern is in the project, on a clip of Kick's.
        let project = shell.mixer.project();
        let clip = project["clips"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap();
        assert_eq!(clip["patternId"], pattern.id.as_str());
        assert_eq!(
            clip["trackId"],
            shell.mixer.strips()[shell.rack.lines[kick].strip.unwrap()]
                .id
                .as_str()
        );
        // The hint line names the step under the pointer.
        let sent = act_in_pane(&mut shell, size, &[(STEPS_X + 5.0, middle, None)]);
        assert!(sent.is_empty());
        assert_eq!(shell.hint().unwrap().name, "Kick step 1 of 16");
        // A second press on the chosen row's channel button opens the piano roll on it.
        let _ = shell.update(Message::Choose(kick));
        assert_eq!(shell.windows.front(), Some(Window::PianoRoll));
        assert!(shell.sheet.title.starts_with("Kick"));
    }

    #[test]
    fn the_piano_roll_draws_moves_and_deletes_notes_through_the_session() {
        use xyn_shell_core::roll::{BEAT, KEY_H, KEYS, RULER, TOOLBAR};
        let mut shell = Shell::with(Mixer::demo_without_clips());
        let row = row_of(&shell, "808");
        let _ = shell.update(Message::Choose(row));
        // A second press on the row's channel button may have opened it already; F7 opens it in front if not.
        if shell.windows.front() != Some(Window::PianoRoll) {
            let _ = shell.update(Message::Key(Chord::parse("F7").unwrap()));
        }
        assert_eq!(shell.windows.front(), Some(Window::PianoRoll));
        assert!(
            shell.sheet.pattern.is_none(),
            "808 has no pattern yet, and none is made up"
        );
        let size = Size::new(1240.0, 500.0);
        // Scrolled so that C4 sits in the middle of the grid (no notes yet).
        let view = xyn_shell_core::playlist::View {
            left: 0.0,
            top: 0.0,
            width: size.width,
            height: size.height,
        };
        let top = shell
            .sheet
            .clamped(View {
                top: shell.sheet.first_top(view),
                ..view
            })
            .top;
        let y_of = |pitch: u8| TOOLBAR + RULER + f32::from(127 - pitch) * KEY_H - top + KEY_H / 2.0;
        let sent = act_in_pane(
            &mut shell,
            size,
            &[
                (KEYS + BEAT + 3.0, y_of(60), press()),
                (KEYS + BEAT + 3.0, y_of(60), release()),
            ],
        );
        assert_eq!(
            sent,
            [Message::Roll(Edit::Add {
                tick: 960,
                pitch: 60
            })]
        );
        let notes = &shell
            .sheet
            .pattern
            .as_ref()
            .expect("the first note made the pattern")
            .notes;
        assert_eq!((notes.len(), notes[0].start, notes[0].pitch), (1, 960, 60));
        // Dragged a beat right and two keys up, it lands there.
        let _ = act_in_pane(
            &mut shell,
            size,
            &[
                (KEYS + BEAT + 3.0, y_of(60), press()),
                (KEYS + 2.0 * BEAT + 3.0, y_of(62), None),
                (KEYS + 2.0 * BEAT + 3.0, y_of(62), release()),
            ],
        );
        let note = &shell.sheet.pattern.as_ref().unwrap().notes[0];
        assert_eq!((note.start, note.pitch), (1920, 62));
        // Up moves the selected note, Delete removes it, as the keymap says.
        let _ = shell.update(Message::Key(Chord::parse("Up").unwrap()));
        assert_eq!(shell.sheet.pattern.as_ref().unwrap().notes[0].pitch, 63);
        let _ = shell.update(Message::Key(Chord::parse("Delete").unwrap()));
        assert!(shell.sheet.pattern.as_ref().unwrap().notes.is_empty());
    }

    #[test]
    fn the_rack_and_the_roll_are_drawn_from_what_the_session_holds() {
        // A beat made through the session as a person would make it, then both windows drawn for the record.
        let mut shell = Shell::with(Mixer::demo_without_clips());
        for (name, steps) in [
            ("Kick", &[0, 6, 10][..]),
            ("Clap", &[4, 12]),
            ("Hat", &[0, 2, 4, 6, 8, 10, 12, 14]),
        ] {
            let row = row_of(&shell, name);
            for &step in steps {
                let _ = shell.update(Message::Step(row, step));
            }
        }
        let row = row_of(&shell, "808");
        let _ = shell.update(Message::Choose(row));
        for (tick, pitch) in [(0, 41), (1440, 41), (1920, 44), (2880, 39)] {
            let _ = shell.update(Message::Roll(Edit::Add { tick, pitch }));
        }
        assert_eq!(
            shell.mixer.project()["patterns"].as_object().unwrap().len(),
            4
        );
        let _ = shell.update(Message::Show(Window::ChannelRack));
        keep_shot(&shell, "iced-rack");
        let _ = shell.update(Message::Show(Window::PianoRoll));
        keep_shot(&shell, "iced-roll");
    }

    #[test]
    fn a_step_pressed_on_a_rack_that_is_behind_the_session_does_not_undo_the_newer_edit() {
        use xyn_shell_core::rack::LIT;
        let socket = service("stale-steps");
        let mut shell = Shell::with(Mixer::attach(Desk::connect(&socket)).unwrap());
        let kick = row_of(&shell, "Kick");
        let _ = shell.update(Message::Step(kick, 0));
        let id = shell.rack.lines[kick].pattern.as_ref().unwrap().id.clone();
        // Someone else lights step 8 before the shell has polled.
        let mut steps = vec![0u8; 16];
        steps[0] = LIT;
        steps[8] = LIT;
        let other = Desk::connect(&socket)
            .send("pattern.setSteps", json!({"patternId": id, "steps": steps}));
        assert_eq!(other.status, xyn_protocol::Status::Applied);
        // The press is refused, the rack is read afresh, and step 8 is still lit.
        let _ = shell.update(Message::Step(kick, 4));
        let held = &shell.rack.lines[kick].pattern.as_ref().unwrap().steps;
        assert_eq!((held[0], held[4], held[8]), (LIT, 0, LIT));
        assert!(
            shell.mixer.status().contains("changed elsewhere"),
            "{}",
            shell.mixer.status()
        );
        // Pressed again, it applies.
        let _ = shell.update(Message::Step(kick, 4));
        assert_eq!(
            shell.rack.lines[kick].pattern.as_ref().unwrap().steps[4],
            LIT
        );
    }

    #[test]
    fn a_press_on_a_note_that_does_not_move_only_selects_it() {
        use xyn_shell_core::roll::{BEAT, KEY_H, KEYS, RULER, TOOLBAR};
        let mut shell = Shell::with(Mixer::demo_without_clips());
        let row = row_of(&shell, "808");
        let _ = shell.update(Message::Choose(row));
        let _ = shell.update(Message::Focus(Window::PianoRoll));
        // Off the snap: with no snap, a note at tick 100.
        for _ in 0..5 {
            let _ = shell.update(Message::Roll(Edit::Snap));
        }
        let _ = shell.update(Message::Roll(Edit::Add {
            tick: 100,
            pitch: 60,
        }));
        let size = Size::new(1240.0, 500.0);
        let view = View {
            left: 0.0,
            top: 0.0,
            width: size.width,
            height: size.height,
        };
        let top = shell
            .sheet
            .clamped(View {
                top: shell.sheet.first_top(view),
                ..view
            })
            .top;
        let y = TOOLBAR + RULER + 67.0 * KEY_H - top + KEY_H / 2.0;
        let x = KEYS + 100.0 / 960.0 * BEAT + 2.0;
        let sent = act_in_pane(&mut shell, size, &[(x, y, press()), (x, y, release())]);
        assert!(
            matches!(sent.as_slice(), [Message::Roll(Edit::Select(0))]),
            "{sent:?}"
        );
        assert_eq!(shell.sheet.pattern.as_ref().unwrap().notes[0].start, 100);
    }

    /// A second of a tone with a slow swell, standing in for a sample from the project.
    fn tone() -> xyn_shell_core::channel::Sample {
        let pcm: Vec<f32> = (0..48_000)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                (t * 220.0 * std::f32::consts::TAU).sin() * 0.6 * (1.0 - t).powi(2)
            })
            .collect();
        xyn_shell_core::channel::Sample {
            name: "tone.wav".to_owned(),
            path: std::path::PathBuf::from("/nowhere/tone.wav"),
            sha256: "0".repeat(64),
            pcm: pcm.into(),
            channels: xyn_sampler::Channels::Mono,
            rate: 48_000,
        }
    }

    #[test]
    fn channel_settings_open_from_the_rack_and_act_on_the_sampler() {
        use xyn_shell_core::channel::{Control, Hit, Tab, Target};
        let mut shell = Shell::new();
        // An audio track has no sampler; an instrument track opens its window.
        let row = row_of(&shell, "808");
        let _ = shell.update(Message::OpenChannel(row));
        let open = shell
            .channel
            .as_mut()
            .expect("808's channel settings are open");
        assert_eq!(open.name, "808");
        // The demo's project has no audio files, and none is made up.
        assert!(open.sample.is_none() && open.problem.is_some());
        open.sample = Some(tone());
        open.problem = None;
        open.refresh();

        let size = chrome_size();
        let origin = (
            shell.windows.frame(Window::Channel).x,
            shell.windows.frame(Window::Channel).y,
        );
        // Dragging the volume envelope's attack knob up turns it; the hint line names it.
        let _ = shell.update(Message::Channel(channel::Act::Tab(Tab::Envelope)));
        let knob = shell
            .channel
            .as_ref()
            .unwrap()
            .control_rect(Control::Attack)
            .unwrap();
        let at = Point::new(origin.0 + knob.x + knob.w / 2.0, origin.1 + knob.y + 14.0);
        let mut ui = Simulator::with_size(settings(), size, shell.view());
        ui.point_at(at);
        let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: at })]);
        let _ = ui.simulate(press());
        let up = Point::new(at.x, at.y - 80.0);
        ui.point_at(up);
        let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: up })]);
        let _ = ui.simulate(release());
        let sent: Vec<Message> = ui.into_messages().collect();
        assert!(sent.contains(&Message::Hover(Over::Channel(Hit::Control(
            Control::Attack
        )))));
        for message in &sent {
            let _ = shell.update(message.clone());
        }
        let attack = shell.channel.as_ref().unwrap().settings.envelopes[0].attack;
        assert!(
            attack > 1000.0,
            "half the travel of a square-law 10 s knob: {attack}"
        );
        shell.hovered = Some(Over::Channel(Hit::Control(Control::Attack)));
        let line = shell.hint().unwrap();
        assert_eq!(line.name, "Volume envelope attack");
        let _ = shell.update(Message::Channel(channel::Act::Reset(Control::Attack)));
        assert_eq!(
            shell.channel.as_ref().unwrap().settings.envelopes[0].attack,
            0.0
        );
        // Each change is saved as the track's sound; the demo's project does not hold this made-up sample, so
        // the project refuses it, the bar says why, and the window keeps it unsaved for the next change.
        assert!(
            shell.mixer.status().contains("not registered"),
            "{}",
            shell.mixer.status()
        );
        assert!(shell.channel.as_ref().unwrap().saved.is_none());

        // A press outside the window reaches the pane under it.
        let mut ui = Simulator::with_size(settings(), size, shell.view());
        let away = Point::new(
            origin.0 + xyn_shell_core::channel::WIDTH + 30.0,
            origin.1 + 40.0,
        );
        ui.point_at(away);
        let _ = ui.simulate([Event::Mouse(mouse::Event::CursorMoved { position: away })]);
        let sent: Vec<Message> = ui.into_messages().collect();
        assert!(
            !sent
                .iter()
                .any(|m| matches!(m, Message::Hover(Over::Channel(_))))
        );

        // The pages as they look, for the record.
        for (tab, name) in [
            (Tab::Envelope, "iced-channel-envelope"),
            (Tab::Sample, "iced-channel-sample"),
        ] {
            let _ = shell.update(Message::Channel(channel::Act::Tab(tab)));
            if tab == Tab::Envelope {
                let _ = shell.update(Message::Channel(channel::Act::Target(Target::ModX)));
                let _ = shell.update(Message::Channel(channel::Act::Press(Control::EnvOn, false)));
                let _ = shell.update(Message::Channel(channel::Act::Drag(
                    Control::EnvAmount,
                    -0.6,
                )));
                let _ = shell.update(Message::Channel(channel::Act::Press(Control::LfoOn, false)));
                let _ = shell.update(Message::Channel(channel::Act::Press(
                    Control::FilterKind,
                    false,
                )));
            } else {
                let _ = shell.update(Message::Channel(channel::Act::Marker(
                    xyn_shell_core::channel::Marker::LoopEnd,
                    0.6,
                )));
                let _ = shell.update(Message::Channel(channel::Act::TuneLoop));
                let _ = shell.update(Message::Channel(channel::Act::Drag(Control::FadeIn, 40.0)));
            }
            let mut ui = Simulator::with_size(settings(), size, shell.view());
            let shot = ui.snapshot(&theme()).expect("the window is drawn");
            let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/shots");
            let _ = shot.matches_image(folder.join(name));
        }
        let open = shell.channel.as_ref().unwrap();
        assert!(
            open.settings.loop_on,
            "dragging a loop marker switches the loop on"
        );
        assert_eq!(open.preview.error, None);
        let state = open.state().unwrap();
        assert_eq!(state["filter"]["kind"], "low_pass");
        assert!(
            state["modulation"]["mod_x"]["envelope"]["amount"]
                .as_f64()
                .unwrap()
                < -0.5
        );
        let _ = shell.update(Message::Channel(channel::Act::Close));
        assert!(shell.channel.is_none());
    }

    /// A mono 16-bit WAV of a short ramp, by hand.
    fn wav(path: &std::path::Path, rate: u32, frames: u32) {
        let data = frames * 2;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data.to_le_bytes());
        for frame in 0..frames {
            let value = (frame as f32 / frames as f32 - 0.5) * 20_000.0;
            bytes.extend_from_slice(&(value as i16).to_le_bytes());
        }
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("xyn-shell-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_browser_follows_shared_folders_saved_after_startup() {
        let (settings, dir) = settings::tests::fixture("shared-browser");
        let mut shell = Shell::with(Mixer::demo());
        shell.settings = settings;
        let kit = dir.join("media/samples/730! Drumkit");
        wav(&kit.join("Kick.wav"), 48_000, 480);
        let file = dir.join("config/shell.json");
        let save = |folders: serde_json::Value| {
            settings::tests::put(
                &file,
                &serde_json::json!({"browserFolders": folders}).to_string(),
            );
        };
        save(serde_json::json!([{"path": kit}]));
        let _ = shell.update(Message::Settings(settings::Message::Refresh));
        assert!(
            shell
                .browser_rows()
                .iter()
                .any(|row| row.name == "730! Drumkit")
        );
        shell.library.toggle(&kit);
        save(serde_json::json!([{"path": kit}, {"path": dir.join("loops"), "name": "Loops"}]));
        let _ = shell.update(Message::Settings(settings::Message::Refresh));
        let _ = shell.update(Message::Poll);
        let rows = shell.browser_rows();
        assert!(rows.iter().any(|row| row.name == "Loops"));
        assert!(rows.iter().any(|row| row.name == "Kick.wav"));
        shell.library.scroll = 100.0;
        save(serde_json::json!([]));
        let _ = shell.update(Message::Settings(settings::Message::Refresh));
        assert_eq!(shell.library.scroll, 0.0);
        assert!(
            !shell
                .browser_rows()
                .iter()
                .any(|row| row.name == "Kick.wav")
        );
    }

    #[test]
    fn the_browser_lists_the_sample_folders_and_a_press_plays_a_sample() {
        let dir = scratch("browser");
        let kit = dir.join("730! Drumkit");
        wav(&kit.join("Kick.wav"), 48_000, 480);
        wav(&kit.join("808s/808 Long.wav"), 48_000, 480);
        let mut shell = Shell::with(Mixer::demo());
        shell.library =
            xyn_shell_core::library::Library::new(vec![xyn_shell_core::system::BrowserFolder {
                path: dir.clone(),
                name: "samples".into(),
            }]);
        let find = |shell: &Shell, name: &str| {
            shell
                .browser_rows()
                .iter()
                .position(|row| row.name == name)
                .unwrap_or_else(|| panic!("no row {name}"))
        };
        let at = Point::new(20.0, 200.0);
        let _ = shell.update(Message::Library(browser::Act::Press(
            find(&shell, "samples"),
            at,
        )));
        let _ = shell.update(Message::Library(browser::Act::Press(
            find(&shell, "730! Drumkit"),
            at,
        )));
        let names: Vec<String> = shell
            .browser_rows()
            .iter()
            .map(|row| row.name.clone())
            .collect();
        let tail = &names[names.len() - 4..];
        assert_eq!(tail, ["samples", "730! Drumkit", "808s", "Kick.wav"]);
        // A press on a sample chooses it, plays it and holds it; let go where it was, it was only a press.
        let _ = shell.update(Message::Library(browser::Act::Press(
            find(&shell, "Kick.wav"),
            at,
        )));
        assert_eq!(
            shell.previewed.as_deref(),
            Some(kit.join("Kick.wav").as_path())
        );
        assert_eq!(
            shell.library.chosen.as_deref(),
            Some(kit.join("Kick.wav").as_path())
        );
        assert!(shell.carry.is_some());
        let _ = shell.update(Message::Library(browser::Act::Dropped));
        assert!(shell.carry.is_none());
        assert_eq!(
            shell.mixer.strips().len(),
            Shell::with(Mixer::demo()).mixer.strips().len()
        );
        // The list and the chosen sample's strip, with its picture, are drawn.
        shell.library.details = Some(xyn_shell_core::library::inspect(&kit.join("Kick.wav"), 220));
        let mut ui = Simulator::with_size(settings(), chrome_size(), shell.view());
        let shot = ui.snapshot(&theme()).expect("the window is drawn");
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/shots");
        let _ = shot.matches_image(folder.join("browser"));
        drop(ui);
        // The list scrolls, and no further than its end.
        let _ = shell.update(Message::Library(browser::Act::Scroll(1e6)));
        let reach = chrome::tree_reach(shell.browser_rows().len(), chrome::TREE.h);
        assert_eq!(shell.library.scroll, reach);
    }

    #[test]
    fn a_sample_dropped_on_the_rack_or_the_playlist_lands_where_it_was_dropped() {
        let mut shell = Shell::with(Mixer::demo());
        for window in [Window::ChannelRack, Window::Playlist] {
            shell.windows.focus(window);
            let placed = shell
                .windows
                .shown()
                .find(|placed| placed.window == window)
                .unwrap();
            let content = chrome::content(window, placed.rect);
            // Past the rows of the rack, and on the playlist's grid.
            let at = Point::new(content.x + content.w * 0.6, content.y + content.h * 0.5);
            let target = shell.drop_target(at);
            match window {
                Window::ChannelRack => assert!(
                    matches!(
                        target,
                        Some(browser::Target::NewChannel | browser::Target::Channel(_))
                    ),
                    "{target:?}"
                ),
                _ => assert!(
                    matches!(target, Some(browser::Target::Clip { .. })),
                    "{target:?}"
                ),
            }
        }
        // On the browser itself, nothing.
        assert_eq!(shell.drop_target(Point::new(100.0, 300.0)), None);
    }

    #[test]
    fn a_dropped_sample_is_registered_once_and_becomes_a_channel_or_a_clip() {
        let root = scratch("import-root");
        let source = scratch("import-source").join("730! Drumkit/Kick 44k.wav");
        wav(&source, 44_100, 4410);
        let mut desk = Desk::rooted(&root).unwrap();
        desk.begin_here().unwrap();
        let mut shell = Shell::with(Mixer::attach(desk).unwrap());
        let sample = xyn_shell_core::library::import(&source, &root, 48_000).unwrap();
        let _ = shell.update(Message::Library(browser::Act::Imported(
            browser::Target::NewChannel,
            Ok(sample.clone()),
        )));
        assert_eq!(shell.mixer.refused(), None);
        let channel = shell
            .mixer
            .strips()
            .iter()
            .find(|strip| strip.held.name == "Kick 44k")
            .expect("a channel named after the sample");
        assert_eq!(channel.look.kind, Kind::Instrument);
        let project = shell.mixer.project().clone();
        assert_eq!(project["assets"][&sample.sha256]["sampleRate"], 48_000);
        assert!(project["tracks"].to_string().contains(&sample.sha256));
        // Dropped on the playlist's second bar: an audio track of its own, and the clip there.
        let _ = shell.update(Message::Library(browser::Act::Imported(
            browser::Target::Clip {
                track: None,
                tick: 3840,
            },
            Ok(sample.clone()),
        )));
        assert_eq!(shell.mixer.refused(), None);
        let project = shell.mixer.project().clone();
        let clips: Vec<&serde_json::Value> = project["audioClips"]
            .as_object()
            .unwrap()
            .values()
            .collect();
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0]["lengthSamples"], 4800);
        assert_eq!(
            clips[0]["startSample"],
            xyn_shell_core::library::tick_to_sample(&project, 3840, 48_000)
        );
        let track = clips[0]["trackId"].as_str().unwrap();
        assert_eq!(shell.mixer.strip_of(track).unwrap().look.kind, Kind::Audio);
        assert_eq!(
            project["assets"].as_object().unwrap().len(),
            1,
            "registered once"
        );
    }

    #[test]
    fn a_sample_dropped_on_a_channel_keeps_its_other_zones_and_settings() {
        let (old, new) = ("a".repeat(64), "b".repeat(64));
        let project = json!({"tracks": {"t": {"sampler": {"zones": [
            {"sha256": old, "root_key": 36, "trim": [10, 400], "loop_points": [20, 300], "ping_pong": true, "gated": true},
            {"sha256": "c".repeat(64), "keys": [40, 40]},
        ]}}, "u": {}}});
        let (command, args) = browser::swap_sample(&project, "t", &new);
        assert_eq!(command, "instrument.set");
        let zones = args["sampler"]["zones"].as_array().unwrap();
        assert_eq!(zones.len(), 2);
        assert_eq!(
            zones[0],
            json!({"sha256": new, "root_key": 36, "gated": true})
        );
        assert_eq!(zones[1]["keys"], json!([40, 40]));
        // A track with no sampler yet: the sample on every key.
        let (command, args) = browser::swap_sample(&project, "u", &new);
        assert_eq!(command, "instrument.setSample");
        assert_eq!(args, json!({"trackId": "u", "asset": new}));
    }
}
