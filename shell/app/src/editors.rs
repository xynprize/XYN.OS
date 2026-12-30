//! The channel rack and the piano roll in Iced: one canvas each, drawing the shapes of `xyn_shell_core::rack`
//! and `xyn_shell_core::roll`, and turning presses into the shell's messages. What a press does to the project is
//! done in the core, through the session (`Rack::press_step`, `Roll::apply`).

use iced::widget::canvas::{self, Geometry};
use iced::{Event, Rectangle, Renderer, Theme, mouse, window};
use xyn_shell_core::hint::Over;
use xyn_shell_core::mixer::db_to_fader;
use xyn_shell_core::rack::{self, View};
use xyn_shell_core::roll::{self, Drag, Edit, SNAPS, Tool};

use xyn_shell_core::hint::action;
use xyn_shell_core::keys::{Key, scope};
use xyn_shell_core::windows::Window;

use crate::{
    FRAME, Message, Shell, ZOOM_STEP, button_key, control_press, gesture, hover, light_press,
    notches, turn,
};

/// How far a level knob turns for a pixel of drag: the whole way in 120 pixels.
const KNOB_TRAVEL: f32 = 120.0;

/// Lines of the wheel to pixels.
fn wheel(delta: &mouse::ScrollDelta) -> (f32, f32) {
    match delta {
        mouse::ScrollDelta::Lines { x, y } => (x * 48.0, y * 48.0),
        mouse::ScrollDelta::Pixels { x, y } => (*x, *y),
    }
}

/// The channel rack's canvas.
#[derive(Debug)]
pub struct Rack<'a> {
    pub shell: &'a Shell,
}

/// The rack's own state: a level knob held (where it started and the press's height), and what the pointer was
/// last over. How far it is scrolled is the shell's (`Shell::rack_view`).
#[derive(Debug, Default)]
pub struct RackState {
    knob: Option<(f32, f32)>,
    over: Option<Over>,
}

impl Rack<'_> {
    fn view(&self, bounds: Rectangle) -> View {
        self.shell.rack_view(bounds.width, bounds.height)
    }
}

impl canvas::Program<Message> for Rack<'_> {
    type State = RackState;

    fn update(
        &self,
        state: &mut RackState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let shell = self.shell;
        let view = self.view(bounds);
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some((from, y)) = state.knob {
                    let at = cursor.land().position()?;
                    // The press was taken in the canvas's own coordinates; the pointer comes in the window's.
                    let position = (from + (y - (at.y - bounds.y)) / KNOB_TRAVEL).clamp(0.0, 1.0);
                    return Some(canvas::Action::publish(Message::Moved(position)).and_capture());
                }
                let now = cursor
                    .position_in(bounds)
                    .and_then(|at| shell.rack.spot(view, at.x, at.y))
                    .map(Over::Rack);
                hover(&mut state.over, now)
            }
            Event::Mouse(mouse::Event::CursorLeft) => hover(&mut state.over, None),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let at = cursor.position_in(bounds)?;
                // The rack is a window over the playlist: a press on no control of it stops here.
                let Some(spot) = shell.rack.spot(view, at.x, at.y) else {
                    return Some(canvas::Action::capture());
                };
                let message = match spot {
                    rack::Spot::Light(index) => Message::Mute(index),
                    rack::Spot::Pan(_) => Message::Told("Pan has no engine call yet"),
                    rack::Spot::Swing => Message::Told("Swing has no engine call yet"),
                    rack::Spot::Level(index) => {
                        let from = db_to_fader(shell.mixer.strips()[index].held.gain_db);
                        state.knob = Some((from, at.y));
                        Message::Grabbed(index, from)
                    }
                    rack::Spot::Choose(line) => Message::Choose(line),
                    rack::Spot::Step(line, step) => Message::Step(line, step),
                    rack::Spot::Add => Message::AddTrack,
                };
                Some(canvas::Action::publish(message).and_capture())
            }
            // Right-click: a mute light solos, a level knob goes back to 0 dB, a lit step goes out. Nothing else
            // reaches the playlist under the rack.
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let at = cursor.position_in(bounds)?;
                let message = button_key(*button).and_then(|key| {
                    match shell.rack.spot(view, at.x, at.y)? {
                        rack::Spot::Light(index) => light_press(shell, index, key),
                        rack::Spot::Level(index) => control_press(shell, index, key),
                        // A channel's button, right-clicked: its channel settings.
                        rack::Spot::Choose(line) if key == Key::RightClick => {
                            Some(Message::OpenChannel(line))
                        }
                        rack::Spot::Step(line, step)
                            if shell.keys.target_in(scope::CHANNEL_RACK, gesture(key))
                                == Some(action::DELETE) =>
                        {
                            let lit = shell
                                .rack
                                .lines
                                .get(line)?
                                .pattern
                                .as_ref()?
                                .steps
                                .get(step)?;
                            (*lit > 0).then_some(Message::Step(line, step))
                        }
                        _ => None,
                    }
                });
                Some(match message {
                    Some(message) => canvas::Action::publish(message).and_capture(),
                    None => canvas::Action::capture(),
                })
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.knob.is_some() =>
            {
                state.knob = None;
                Some(canvas::Action::publish(Message::Released))
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let at = cursor.position_in(bounds)?;
                // Over a level knob the wheel turns it; elsewhere it scrolls, as the keymap says.
                // A gesture the knob does not take (Shift, or sideways) scrolls the rack as anywhere else.
                match shell.rack.spot(view, at.x, at.y) {
                    Some(rack::Spot::Level(index)) => {
                        if let Some(message) = turn(shell, index, delta) {
                            return Some(canvas::Action::publish(message).and_capture());
                        }
                    }
                    Some(rack::Spot::Pan(index)) if turn(shell, index, delta).is_some() => {
                        return Some(
                            canvas::Action::publish(Message::Told("Pan has no engine call yet"))
                                .and_capture(),
                        );
                    }
                    _ => {}
                }
                let (x, y) = wheel(delta);
                let (x, y) = match shell
                    .keys
                    .target_in(scope::CHANNEL_RACK, gesture(Key::Wheel))
                {
                    Some(action::SCROLL_X) => (y + x, 0.0),
                    Some(action::SCROLL_Y) => (x, y),
                    _ => return Some(canvas::Action::capture()),
                };
                let moved = shell.rack.clamped(View {
                    left: view.left - x,
                    top: view.top - y,
                    ..view
                });
                shell.rack_cache.clear();
                shell.scrolled.rack.set((moved.left, moved.top));
                Some(canvas::Action::request_redraw().and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &RackState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let shell = self.shell;
        let _ = state;
        if shell.uncached {
            shell.rack_cache.clear();
        }
        vec![shell.rack_cache.draw(renderer, bounds.size(), |frame| {
            shell.paint(frame, &shell.rack.shapes(&shell.mixer, self.view(bounds)));
        })]
    }
}

/// A note taken hold of: where the press was, the drag so far, and the note by its id, since the list may change
/// under the drag (an Undo, or an edit made elsewhere) and another note may come to stand at its place.
#[derive(Debug)]
struct Held {
    from: (f32, f32),
    drag: Drag,
    id: String,
}

impl Held {
    /// Whether the pointer is still within 2 px of the press, where a release only selects the note.
    fn still(&self) -> bool {
        self.drag.dx.abs() < 2.0 && self.drag.dy.abs() < 2.0
    }

    /// The drag with the note's place in the list as it is now, or none if the note is gone.
    fn now(&self, sheet: &roll::Sheet) -> Option<Drag> {
        let note = sheet
            .pattern
            .as_ref()?
            .notes
            .iter()
            .position(|note| note.id == self.id)?;
        Some(Drag { note, ..self.drag })
    }
}

/// The piano roll's canvas.
#[derive(Debug)]
pub struct Roll<'a> {
    pub shell: &'a Shell,
}

/// The roll's own state: a note held (where the press was, and the drag so far), and what the pointer was last
/// over. How far it is scrolled is the shell's.
#[derive(Debug, Default)]
pub struct RollState {
    held: Option<Held>,
    over: Option<Over>,
}

impl Roll<'_> {
    fn view(&self, bounds: Rectangle) -> View {
        roll_view(self.shell, bounds.width, bounds.height)
    }
}

/// The piano roll's view at this size, scrolled as it was left (to the notes, the first time).
pub fn roll_view(shell: &Shell, width: f32, height: f32) -> View {
    let sheet = &shell.sheet;
    let view = View {
        left: 0.0,
        top: 0.0,
        width,
        height,
    };
    let (left, top) = shell
        .scrolled
        .roll
        .get()
        .unwrap_or((0.0, sheet.first_top(view)));
    sheet.clamped(View { left, top, ..view })
}

impl canvas::Program<Message> for Roll<'_> {
    type State = RollState;

    fn update(
        &self,
        state: &mut RollState,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let shell = self.shell;
        let sheet = &shell.sheet;
        let roll = &shell.roll;
        let view = self.view(bounds);
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(held) = &mut state.held {
                    let at = cursor.land().position()?;
                    held.drag.dx = at.x - bounds.x - held.from.0;
                    held.drag.dy = at.y - bounds.y - held.from.1;
                    return Some(canvas::Action::request_redraw().and_capture());
                }
                let now = cursor
                    .position_in(bounds)
                    .and_then(|at| sheet.spot(roll, view, at.x, at.y))
                    .map(Over::Roll);
                hover(&mut state.over, now)
            }
            Event::Mouse(mouse::Event::CursorLeft) => hover(&mut state.over, None),
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let at = cursor.position_in(bounds)?;
                let spot = sheet.spot(roll, view, at.x, at.y)?;
                let edit = match (button, spot, roll.tool) {
                    (mouse::Button::Left, roll::Spot::Tool(tool), _) => Edit::Tool(tool),
                    (mouse::Button::Left, roll::Spot::Snap, _) => Edit::Snap,
                    (mouse::Button::Right, roll::Spot::Note(note, _), _)
                        if shell
                            .keys
                            .target_in(scope::PIANO_ROLL, gesture(Key::RightClick))
                            == Some(action::DELETE) =>
                    {
                        Edit::Remove(note)
                    }
                    (mouse::Button::Left, roll::Spot::Note(note, _), Tool::Delete) => {
                        Edit::Remove(note)
                    }
                    (mouse::Button::Left, roll::Spot::Note(note, edge), Tool::Draw) => {
                        state.held = sheet
                            .pattern
                            .as_ref()
                            .and_then(|pattern| pattern.notes.get(note))
                            .map(|held| Held {
                                from: (at.x, at.y),
                                drag: Drag {
                                    note,
                                    edge,
                                    dx: 0.0,
                                    dy: 0.0,
                                },
                                id: held.id.clone(),
                            });
                        Edit::Select(note)
                    }
                    (mouse::Button::Left, roll::Spot::Grid(tick, pitch), Tool::Draw) => {
                        Edit::Add { tick, pitch }
                    }
                    (mouse::Button::Left, roll::Spot::Velocity(note, velocity), _) => {
                        Edit::Velocity { note, velocity }
                    }
                    _ => return None,
                };
                Some(canvas::Action::publish(Message::Roll(edit)).and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let held = state.held.take()?;
                // A press that did not move only selects: the note stays where it is, even off the snap.
                if held.still() {
                    return Some(canvas::Action::request_redraw().and_capture());
                }
                let drag = held.now(sheet)?;
                let note = sheet.pattern.as_ref()?.notes.get(drag.note)?;
                let (start, length, pitch) = sheet.dragged(note, drag, SNAPS[roll.snap].1);
                let edit = if drag.edge {
                    Edit::Resize {
                        note: drag.note,
                        length,
                    }
                } else {
                    Edit::Move {
                        note: drag.note,
                        ticks: start as i32 - note.start as i32,
                        pitch: i16::from(pitch) - i16::from(note.pitch),
                    }
                };
                Some(canvas::Action::publish(Message::Roll(edit)).and_capture())
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let at = cursor.position_in(bounds)?;
                let (x, y) = wheel(delta);
                let zoom = |across: f32, down: f32| {
                    Some(
                        canvas::Action::publish(Message::Zoom(
                            Window::PianoRoll,
                            across,
                            down,
                            at.x,
                            at.y,
                        ))
                        .and_capture(),
                    )
                };
                let factor = ZOOM_STEP.powf(notches(delta));
                let (x, y) = match shell.keys.target_in(scope::PIANO_ROLL, gesture(Key::Wheel)) {
                    Some(action::ZOOM_X) => return zoom(factor, 1.0),
                    Some(action::ZOOM_Y) => return zoom(1.0, factor),
                    Some(action::SCROLL_X) => (y + x, 0.0),
                    Some(action::SCROLL_Y) => (x, y),
                    _ => return Some(canvas::Action::capture()),
                };
                let moved = sheet.clamped(View {
                    left: view.left - x,
                    top: view.top - y,
                    ..view
                });
                shell.scrolled.roll.set(Some((moved.left, moved.top)));
                Some(canvas::Action::request_redraw().and_capture())
            }
            Event::Window(window::Event::RedrawRequested(now)) if state.held.is_some() => {
                Some(canvas::Action::request_redraw_at(*now + FRAME))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &RollState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let shell = self.shell;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let view = self.view(bounds);
        // Inside the dead zone a release only selects, so no move is shown either.
        let drag = state
            .held
            .as_ref()
            .filter(|held| !held.still())
            .and_then(|held| held.now(&shell.sheet));
        shell.paint(&mut frame, &shell.sheet.shapes(&shell.roll, view, drag));
        vec![frame.into_geometry()]
    }
}
