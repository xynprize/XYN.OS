//! Keyboard input layers inside XynOS's single Music environment.
//! The shell supplies focus and physical key events and renders the indicator.

mod key;
mod keymap;
mod live;
mod piano;
mod resolver;
mod source;

pub use key::{Chord, KEY_MAX, KeyCode, Modifiers, NAMED_KEYS};
pub use resolver::{
    Binding, BindingError, Event, KeyAction, KeyEvent, Keymap, Mode, ModeCause, ModeChanged,
    PianoKey, Resolution, Resolver, Target,
};

pub use live::{FramedNote, LiveNotes, NoteEvent};
pub use piano::{InputFailure, InputUpdate, PianoBinding, PianoInput};
pub use source::{InputError, InputEvent, InputSource};

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub use source::EvdevSource;

pub use keymap::{
    Action, ActionCatalog, ActionKind, Description, Gap, KeymapFile, LoadError, LoadedKeymap,
    Preset, load_keymap,
};

#[cfg(unix)]
mod macros;
#[cfg(unix)]
mod scripts;
#[cfg(unix)]
pub use macros::{
    MAX_RECORD_TIME, MAX_STEPS, MacroError, MacroRecorder, RecordedAction, VerifiedMacro,
};
#[cfg(unix)]
pub use scripts::{DEFAULT_SCRIPT_DIR, ScriptContext, ScriptDirectory, ScriptError, ScriptHost};
