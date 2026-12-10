//! The XynOS shell: the DAOS's own window, in Iced (chosen in the D06 spike, `spikes/shell-toolkit/SPIKE.md`).
//! Today it is the mixer's strips, on the control service `xynd`.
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
use xyn_shell_core::paint::{Anchor, Colour, Design, Face, Hit, Layout, Shape, Sheet};

const BAR: f32 = 28.0;

/// The narrowest the window opens, so that the bar's words fit over a project of one or two tracks.
const NARROWEST: f32 = 720.0;

/// The widest the window opens: a 1280-pixel screen with room to spare. Strips past it are reached by scrolling
/// (the window can also be made wider).
const WIDEST: f32 = 1240.0;

/// The height of the scroll bar under the strips.
const SCROLL: f32 = 10.0;

/// The window's size for strips that take `wide` by `high`.
fn window_size(wide: f32, high: f32) -> Size {
    Size::new(wide.clamp(NARROWEST, WIDEST), high + BAR + SCROLL)
}

/// The smallest the window may be made: as tall as the strips, so that no arm key or fader is cut off (they are
/// placed at fixed heights), and no narrower than the narrowest window. Wider projects scroll sideways instead.
fn least_size(high: f32) -> Size {
    Size::new(NARROWEST, high + BAR + SCROLL)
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
    Select(usize),
    Undo,
    /// The window is open (`XYN_SHELL_EDITOR`).
    Opened(window::Id),
    /// Time to read the control service's project again.
    Poll,
}

struct Shell {
    mixer: Mixer,
    layout: Layout,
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
            Message::Select(index) => {
                self.mixer.select(index);
                Ok(())
            }
            Message::Undo => self.mixer.undo(),
            // On a failure the bar says why (`Mixer::status`), and the next poll tries again.
            Message::Poll => match self.mixer.refresh() {
                Ok(Refresh::Same) => return Task::none(),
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
        if self.mixer.shape() == self.shape {
            self.relayer();
            return Task::none();
        }
        self.shape = self.mixer.shape();
        self.layout = Layout::of(&self.mixer);
        self.relayer();
        let (wide, high) = self.layout.size();
        window::latest().and_then(move |id| {
            Task::batch([
                window::set_min_size(id, Some(least_size(high))),
                window::resize(id, window_size(wide, high)),
            ])
        })
    }

    fn subscription(&self) -> Subscription<Message> {
        if self.editor {
            window::open_events().map(Message::Opened)
        } else {
            Subscription::none()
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
        let bar = row![
            text(self.mixer.title())
                .font(face(Face::Label600))
                .size(13)
                .color(colour(design.text)),
            space::horizontal(),
            text(self.mixer.status())
                .font(face(Face::Label600))
                .size(12)
                .color(colour(design.text_secondary)),
            button(text("Undo").font(face(Face::Label600)).size(12))
                .padding([2, 8])
                .on_press(Message::Undo)
                .style(move |_, status| button::Style {
                    background: Some(Background::Color(colour(
                        if status == button::Status::Pressed {
                            design.well
                        } else {
                            design.control
                        }
                    ))),
                    text_color: colour(design.text),
                    border: Border {
                        color: colour(design.border),
                        width: 1.0,
                        radius: 3.0.into(),
                    },
                    ..button::Style::default()
                }),
        ]
        .spacing(8)
        .align_y(alignment::Vertical::Center);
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
                    Hit::Select(index) => Message::Select(index),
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
    let (wide, high) = Layout::of(&mixer).size();
    if let Ok(mut opened) = OPENED.lock() {
        *opened = Some(mixer);
    }
    let mut app = iced::application(Shell::new, Shell::update, Shell::view)
        .title("XynOS")
        .theme(|_: &Shell| theme())
        .subscription(Shell::subscription)
        .window(window::Settings {
            size: window_size(wide, high),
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
    fn the_window_cannot_be_made_shorter_than_its_strips() {
        for (wide, high) in [(300.0, 400.0), (900.0, 520.0), (4000.0, 520.0)] {
            let opened = window_size(wide, high);
            let least = least_size(high);
            assert_eq!(least.height, opened.height, "{wide} x {high}");
            assert!(least.height >= high + BAR, "the strips fit under the bar");
            assert!(least.width <= opened.width, "{wide} x {high}");
        }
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
        let window = window_size(wide, high);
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
        // Its light, its knobs, its phase key and its effects key are pictures: a press publishes nothing.
        for (x, y) in [
            (130.0, 82.0),
            (130.0, 100.0),
            (130.0, 126.0),
            (121.0, 145.0),
            (139.0, 331.0),
        ] {
            assert_eq!(act(&mut shell, &[(x, y, press())]), [], "at {x}, {y}");
        }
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
