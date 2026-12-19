use std::fmt;

use crate::{Chord, KeyCode, Modifiers, key::KEY_COUNT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Studio,
    Piano,
    Typing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeCause {
    TogglePiano,
    ToggleOff,
    TextFocus,
    WindowFocus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeChanged {
    pub from: Mode,
    pub to: Mode,
    pub cause: ModeCause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Press,
    Release,
    Repeat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub chord: Chord,
    pub action: KeyAction,
    /// The shell's focused widget can reserve additional shortcuts.
    pub text_owned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Key(KeyEvent),
    WindowFocus(bool),
    TextFocus(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Opaque ID in the shell's action registry.
    Action(u32),
    TogglePiano,
    ToggleOff,
    /// Swallow this part of a consumed key sequence without acting again.
    Suppress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    PassThrough,
    Consumed(Target),
    ModeChanged(ModeChanged),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub mode: Mode,
    pub chord: Chord,
    pub target: Target,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingError {
    Reserved(Chord),
    PlainKey(Mode),
    TypingToggle,
    Duplicate(Mode, Chord),
}

impl fmt::Display for BindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reserved(_) => f.write_str("binding is reserved by the desktop"),
            Self::PlainKey(mode) => write!(f, "{mode:?} requires a chord"),
            Self::TypingToggle => f.write_str("typing mode follows text focus"),
            Self::Duplicate(..) => f.write_str("duplicate binding in the same mode"),
        }
    }
}

impl std::error::Error for BindingError {}

const TABLE_SIZE: usize = 4 * 16 * KEY_COUNT;

/// Prevalidated keymap with one dense table entry per mode, modifier set and key.
#[derive(Debug)]
pub struct Keymap(Box<[Option<Target>]>);

impl Keymap {
    /// Build on the control side in O(table size + bindings) time.
    pub fn new(bindings: impl IntoIterator<Item = Binding>) -> Result<Self, BindingError> {
        let mut table = vec![None; TABLE_SIZE].into_boxed_slice();
        for Binding {
            mode,
            chord,
            target,
        } in bindings
        {
            if chord.is_reserved() || chord.key.modifier().is_some() {
                return Err(BindingError::Reserved(chord));
            }
            if matches!(mode, Mode::Off | Mode::Typing) && chord.modifiers == Modifiers::NONE {
                return Err(BindingError::PlainKey(mode));
            }
            if mode == Mode::Typing && matches!(target, Target::ToggleOff | Target::TogglePiano) {
                return Err(BindingError::TypingToggle);
            }
            if table[index(mode, chord)].replace(target).is_some() {
                return Err(BindingError::Duplicate(mode, chord));
            }
        }
        Ok(Self(table))
    }

    /// Ctrl+T switches Studio/Piano. Ctrl+Shift+T switches Off and resumes
    /// the previous playing layer. Supply a different keymap to rebind them.
    pub fn defaults() -> Self {
        let piano = Chord::new(KeyCode::KEY_T, Modifiers::CTRL);
        let off = Chord::new(KeyCode::KEY_T, Modifiers::CTRL | Modifiers::SHIFT);
        let toggles = [
            Binding {
                mode: Mode::Studio,
                chord: piano,
                target: Target::TogglePiano,
            },
            Binding {
                mode: Mode::Piano,
                chord: piano,
                target: Target::TogglePiano,
            },
            Binding {
                mode: Mode::Studio,
                chord: off,
                target: Target::ToggleOff,
            },
            Binding {
                mode: Mode::Piano,
                chord: off,
                target: Target::ToggleOff,
            },
            Binding {
                mode: Mode::Off,
                chord: off,
                target: Target::ToggleOff,
            },
        ];
        Self::new(toggles).expect("default bindings are valid")
    }

    pub fn lookup(&self, mode: Mode, chord: Chord) -> Option<Target> {
        self.0[index(mode, chord)]
    }
}

fn index(mode: Mode, chord: Chord) -> usize {
    (mode as usize * 16 + usize::from(chord.modifiers.bits())) * KEY_COUNT
        + usize::from(chord.key.raw())
}

#[derive(Debug, Clone, Copy)]
struct Held {
    mode: Mode,
    consumed: bool,
}

/// Owns key routing and effective focus. New instances start in focused Studio.
#[derive(Debug)]
pub struct Resolver {
    keymap: Keymap,
    selected: Mode,
    resume: Mode,
    window_focused: bool,
    text_focused: bool,
    held: [Option<Held>; KEY_COUNT],
}

impl Resolver {
    pub fn new(keymap: Keymap) -> Self {
        Self {
            keymap,
            selected: Mode::Studio,
            resume: Mode::Studio,
            window_focused: true,
            text_focused: false,
            held: [None; KEY_COUNT],
        }
    }

    pub fn mode(&self) -> Mode {
        if !self.window_focused {
            Mode::Off
        } else if self.text_focused {
            Mode::Typing
        } else {
            self.selected
        }
    }

    pub fn held_mode(&self, key: KeyCode) -> Option<Mode> {
        self.held[usize::from(key.raw())].map(|press| press.mode)
    }

    /// O(1) per key or text-focus event. Window blur clears the fixed key
    /// array in O(KEY_COUNT). No I/O, allocation or clocks.
    pub fn handle(&mut self, event: Event) -> Resolution {
        let from = self.mode();
        let cause = match event {
            Event::Key(key) => return self.key(from, key),
            Event::WindowFocus(focused) => {
                self.window_focused = focused;
                if !focused {
                    self.held.fill(None);
                }
                ModeCause::WindowFocus
            }
            Event::TextFocus(focused) => {
                self.text_focused = focused;
                ModeCause::TextFocus
            }
        };
        self.change(from, cause, Resolution::PassThrough)
    }

    fn change(&self, from: Mode, cause: ModeCause, unchanged: Resolution) -> Resolution {
        let to = self.mode();
        if to == from {
            unchanged
        } else {
            Resolution::ModeChanged(ModeChanged { from, to, cause })
        }
    }

    fn key(&mut self, mode: Mode, event: KeyEvent) -> Resolution {
        let KeyEvent {
            chord,
            action,
            text_owned,
        } = event;
        if !self.window_focused {
            return Resolution::PassThrough;
        }
        let slot = &mut self.held[usize::from(chord.key.raw())];
        if action != KeyAction::Press || slot.is_some() {
            let press = if action == KeyAction::Release {
                slot.take()
            } else {
                *slot
            };
            return if press.is_some_and(|held| held.consumed) {
                Resolution::Consumed(Target::Suppress)
            } else {
                Resolution::PassThrough
            };
        }
        let target = if mode == Mode::Typing && (text_owned || chord.text_owned()) {
            None
        } else {
            self.keymap.lookup(mode, chord)
        };
        *slot = Some(Held {
            mode,
            consumed: target.is_some(),
        });
        let Some(target) = target else {
            return Resolution::PassThrough;
        };
        match target {
            Target::TogglePiano if matches!(mode, Mode::Studio | Mode::Piano) => {
                self.selected = if mode == Mode::Studio {
                    Mode::Piano
                } else {
                    Mode::Studio
                };
                self.resume = self.selected;
                self.change(
                    mode,
                    ModeCause::TogglePiano,
                    Resolution::Consumed(Target::Suppress),
                )
            }
            Target::ToggleOff => {
                if mode == Mode::Off {
                    self.selected = self.resume;
                } else {
                    self.resume = mode;
                    self.selected = Mode::Off;
                }
                self.change(
                    mode,
                    ModeCause::ToggleOff,
                    Resolution::Consumed(Target::Suppress),
                )
            }
            Target::TogglePiano => Resolution::Consumed(Target::Suppress),
            target => Resolution::Consumed(target),
        }
    }
}
