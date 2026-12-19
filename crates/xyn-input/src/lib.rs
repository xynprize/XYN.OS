//! Keyboard input layers inside XynOS's single Music environment.
//! The shell supplies focus and physical key events and renders the indicator.

mod key;
mod resolver;

pub use key::{Chord, KEY_MAX, KeyCode, Modifiers, NAMED_KEYS};
pub use resolver::{
    Binding, BindingError, Event, KeyAction, KeyEvent, Keymap, Mode, ModeCause, ModeChanged,
    Resolution, Resolver, Target,
};
