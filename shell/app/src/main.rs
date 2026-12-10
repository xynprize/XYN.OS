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
//! elsewhere shows. If the service does not answer yet, the shell keeps asking for ten seconds, then gives up.
//! `--demo` gives the shell a session of its own with the mockup's demo project instead.
//!
//! `XYN_SHELL_ANIMATE=1` moves the meters, sixty times a second, and `XYN_SHELL_UNCACHED=1` draws the still part
//! again every frame as well. Every sixty frames a line on stderr says how many have been drawn.
//!
//! `XYN_SHELL_EDITOR=1` is for the editor-window test (`editor-probe`): the shell prints its window's X11 id on
//! stdout, as a host would hand it to a plugin, and writes each press and key it gets to stderr.

use std::cell::Cell;
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use iced::widget::canvas::{self, Canvas, Frame, Geometry, LineCap, LineJoin, Path, Stroke, path};
use iced::widget::text::{LineHeight, Shaping};
use iced::widget::{Stack, button, column, container, image, row, scrollable, space, text};
use iced::{
    Background, Border, Color, Element, Event, Font, Length, Point, Radians, Rectangle, Renderer,
    Size, Subscription, Task, Theme, Vector, alignment, font, keyboard, mouse, window,
};
use xyn_shell_core::desk::Desk;
use xyn_shell_core::mixer::{Mixer, Refresh};
use xyn_shell_core::paint::{Anchor, Colour, Control, Design, Face, Hit, Layout, Shape, Sheet};
use xyn_shell_core::playlist::{Arrangement, Spot, Transport, View};

const BAR: f32 = 32.0;

/// The playlist's height when the window opens, and the least it may be made.
const PLAYLIST: f32 = 300.0;
const PLAYLIST_LEAST: f32 = 120.0;

/// The narrowest the window opens, so that the bar's words fit over a project of one or two tracks.
const NARROWEST: f32 = 720.0;

/// The widest the window opens: a 1280-pixel screen with room to spare. Strips past it are reached by scrolling
/// (the window can also be made wider).
const WIDEST: f32 = 1240.0;

/// The height of the scroll bar under the strips.
const SCROLL: f32 = 10.0;

/// The window's size when it opens, for strips `high` tall: the bar, the playlist and the strips, as wide as the
/// widest window, since the playlist uses the room.
fn window_size(high: f32) -> Size {
    Size::new(WIDEST, BAR + PLAYLIST + high + SCROLL)
}

/// The smallest the window may be made: the strips whole, so that no arm key or fader is cut off (they are placed
/// at fixed heights), some of the playlist, and no narrower than the narrowest window. Wider projects scroll
/// sideways instead.
fn least_size(high: f32) -> Size {
    Size::new(NARROWEST, BAR + PLAYLIST_LEAST + high + SCROLL)
}
const FRAME: Duration = Duration::from_micros(16_667);
/// How often a shell wired to a control service reads the project again.
const POLL: Duration = Duration::from_millis(250);

/// The mixer `main` opened, for the application to take when it starts.
static OPENED: Mutex<Option<Mixer>> = Mutex::new(None);

#[derive(Debug, Clone, Copy, PartialEq)]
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
}

struct Shell {
    mixer: Mixer,
    layout: Layout,
    arrangement: Arrangement,
    /// The transport as last read, and when.
    transport: Transport,
    heard: Instant,
    sprites: HashMap<(Sheet, u32), image::Handle>,
    /// The part that does not move, cut into layers, and a cache for each layer.
    layers: Vec<Vec<Shape>>,
    caches: Vec<canvas::Cache>,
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
    /// When the shell last read the control service's project.
    polled: Cell<Instant>,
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
        Self::with(opened.unwrap_or_else(Mixer::demo))
    }

    fn with(mixer: Mixer) -> Self {
        let layout = Layout::of(&mixer);
        let arrangement = Arrangement::of(&mixer);
        let transport = Transport::of(mixer.project());
        let shape = mixer.shape();
        // Every cell of every sheet, cut once. A canvas draws a whole image, so each cell is an image of its own.
        let mut sprites = HashMap::new();
        for sheet in Sheet::ALL {
            let (wide, high) = sheet.size();
            let side = match sheet {
                Sheet::Lights | Sheet::Keys => high,
                Sheet::FaderCap | Sheet::KnobBody => wide,
            };
            for left in (0..wide).step_by(side as usize) {
                let from =
                    xyn_shell_core::paint::Rect::new(left as f32, 0.0, side as f32, high as f32);
                let (cut_wide, cut_high, pixels) = sheet.cut(&from);
                sprites.insert(
                    (sheet, left),
                    image::Handle::from_rgba(cut_wide, cut_high, pixels),
                );
            }
        }
        let mut shell = Self {
            mixer,
            layout,
            arrangement,
            transport,
            heard: Instant::now(),
            sprites,
            layers: Vec::new(),
            caches: Vec::new(),
            held: None,
            shape,
            animate: std::env::var_os("XYN_SHELL_ANIMATE").is_some(),
            editor: std::env::var_os("XYN_SHELL_EDITOR").is_some(),
            uncached: std::env::var_os("XYN_SHELL_UNCACHED").is_some(),
            started: Instant::now(),
            frames: Cell::new(0),
            polled: Cell::new(Instant::now()),
        };
        shell.relayer();
        shell
    }

    /// Sorts the still part into layers again, after the mixer changed. A shape goes one layer above whatever
    /// lies under it that Iced would draw after it: a shape on a picture or on text, a picture on text.
    fn relayer(&mut self) {
        let rank = |shape: &Shape| match shape {
            Shape::Sprite { .. } => 1,
            Shape::Text { .. } => 2,
            _ => 0,
        };
        let shapes = self.layout.still(&self.mixer);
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
        self.layers = vec![Vec::new(); count];
        for (shape, layer) in shapes.into_iter().zip(on) {
            self.layers[layer].push(shape);
        }
        self.caches.resize_with(count, canvas::Cache::new);
        for cache in &self.caches {
            cache.clear();
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        // What the session refuses stays as it was, and the bar says why (`Mixer::status`).
        let _ = match message {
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
                Ok(())
            }
            Message::Unwired(control) => {
                self.mixer.tell(control.words());
                Ok(())
            }
            Message::AddTrack => self.mixer.add_track(),
            Message::Play => self.mixer.play(),
            Message::Stop => self.mixer.stop(),
            Message::Toggle if self.transport.playing => self.mixer.stop(),
            Message::Toggle => self.mixer.play(),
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
        self.listen();
        if self.mixer.shape() == self.shape {
            self.relayer();
            return Task::none();
        }
        self.shape = self.mixer.shape();
        self.layout = Layout::of(&self.mixer);
        self.relayer();
        let (_, high) = self.layout.size();
        window::latest().and_then(move |id| window::set_min_size(id, Some(least_size(high))))
    }

    /// Takes the transport the session last reported; the playhead runs on from it while playing.
    fn listen(&mut self) {
        let transport = Transport::of(self.mixer.project());
        if transport != self.transport {
            self.transport = transport;
            self.heard = Instant::now();
        }
    }

    /// Where the playhead is now, in ticks.
    fn playhead(&self) -> f64 {
        self.transport.at(self.heard.elapsed().as_secs_f32())
    }

    fn playlist(&self) -> Element<'_, Message> {
        Canvas::new(Playlist { shell: self })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        // Keys no widget took: Space plays and stops, Ctrl+Z takes back the last step.
        let keys = keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Space),
                ..
            } => Some(Message::Toggle),
            keyboard::Event::KeyPressed {
                key: keyboard::Key::Character(letter),
                modifiers,
                ..
            } if modifiers.command() && letter.as_str() == "z" => Some(Message::Undo),
            _ => None,
        });
        if self.editor {
            Subscription::batch([keys, window::open_events().map(Message::Opened)])
        } else {
            keys
        }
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
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new()
                    .width(SCROLL - 2.0)
                    .scroller_width(SCROLL - 2.0)
                    .spacing(2.0),
            ))
            .width(Length::Fill)
            .into()
    }

    fn view(&self) -> Element<'_, Message> {
        let design = Design::get();
        let ground = colour(design.raised);
        let key = |words: String, lit: Option<Colour>, message: Message| {
            button(text(words).font(face(Face::Label700)).size(12))
                .padding([3, 10])
                .on_press(message)
                .style(move |_, status| button::Style {
                    background: Some(Background::Color(colour(match lit {
                        Some(lit) => lit,
                        None if status == button::Status::Pressed => design.well,
                        None => design.control,
                    }))),
                    text_color: colour(if lit.is_some() {
                        design.on_accent
                    } else {
                        design.text
                    }),
                    border: Border {
                        color: colour(design.border),
                        width: 1.0,
                        radius: 3.0.into(),
                    },
                    ..button::Style::default()
                })
        };
        let playing = self.transport.playing;
        let counter = Transport::counter(
            self.playhead(),
            self.arrangement.beats_per_bar,
            self.arrangement.beat_ticks,
        );
        let mut bar = row![
            key(
                "Play".to_owned(),
                playing.then_some(design.play),
                Message::Play
            ),
            key("Stop".to_owned(), None, Message::Stop),
            text(counter)
                .font(face(Face::Mono600))
                .size(15)
                .color(colour(design.text)),
            text(format!("{:.1} BPM", self.transport.bpm))
                .font(face(Face::Mono400))
                .size(12)
                .color(colour(design.text_secondary)),
            key("Add track".to_owned(), None, Message::AddTrack),
            text(self.mixer.title())
                .font(face(Face::Label600))
                .size(13)
                .color(colour(design.text)),
            space::horizontal(),
            text(self.mixer.status())
                .font(face(Face::Label600))
                .size(12)
                .color(colour(design.text_secondary)),
        ]
        .spacing(10)
        .align_y(alignment::Vertical::Center);
        if self.mixer.engine_stopped() {
            bar = bar.push(key(
                "Restart engine".to_owned(),
                Some(design.accent),
                Message::RestartEngine,
            ));
        }
        let bar = bar.push(key("Undo".to_owned(), None, Message::Undo));
        column![
            container(bar)
                .padding([0, 8])
                .height(Length::Fixed(BAR))
                .width(Length::Fill)
                .align_y(alignment::Vertical::Center)
                .style(move |_| container::Style {
                    background: Some(Background::Color(ground)),
                    ..container::Style::default()
                }),
            self.playlist(),
            self.strips(),
        ]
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
                    if let Some(cell) = self.sprites.get(&(*sheet, from.x as u32)) {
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
                Sheet::KnobBody => 0.0,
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
/// the pointer. Its own state is whether a fader is held, so that it knows to follow the pointer.
#[derive(Debug)]
struct Strips<'a> {
    shell: &'a Shell,
    layer: Option<usize>,
}

impl canvas::Program<Message> for Strips<'_> {
    type State = bool;

    fn update(
        &self,
        held: &mut bool,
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
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let at = cursor.position_in(bounds)?;
                let message = match shell.layout.hit(&shell.mixer, at.x, at.y)? {
                    Hit::Fader(index) => {
                        *held = true;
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
            Event::Mouse(mouse::Event::CursorMoved { .. }) if *held => {
                // A held fader follows the pointer past the strips too, where the scrolling area hands the
                // position on as "levitating" rather than as over the canvas.
                let at = cursor.land().position()?;
                let position = shell.layout.fader_at(at.y - bounds.y);
                Some(canvas::Action::publish(Message::Moved(position)).and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if *held => {
                *held = false;
                Some(canvas::Action::publish(Message::Released))
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                let linked = shell.mixer.linked();
                if linked && *now >= shell.polled.get() + POLL {
                    shell.polled.set(*now);
                    return Some(canvas::Action::publish(Message::Poll));
                }
                let poll = linked.then(|| shell.polled.get() + POLL);
                let frame = shell.animate.then(|| *now + FRAME);
                Some(canvas::Action::request_redraw_at(
                    frame.into_iter().chain(poll).min()?,
                ))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _held: &bool,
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
        shell.paint(&mut moving, &shell.layout.meters(&shell.mixer, clock));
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

/// The playlist's canvas. Its own state is how far it is scrolled.
#[derive(Debug)]
struct Playlist<'a> {
    shell: &'a Shell,
}

impl Playlist<'_> {
    fn view(&self, scrolled: (f32, f32), bounds: Rectangle) -> View {
        View {
            left: scrolled.0,
            top: scrolled.1,
            width: bounds.width,
            height: bounds.height,
        }
        .clamped(&self.shell.arrangement)
    }
}

impl canvas::Program<Message> for Playlist<'_> {
    type State = (f32, f32);

    fn update(
        &self,
        scrolled: &mut (f32, f32),
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let shell = self.shell;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let at = cursor.position_in(bounds)?;
                let view = self.view(*scrolled, bounds);
                let message = match shell.arrangement.spot(&shell.mixer, view, at.x, at.y)? {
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
                cursor.position_in(bounds)?;
                let (x, y) = match delta {
                    mouse::ScrollDelta::Lines { x, y } => (x * 48.0, y * 48.0),
                    mouse::ScrollDelta::Pixels { x, y } => (*x, *y),
                };
                // The wheel scrolls the rows; with Shift, or a wheel that turns sideways, the bars.
                let sideways = SHIFT.with(Cell::get);
                let (x, y) = if sideways { (y, 0.0) } else { (x, y) };
                let view = View {
                    left: scrolled.0 - x,
                    top: scrolled.1 - y,
                    ..self.view(*scrolled, bounds)
                }
                .clamped(&shell.arrangement);
                *scrolled = (view.left, view.top);
                Some(canvas::Action::request_redraw().and_capture())
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                SHIFT.with(|shift| shift.set(modifiers.shift()));
                None
            }
            Event::Window(window::Event::RedrawRequested(now)) if shell.transport.playing => {
                Some(canvas::Action::request_redraw_at(*now + FRAME))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        scrolled: &(f32, f32),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let shell = self.shell;
        let view = self.view(*scrolled, bounds);
        let mut frame = Frame::new(renderer, bounds.size());
        shell.paint(
            &mut frame,
            &shell
                .arrangement
                .shapes(&shell.mixer, view, shell.playhead()),
        );
        vec![frame.into_geometry()]
    }
}

thread_local! {
    /// Whether Shift is held, for the playlist's wheel.
    static SHIFT: Cell<bool> = const { Cell::new(false) };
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
        (Some("--socket"), Some(path), None) => attach(path.into()),
        (Some("--demo"), None, None) => Mixer::demo(),
        (None, None, None) => match default_socket() {
            Some(socket) => attach(socket),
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
    let (_, high) = Layout::of(&mixer).size();
    if let Ok(mut opened) = OPENED.lock() {
        *opened = Some(mixer);
    }
    let mut app = iced::application(Shell::new, Shell::update, Shell::view)
        .title("XynOS")
        .theme(|_: &Shell| theme())
        .subscription(Shell::subscription)
        .window(window::Settings {
            size: window_size(high),
            min_size: Some(least_size(high)),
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
    use xyn_shell_core::mixer::seed;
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
            seed(&mut desk);
            desk.begin_here().unwrap();
            panic!("the service stopped: {}", desk.serve(&listener));
        });
        socket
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
            let _ = shell.update(*message);
        }
        sent
    }

    #[test]
    fn the_window_cannot_be_made_shorter_than_its_strips_and_some_playlist() {
        for high in [400.0, 520.0] {
            let opened = window_size(high);
            let least = least_size(high);
            assert!(least.height <= opened.height, "{high}");
            assert!(
                least.height >= BAR + PLAYLIST_LEAST + high + SCROLL,
                "the strips fit whole under the bar and some of the playlist"
            );
            assert!(least.width <= opened.width, "{high}");
        }
    }

    /// Presses the playlist, in a view of the given size, and hands what it published to the shell.
    fn press_playlist(shell: &mut Shell, size: Size, x: f32, y: f32) -> Vec<Message> {
        let mut ui = Simulator::with_size(settings(), size, shell.playlist());
        let at = Point::new(x, y);
        ui.point_at(at);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
            press().unwrap(),
        ]);
        let sent: Vec<Message> = ui.into_messages().collect();
        for message in &sent {
            let _ = shell.update(*message);
        }
        sent
    }

    #[test]
    fn the_playlist_places_patterns_moves_the_playhead_and_mutes() {
        use xyn_shell_core::playlist::{BAR_WIDTH, HEAD, ROW, RULER};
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
        assert_eq!(
            shell.arrangement.blocks[0].marks.len(),
            4,
            "a beat on each quarter"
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
        let sent = press_playlist(&mut shell, size, 34.0, middle + 7.0);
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
        let window = window_size(high);
        assert!(
            wide > WIDEST && window.width == WIDEST,
            "{wide} wide opens at {}",
            window.width
        );
        let last = shell.mixer.strips().len() - 1;
        let left = shell
            .layout
            .columns()
            .iter()
            .find_map(|(left, column)| (*column == Column::Strip(last)).then_some(*left))
            .expect("the last strip has a column");
        assert!(left > window.width, "the last strip starts out of sight");
        assert!(!shell.mixer.strips()[last].held.armed);
        // Scroll all the way to the right, then press the last strip's arm key where it shows now.
        let mut ui = Simulator::with_size(
            settings(),
            Size::new(window.width, high + SCROLL),
            shell.strips(),
        );
        let over = Point::new(window.width / 2.0, high / 2.0);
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
        let key = Point::new(left - (wide - window.width) + 9.0, 331.0);
        ui.point_at(key);
        let _ = ui.simulate([
            Event::Mouse(mouse::Event::CursorMoved { position: key }),
            press().unwrap(),
        ]);
        let sent: Vec<Message> = ui.into_messages().collect();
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
}
