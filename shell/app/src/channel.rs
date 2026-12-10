//! The channel settings window in Iced: a canvas the size of the window, one of the shell's windows
//! (`Window::Channel`), drawing `xyn_shell_core::channel`'s shapes and turning presses, drags and the wheel into
//! the shell's messages. The window system moves it by its title bar and brings it forward.

use std::time::{Duration, Instant};

use iced::widget::canvas::{self, Geometry};
use iced::{Event, Rectangle, Renderer, Theme, keyboard, mouse};
use xyn_shell_core::channel::{self, Control, Hit, Kind, Marker, Tab, Target};
use xyn_shell_core::hint::Over;

use crate::{Message, Shell, hover};

/// How far a knob turns for a pixel of drag: the whole way in 160 pixels, five times finer with Ctrl.
const TRAVEL: f32 = 160.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(350);

/// What the channel settings window asks of the shell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Close,
    Tab(Tab),
    Target(Target),
    /// A toggle or choice clicked; `true` steps a choice back.
    Press(Control, bool),
    /// A knob dragged to a value; `Settle` when it is let go.
    Drag(Control, f32),
    Settle,
    Reset(Control),
    /// Scroll notches on a knob.
    Step(Control, f32),
    Marker(Marker, f32),
    /// The project's sample before (-1) or after (1) this one.
    Pick(isize),
    TuneLoop,
}

impl Shell {
    pub(crate) fn act_on_channel(&mut self, act: Act) {
        let Some(open) = self.channel.as_mut() else {
            return;
        };
        // A held knob or marker saves when it is let go (`Settle`), not at every step of the drag.
        let saves = !matches!(
            act,
            Act::Close | Act::Tab(_) | Act::Target(_) | Act::Drag(..) | Act::Marker(..)
        );
        let mut told = None;
        match act {
            Act::Close => self.channel = None,
            Act::Tab(tab) => open.tab = tab,
            Act::Target(target) => open.target = target,
            Act::Press(control, back) => open.press(control, back),
            Act::Drag(control, value) => open.drag(control, value),
            Act::Settle => open.settle(),
            Act::Reset(control) => {
                open.set(control, channel::Settings::default_of(control, open.target));
            }
            Act::Step(control, notches) => {
                let value = control.spec().stepped(open.value(control), notches);
                open.set(control, value);
            }
            Act::Marker(marker, at) => open.drag_marker(marker, at),
            Act::Pick(step) => open.pick(&self.mixer, step),
            Act::TuneLoop => told = open.tune_loop(),
        }
        if saves {
            self.save_channel();
        }
        if let Some(words) = told {
            self.mixer.tell(words);
        }
    }

    /// Save the window's sound as the track's (`instrument.set`), when it changed. A refusal (the engine loads
    /// plug-ins only while stopped, say) goes to the bar, and the next change tries again.
    fn save_channel(&mut self) {
        let Some(args) = self.channel.as_ref().and_then(|open| open.unsaved()) else {
            return;
        };
        if self.mixer.edit("instrument.set", args.clone()).is_ok()
            && let Some(open) = self.channel.as_mut()
        {
            open.saved(&args);
        }
    }
}

/// The overlay's canvas.
#[derive(Debug)]
pub struct Settings<'a> {
    pub shell: &'a Shell,
}

#[derive(Debug, Clone, Copy)]
enum Drag {
    /// A knob held: its travel where the press was and the press's height.
    Knob(Control, f32, f32),
    Marker(Marker),
}

#[derive(Debug, Default)]
pub struct State {
    drag: Option<Drag>,
    over: Option<Over>,
    last: Option<(Instant, Hit)>,
    fine: bool,
}

impl Settings<'_> {
    /// The window's place in the canvas: all of it.
    fn frame(&self, _bounds: Rectangle) -> Rectangle {
        Rectangle {
            x: 0.0,
            y: 0.0,
            width: channel::WIDTH,
            height: channel::HEIGHT,
        }
    }
}

impl canvas::Program<Message> for Settings<'_> {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let open = self.shell.channel.as_ref()?;
        let frame = self.frame(bounds);
        let at = cursor.position_in(bounds);
        let local = at.map(|p| (p.x - frame.x, p.y - frame.y));
        let inside = at.is_some_and(|p| frame.contains(p));
        let send = |act: Act| Some(canvas::Action::publish(Message::Channel(act)).and_capture());
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.fine = modifiers.control();
                None
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(drag) = state.drag {
                    // A held knob or marker follows the pointer past the window's edge.
                    let held = cursor.land().position()?;
                    let (x, y) = (held.x - bounds.x - frame.x, held.y - bounds.y - frame.y);
                    return match drag {
                        Drag::Knob(control, from, press_y) => {
                            let travel = if state.fine { TRAVEL * 5.0 } else { TRAVEL };
                            let spec = control.spec();
                            send(Act::Drag(
                                control,
                                spec.value_at(from + (press_y - y) / travel),
                            ))
                        }
                        Drag::Marker(marker) => send(Act::Marker(marker, open.wave_at(x))),
                    };
                }
                let now = if inside {
                    local.and_then(|(x, y)| open.hit(x, y)).map(Over::Channel)
                } else {
                    None
                };
                hover(&mut state.over, now)
            }
            Event::Mouse(mouse::Event::CursorLeft) => hover(&mut state.over, None),
            Event::Mouse(mouse::Event::ButtonPressed(button)) if inside => {
                let (x, y) = local?;
                let Some(hit) = open.hit(x, y) else {
                    // The window's own ground: taken, so the pane under it does not act.
                    return Some(canvas::Action::capture());
                };
                let double = state
                    .last
                    .is_some_and(|(when, last)| last == hit && when.elapsed() < DOUBLE_CLICK);
                state.last = Some((Instant::now(), hit));
                let right = *button == mouse::Button::Right;
                match hit {
                    Hit::Close => send(Act::Close),
                    Hit::Title => Some(canvas::Action::capture()),
                    Hit::Tab(tab) => send(Act::Tab(tab)),
                    Hit::Target(target) => send(Act::Target(target)),
                    Hit::Control(control) => match control.spec().kind {
                        Kind::Knob if double || right => {
                            state.drag = None;
                            send(Act::Reset(control))
                        }
                        Kind::Knob => {
                            let from = control.spec().position(open.value(control));
                            state.drag = Some(Drag::Knob(control, from, y));
                            Some(canvas::Action::capture())
                        }
                        Kind::Toggle | Kind::Choice(_) => send(Act::Press(control, right)),
                    },
                    Hit::Marker(marker) => {
                        state.drag = Some(Drag::Marker(marker));
                        Some(canvas::Action::capture())
                    }
                    Hit::PrevSample => send(Act::Pick(-1)),
                    Hit::NextSample => send(Act::Pick(1)),
                    Hit::TuneLoop => send(Act::TuneLoop),
                    Hit::Wave | Hit::Note => Some(canvas::Action::capture()),
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(_)) if state.drag.is_some() => {
                if let Some(Drag::Knob(..) | Drag::Marker(_)) = state.drag.take() {
                    return send(Act::Settle);
                }
                Some(canvas::Action::capture())
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if inside => {
                let (x, y) = local?;
                let lines = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => y / 48.0,
                };
                if lines == 0.0 {
                    return Some(canvas::Action::capture());
                }
                match open.hit(x, y) {
                    Some(Hit::Control(control)) => match control.spec().kind {
                        Kind::Knob => {
                            let notches = if state.fine { lines * 0.2 } else { lines };
                            send(Act::Step(control, notches))
                        }
                        Kind::Toggle => send(Act::Press(control, false)),
                        Kind::Choice(_) => send(Act::Press(control, lines < 0.0)),
                    },
                    _ => Some(canvas::Action::capture()),
                }
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if self.shell.channel.is_none() {
            return mouse::Interaction::None;
        }
        if state.drag.is_some() {
            return mouse::Interaction::Grabbing;
        }
        let frame = self.frame(bounds);
        match cursor.position_in(bounds) {
            Some(p) if frame.contains(p) => mouse::Interaction::Pointer,
            _ => mouse::Interaction::None,
        }
    }

    fn draw(
        &self,
        state: &State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let Some(open) = self.shell.channel.as_ref() else {
            return Vec::new();
        };
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let at = self.frame(bounds);
        let hovered = match state.over {
            Some(Over::Channel(hit)) => Some(hit),
            _ => None,
        };
        frame.with_save(|frame| {
            frame.translate(iced::Vector::new(at.x, at.y));
            self.shell.paint(frame, &open.shapes(hovered));
        });
        vec![frame.into_geometry()]
    }
}
