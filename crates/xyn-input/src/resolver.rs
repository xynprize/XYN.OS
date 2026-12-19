use std::fmt;

use crate::{
    Chord, KeyCode, Modifiers,
    key::KEY_COUNT,
    piano::{PianoBinding, default_piano_bindings},
};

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
    DeviceDisconnected,
    ReaderError,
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
    Piano(PianoBinding),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    PassThrough,
    Consumed(Target),
    Note(PianoKey),
    ModeChanged(ModeChanged),
}

/// A resolved piano key, before the timed input path applies octave and velocity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PianoKey {
    pub semitones: u8,
    pub on: bool,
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
    PianoBindingOutsidePiano,
    Duplicate(Mode, Chord),
}

impl fmt::Display for BindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reserved(_) => f.write_str("binding is reserved by the desktop"),
            Self::PlainKey(mode) => write!(f, "{mode:?} requires a chord"),
            Self::TypingToggle => f.write_str("typing mode follows text focus"),
            Self::PianoBindingOutsidePiano => f.write_str("piano bindings require Piano mode"),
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
            if chord.modifiers == Modifiers::NONE
                && (matches!(mode, Mode::Off | Mode::Typing)
                    || (mode == Mode::Piano && !matches!(target, Target::Piano(_))))
            {
                return Err(BindingError::PlainKey(mode));
            }
            if mode == Mode::Typing && matches!(target, Target::ToggleOff | Target::TogglePiano) {
                return Err(BindingError::TypingToggle);
            }
            if mode != Mode::Piano && matches!(target, Target::Piano(_)) {
                return Err(BindingError::PianoBindingOutsidePiano);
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
        Self::new(toggles.into_iter().chain(default_piano_bindings()))
            .expect("default bindings are valid")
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
    target: Option<Target>,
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

    /// O(1) per key unless the event leaves Piano or blurs the window.
    /// Those transitions visit the fixed key array in O(KEY_COUNT).
    /// No I/O, allocation or clocks.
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

    pub(crate) fn piano_binding(&self, chord: Chord) -> Option<PianoBinding> {
        if self.mode() == Mode::Piano
            && let Some(Target::Piano(binding)) = self.keymap.lookup(Mode::Piano, chord)
        {
            Some(binding)
        } else {
            None
        }
    }

    pub(crate) fn piano_failed(&mut self, cause: ModeCause) -> ModeChanged {
        debug_assert_eq!(self.mode(), Mode::Piano);
        self.selected = Mode::Studio;
        self.resume = Mode::Studio;
        self.suppress_held_piano_keys();
        ModeChanged {
            from: Mode::Piano,
            to: Mode::Studio,
            cause,
        }
    }

    fn suppress_held_piano_keys(&mut self) {
        for key in self.held.iter_mut().flatten() {
            if matches!(key.target, Some(Target::Piano(_))) {
                key.target = Some(Target::Suppress);
            }
        }
    }

    fn change(&mut self, from: Mode, cause: ModeCause, unchanged: Resolution) -> Resolution {
        let to = self.mode();
        if to == from {
            unchanged
        } else {
            if from == Mode::Piano {
                self.suppress_held_piano_keys();
            }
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
            return match press.and_then(|held| held.target) {
                Some(Target::Piano(PianoBinding::Note(semitones)))
                    if mode == Mode::Piano && action == KeyAction::Release =>
                {
                    Resolution::Note(PianoKey {
                        semitones,
                        on: false,
                    })
                }
                Some(_) => Resolution::Consumed(Target::Suppress),
                None => Resolution::PassThrough,
            };
        }
        let target = if mode == Mode::Typing && (text_owned || chord.text_owned()) {
            None
        } else {
            self.keymap.lookup(mode, chord)
        };
        *slot = Some(Held { mode, target });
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
            Target::Piano(PianoBinding::Note(semitones)) => Resolution::Note(PianoKey {
                semitones,
                on: true,
            }),
            target => Resolution::Consumed(target),
        }
    }
}
