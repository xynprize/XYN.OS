//! The browser's list (`xyn_shell_core::library`) and the strip at its foot, as FL Studio's browser works: a
//! press on a folder opens it, a press on a sample chooses it and plays it, and a sample dragged onto the channel
//! rack becomes a channel (or the channel's sample, dropped on one), and dragged onto the playlist becomes an
//! audio clip at the bar it is dropped on.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use iced::widget::canvas::{self, Geometry};
use iced::widget::{container, pin, text};
use iced::{Background, Border, Element, Event, Point, Rectangle, Renderer, Task, Theme, mouse};
use serde_json::json;
use xyn_shell_core::channel::projects_root;
use xyn_shell_core::chrome;
use xyn_shell_core::hint::{Over, Setting};
use xyn_shell_core::library::{self, Details, Imported, Kind as RowKind, Row};
use xyn_shell_core::mixer::{Kind, new_id};
use xyn_shell_core::paint::{Design, Face};
use xyn_shell_core::playlist::{HEAD, Spot, View};
use xyn_shell_core::system::DEFAULT_RATE;
use xyn_shell_core::windows::Window;

use crate::{Message, Shell, colour, face, watch};

/// How far the pointer moves, pressed on a sample, before it is a drag rather than a press.
const DRAG: f32 = 6.0;
/// Columns of the chosen sample's picture.
const COLUMNS: usize = 220;

/// What the browser does.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// A row was pressed, at this point of the page.
    Press(usize, Point),
    /// The wheel over the list, by this many points down.
    Scroll(f32),
    /// The pointer moved, with a sample held.
    Carried(Point),
    /// The held sample was let go.
    Dropped,
    /// A chosen sample was read, for the strip at the foot.
    Inspected(PathBuf, Result<Details, String>),
    /// A dropped sample was brought into the projects root, for this place.
    Imported(Target, Result<Imported, String>),
}

/// Where a dropped sample goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A new channel of the rack that plays it.
    NewChannel,
    /// This instrument track's sample.
    Channel(String),
    /// An audio clip at this tick, on this audio track, or on a new one.
    Clip { track: Option<String>, tick: u64 },
}

/// A sample held by the pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct Carry {
    pub path: PathBuf,
    pub name: String,
    pub from: Point,
    pub at: Point,
}

impl Carry {
    fn moved(&self) -> bool {
        self.from.distance(self.at) >= DRAG
    }
}

/// The pointer's moves and its release, from anywhere in the window, while a sample is held: the drop may be on
/// a window that takes the pointer itself.
pub fn carried(event: Event, _: iced::event::Status, _: iced::window::Id) -> Option<Message> {
    match event {
        Event::Mouse(mouse::Event::CursorMoved { position }) => {
            Some(Message::Library(Act::Carried(position)))
        }
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
            Some(Message::Library(Act::Dropped))
        }
        _ => None,
    }
}

/// The sound a chosen sample is heard through: PipeWire's player, or the older ones.
const PLAYERS: [&str; 3] = ["pw-play", "paplay", "aplay"];

impl Shell {
    /// The browser's rows as the project and the folders stand.
    pub(crate) fn browser_rows(&self) -> Vec<Row> {
        self.library.rows(chrome::project_rows(&self.mixer))
    }

    /// Takes the folders Settings keeps, when they changed.
    pub(crate) fn follow_settings(&mut self) {
        if self.library.folders() != self.settings.browser_folders() {
            self.library
                .set_folders(self.settings.browser_folders().to_vec());
            self.clamp_browser();
        }
    }

    pub(crate) fn library_act(&mut self, act: Act) -> Task<Message> {
        match act {
            Act::Press(index, at) => {
                let Some(row) = self.browser_rows().into_iter().nth(index) else {
                    return Task::none();
                };
                match (row.kind, row.path) {
                    (RowKind::Section { .. }, _) => {
                        self.library.project_open = !self.library.project_open;
                    }
                    (RowKind::Folder { .. }, Some(path)) => self.library.toggle(&path),
                    (RowKind::Sample, Some(path)) => {
                        self.carry = Some(Carry {
                            path: path.clone(),
                            name: row.name,
                            from: at,
                            at,
                        });
                        self.preview(&path);
                        if self.library.chosen.as_deref() != Some(path.as_path()) {
                            self.library.chosen = Some(path.clone());
                            self.library.details = None;
                            let read = path.clone();
                            return Task::perform(
                                async move { library::inspect(&read, COLUMNS) },
                                move |details| {
                                    Message::Library(Act::Inspected(path.clone(), details))
                                },
                            );
                        }
                    }
                    _ => {}
                }
                self.clamp_browser();
            }
            Act::Scroll(by) => {
                self.library.scroll += by;
                self.clamp_browser();
            }
            Act::Carried(at) => {
                if let Some(carry) = &mut self.carry {
                    carry.at = at;
                }
            }
            Act::Dropped => {
                let Some(carry) = self.carry.take() else {
                    return Task::none();
                };
                if !carry.moved() {
                    return Task::none();
                }
                let Some(target) = self.drop_target(carry.at) else {
                    if self.windows.hit(carry.at.x, carry.at.y).is_some() {
                        self.mixer
                            .tell("Drop a sample on the channel rack or the playlist");
                    }
                    return Task::none();
                };
                let Some(root) = projects_root() else {
                    self.mixer
                        .tell("HOME is not set: there is no projects folder");
                    return Task::none();
                };
                let rate = self.settings.engine_rate().unwrap_or(DEFAULT_RATE);
                let source = carry.path;
                return Task::perform(
                    async move { library::import(&source, &root, rate) },
                    move |imported| Message::Library(Act::Imported(target.clone(), imported)),
                );
            }
            Act::Inspected(path, details) => {
                if self.library.chosen.as_deref() == Some(path.as_path()) {
                    self.library.details = Some(details);
                }
            }
            Act::Imported(target, Ok(sample)) => {
                let _ = self.place_sample(target, &sample);
            }
            Act::Imported(_, Err(why)) => self.mixer.tell(why),
        }
        Task::none()
    }

    fn clamp_browser(&mut self) {
        let reach = chrome::tree_reach(self.browser_rows().len(), chrome::TREE.h);
        self.library.scroll = self.library.scroll.clamp(0.0, reach);
    }

    /// Plays a chosen sample, stopping the one before.
    fn preview(&mut self, path: &Path) {
        self.stop_preview();
        self.previewed = Some(path.to_owned());
        if cfg!(test) {
            return;
        }
        self.play_with(path, 0);
    }

    /// Plays a sample with the first player from `from` on that starts.
    fn play_with(&mut self, path: &Path, from: usize) {
        for (index, player) in PLAYERS.iter().enumerate().skip(from) {
            match Command::new(player)
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => {
                    self.player = Some((watch::Player::new(child), index));
                    return;
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => {
                    self.mixer.tell(format!("{player} could not start: {err}"));
                    return;
                }
            }
        }
        self.mixer.tell(if from == 0 {
            "No player to hear samples with (pw-play, paplay or aplay)"
        } else {
            "The sample could not be played (pw-play, paplay and aplay all failed)"
        });
    }

    /// Called as the shell polls: a player that finished is gathered, and one that failed hands the sample to the
    /// next player.
    pub(crate) fn follow_preview(&mut self) {
        let Some((child, index)) = &mut self.player else {
            return;
        };
        let index = *index;
        let status = child.lock().try_wait();
        match status {
            Ok(None) => {}
            Ok(Some(status)) => {
                self.player = None;
                if !status.success()
                    && let Some(path) = self.previewed.clone()
                {
                    self.play_with(&path, index + 1);
                }
            }
            Err(_) => self.player = None,
        }
    }

    /// Stops the sample playing: stopped on purpose, it is not handed to another player.
    pub(crate) fn stop_preview(&mut self) {
        if let Some((child, _)) = self.player.take() {
            let mut child = child.lock();
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Where a sample dropped at a point of the page goes: the channel rack or the playlist under it.
    pub(crate) fn drop_target(&self, at: Point) -> Option<Target> {
        let (window, _) = self.windows.hit(at.x, at.y)?;
        let placed = self
            .windows
            .shown()
            .find(|placed| placed.window == window)?;
        let content = chrome::content(window, placed.rect);
        let (x, y) = (at.x - content.x, at.y - content.y);
        let strips = self.mixer.strips();
        let kind_of = |index: usize| strips.get(index).map(|strip| strip.look.kind);
        match window {
            Window::ChannelRack => {
                let view = self.rack_view(content.w, content.h);
                // Anywhere on a row, between its steps too, is that row.
                let line = self.rack.line_at(view, y);
                let strip = line.and_then(|line| self.rack.lines.get(line)?.strip);
                Some(match strip {
                    Some(index) if kind_of(index) == Some(Kind::Instrument) => {
                        Target::Channel(strips[index].id.clone())
                    }
                    _ => Target::NewChannel,
                })
            }
            Window::Playlist => {
                let (left, top) = self.scrolled.playlist.get();
                let view = View {
                    left,
                    top,
                    width: content.w,
                    height: content.h,
                }
                .clamped(&self.arrangement);
                let bar = self.arrangement.bar_ticks();
                let tick_here = || {
                    let ticks = self.arrangement.tick_at(view, x.max(HEAD)).max(0.0);
                    ((ticks / bar).floor() * bar) as u64
                };
                let audio = |index: usize| {
                    (kind_of(index) == Some(Kind::Audio)).then(|| strips[index].id.clone())
                };
                Some(match self.arrangement.spot(&self.mixer, view, x, y) {
                    Some(Spot::Place(index, tick)) => Target::Clip {
                        track: audio(index),
                        tick,
                    },
                    Some(
                        Spot::Clip(index)
                        | Spot::Select(index)
                        | Spot::Light(index)
                        | Spot::Arm(index),
                    ) => Target::Clip {
                        track: audio(index),
                        tick: tick_here(),
                    },
                    _ => Target::Clip {
                        track: None,
                        tick: tick_here(),
                    },
                })
            }
            _ => None,
        }
    }

    /// Puts a sample brought into the projects root where it was dropped, all in one step for undo.
    fn place_sample(
        &mut self,
        target: Target,
        sample: &Imported,
    ) -> Result<(), xyn_shell_core::mixer::Refusal> {
        let mut edits: Vec<(&str, serde_json::Value)> = Vec::new();
        if self.mixer.project()["assets"].get(&sample.sha256).is_none() {
            edits.push((
                "asset.register",
                json!({"sha256": sample.sha256, "path": sample.path,
                    "sampleRate": sample.sample_rate, "frames": sample.frames}),
            ));
        }
        let selected = match target {
            Target::NewChannel => {
                let id = new_id();
                edits.push((
                    "track.create",
                    json!({"trackId": id, "name": sample.name, "kind": "instrument"}),
                ));
                edits.push((
                    "instrument.setSample",
                    json!({"trackId": id, "asset": sample.sha256}),
                ));
                Some(id)
            }
            Target::Channel(id) => {
                edits.push(swap_sample(self.mixer.project(), &id, &sample.sha256));
                Some(id)
            }
            Target::Clip { track, tick } => {
                let id = track.unwrap_or_else(|| {
                    let id = new_id();
                    edits.push((
                        "track.create",
                        json!({"trackId": id, "name": sample.name, "kind": "audio"}),
                    ));
                    id
                });
                let start = library::tick_to_sample(self.mixer.project(), tick, sample.sample_rate);
                edits.push((
                    "audioClip.place",
                    json!({"clipId": new_id(), "trackId": id, "assetSha256": sample.sha256,
                        "startSample": start, "offsetSamples": 0, "lengthSamples": sample.frames}),
                ));
                Some(id)
            }
        };
        // A swap copies the channel's zones as last read: it applies only if the project has not changed since,
        // so that a newer edit elsewhere is not put back.
        let label = format!("Add {}", sample.name);
        if edits
            .iter()
            .any(|(command, _)| *command == "instrument.set")
        {
            self.mixer.replace_together(&label, &edits)?;
        } else {
            self.mixer.edit_together(&label, &edits)?;
        }
        if let Some(id) = selected {
            // Open channel settings on this channel read it again, so that their next edit does not put the old
            // sample back.
            if self.channel.as_ref().is_some_and(|open| open.track == id) {
                self.channel = Some(xyn_shell_core::channel::Channel::open(&self.mixer, &id));
            }
            if let Some(index) = self.mixer.index_of(&id) {
                self.mixer.select(index);
            }
        }
        Ok(())
    }

    /// The name of the held sample, by the pointer, while it is dragged.
    pub(crate) fn carried_name(&self) -> Option<Element<'_, Message>> {
        let carry = self.carry.as_ref().filter(|carry| carry.moved())?;
        let d = Design::get();
        let label = container(
            text(&carry.name)
                .font(face(Face::Ui400))
                .size(12)
                .color(colour(d.text)),
        )
        .padding([3, 8])
        .style(move |_| container::Style {
            background: Some(Background::Color(colour(d.raised))),
            border: Border {
                color: colour(d.accent),
                width: 1.0,
                radius: 4.0.into(),
            },
            ..container::Style::default()
        });
        Some(
            pin(label)
                .position(Point::new(carry.at.x + 14.0, carry.at.y + 10.0))
                .into(),
        )
    }
}

/// The edit that puts a sample on an instrument track. A track whose sampler has zones keeps them, with their
/// keys, envelopes and the rest: only the first zone's sample changes, without the trim and loop points, which
/// count frames of the old sample (and ping-pong, which needs them). A track with no sampler gets one that plays the sample on every key.
pub fn swap_sample(
    project: &serde_json::Value,
    track: &str,
    sha256: &str,
) -> (&'static str, serde_json::Value) {
    let zones = project["tracks"][track]["sampler"]["zones"]
        .as_array()
        .filter(|zones| !zones.is_empty());
    match zones {
        Some(zones) => {
            let mut zones = zones.clone();
            if let Some(first) = zones[0].as_object_mut() {
                first.insert("sha256".into(), json!(sha256));
                first.remove("trim");
                first.remove("loop_points");
                // Ping-pong bounces between loop points, which are gone.
                first.remove("ping_pong");
            }
            (
                "instrument.set",
                json!({"trackId": track, "sampler": {"zones": zones}}),
            )
        }
        None => (
            "instrument.setSample",
            json!({"trackId": track, "asset": sha256}),
        ),
    }
}

/// The browser's list.
#[derive(Debug)]
pub struct Tree<'a> {
    pub shell: &'a Shell,
}

/// The row the pointer is over.
#[derive(Debug, Default)]
pub struct TreeState {
    over: Option<usize>,
    named: Option<Over>,
}

/// What the hint line says over a row.
fn hint(kind: &RowKind) -> Option<Over> {
    let (name, does) = match kind {
        RowKind::Sample => (
            "Sample",
            "Click to hear it; drag it onto the channel rack or the playlist",
        ),
        RowKind::Folder { .. } => ("Folder", "Click to open or close it"),
        RowKind::Section { .. } => ("Current project", "Click to open or close it"),
        _ => return None,
    };
    Some(Over::Setting(Setting { name, does }))
}

impl canvas::Program<Message> for Tree<'_> {
    type State = TreeState;

    fn update(
        &self,
        state: &mut TreeState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let shell = self.shell;
        let row_at = |cursor: mouse::Cursor| {
            let at = cursor.position_in(bounds)?;
            let index = ((at.y + shell.library.scroll) / library::ROW) as usize;
            Some(index)
        };
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                let rows = shell.browser_rows();
                let now = row_at(cursor).filter(|&index| index < rows.len());
                if now == state.over {
                    return None;
                }
                shell.tree_cache.clear();
                state.over = now;
                let named = now.and_then(|index| hint(&rows[index].kind));
                if named == state.named {
                    return Some(canvas::Action::request_redraw());
                }
                let message = match (named, state.named.take()) {
                    (Some(over), _) => Message::Hover(over),
                    (None, Some(gone)) => Message::Unhover(gone),
                    (None, None) => return Some(canvas::Action::request_redraw()),
                };
                state.named = named;
                Some(canvas::Action::publish(message))
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                cursor.position_in(bounds)?;
                let by = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => -y * library::ROW * 3.0,
                    mouse::ScrollDelta::Pixels { y, .. } => -y,
                };
                Some(canvas::Action::publish(Message::Library(Act::Scroll(by))).and_capture())
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let index = row_at(cursor)?;
                let at = cursor.position()?;
                Some(canvas::Action::publish(Message::Library(Act::Press(index, at))).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &TreeState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let cache = &self.shell.tree_cache;
        if self.shell.uncached {
            cache.clear();
        }
        vec![cache.draw(renderer, bounds.size(), |frame| {
            let library = &self.shell.library;
            let shapes = chrome::tree(
                &self.shell.browser_rows(),
                library.chosen.as_deref(),
                state.over,
                library.scroll,
                bounds.width,
                bounds.height,
            );
            self.shell.paint(frame, &shapes);
        })]
    }
}

/// The strip at the browser's foot: the chosen sample.
#[derive(Debug)]
pub struct Chosen<'a> {
    pub shell: &'a Shell,
}

impl canvas::Program<Message> for Chosen<'_> {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let cache = &self.shell.chosen_cache;
        if self.shell.uncached {
            cache.clear();
        }
        vec![cache.draw(renderer, bounds.size(), |frame| {
            let library = &self.shell.library;
            let name = library
                .chosen
                .as_deref()
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned());
            let (details, problem) = match &library.details {
                Some(Ok(details)) => (Some(details), None),
                Some(Err(why)) => (None, Some(why.as_str())),
                None => (None, None),
            };
            let shapes = chrome::details(
                details,
                problem,
                name.as_deref(),
                bounds.width,
                bounds.height,
            );
            self.shell.paint(frame, &shapes);
        })]
    }
}
