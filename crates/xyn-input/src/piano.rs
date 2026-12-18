use std::num::NonZeroUsize;

use crate::{
    Binding, Chord, Event, InputError, InputEvent, InputSource, KeyAction, KeyCode, Keymap,
    LiveNotes, Mode, ModeCause, ModeChanged, Modifiers, Resolution, Resolver, Target,
    key::KEY_COUNT,
    live::{SendNotes, prepare},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PianoBinding {
    Note(u8),
    OctaveDown,
    OctaveUp,
    VelocityDown,
    VelocityUp,
}

const NOTES: &[(KeyCode, u8)] = {
    use KeyCode as K;
    &[
        (K::KEY_Z, 0),
        (K::KEY_S, 1),
        (K::KEY_X, 2),
        (K::KEY_D, 3),
        (K::KEY_C, 4),
        (K::KEY_V, 5),
        (K::KEY_G, 6),
        (K::KEY_B, 7),
        (K::KEY_H, 8),
        (K::KEY_N, 9),
        (K::KEY_J, 10),
        (K::KEY_M, 11),
        (K::KEY_Q, 12),
        (K::KEY_2, 13),
        (K::KEY_W, 14),
        (K::KEY_3, 15),
        (K::KEY_E, 16),
        (K::KEY_R, 17),
        (K::KEY_5, 18),
        (K::KEY_T, 19),
        (K::KEY_6, 20),
        (K::KEY_Y, 21),
        (K::KEY_7, 22),
        (K::KEY_U, 23),
        (K::KEY_I, 24),
        (K::KEY_9, 25),
        (K::KEY_O, 26),
        (K::KEY_0, 27),
        (K::KEY_P, 28),
    ]
};

/// FL Studio uses other keys for its own layout. These collision-free
/// defaults can be changed by supplying a different binding table.
const ADJUST: [(KeyCode, PianoBinding); 4] = [
    (KeyCode::KEY_MINUS, PianoBinding::OctaveDown),
    (KeyCode::KEY_EQUAL, PianoBinding::OctaveUp),
    (KeyCode::KEY_LEFTBRACE, PianoBinding::VelocityDown),
    (KeyCode::KEY_RIGHTBRACE, PianoBinding::VelocityUp),
];

pub(crate) fn default_piano_bindings() -> impl Iterator<Item = Binding> {
    NOTES
        .iter()
        .map(|&(key, semitones)| (key, PianoBinding::Note(semitones)))
        .chain(ADJUST)
        .map(|(key, binding)| Binding {
            mode: Mode::Piano,
            chord: Chord::new(key, Modifiers::NONE),
            target: Target::Piano(binding),
        })
}

const MODIFIER_KEYS: [KeyCode; 8] = [
    KeyCode::KEY_LEFTCTRL,
    KeyCode::KEY_RIGHTCTRL,
    KeyCode::KEY_LEFTALT,
    KeyCode::KEY_RIGHTALT,
    KeyCode::KEY_LEFTSHIFT,
    KeyCode::KEY_RIGHTSHIFT,
    KeyCode::KEY_LEFTMETA,
    KeyCode::KEY_RIGHTMETA,
];

fn modifier_key(key: KeyCode) -> Option<(usize, Modifiers)> {
    let modifier = key.modifier()?;
    let index = MODIFIER_KEYS
        .iter()
        .position(|&candidate| candidate == key)?;
    Some((index, modifier))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputFailure {
    pub error: InputError,
    pub change: ModeChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputUpdate {
    pub resolution: Resolution,
    /// On open failure, the follow-up event returns the layer to Studio.
    pub failure: Option<InputFailure>,
}

/// Control-side piano input. Give this owner shell events before draining
/// the device again. The shell dispatches commands, and only raw device
/// timestamps can start or stop a sounding note.
pub struct PianoInput<S: InputSource> {
    resolver: Resolver,
    source: S,
    opened: bool,
    notes: SendNotes,
    key_down: [bool; KEY_COUNT],
    key_note: [Option<u8>; KEY_COUNT],
    pitch_count: [u16; 128],
    unknown_modifiers: Modifiers,
    observed_modifiers: [bool; MODIFIER_KEYS.len()],
    octave: i8,
    velocity: u8,
    out_of_range: u64,
}

// The debug view intentionally omits the device, physical keys and note data.
impl<S: InputSource> std::fmt::Debug for PianoInput<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PianoInput")
            .field("mode", &self.mode())
            .field("reader_open", &self.opened)
            .finish_non_exhaustive()
    }
}

impl<S: InputSource> PianoInput<S> {
    /// Allocate O(capacity + key namespace) off the audio thread. The
    /// capacity bounds the number of pending note-ons apart from releases.
    pub fn new(keymap: Keymap, source: S, capacity: NonZeroUsize) -> (Self, LiveNotes) {
        let (notes, live) = prepare(capacity);
        let input = Self {
            resolver: Resolver::new(keymap),
            source,
            opened: false,
            notes,
            key_down: [false; KEY_COUNT],
            key_note: [None; KEY_COUNT],
            pitch_count: [0; 128],
            unknown_modifiers: Modifiers::NONE,
            observed_modifiers: [false; MODIFIER_KEYS.len()],
            octave: 0,
            velocity: 100,
            out_of_range: 0,
        };
        (input, live)
    }

    pub fn mode(&self) -> Mode {
        self.resolver.mode()
    }

    pub fn out_of_range_presses(&self) -> u64 {
        self.out_of_range
    }

    /// Onsets refused because all remaining release slots were reserved.
    pub fn refused_onsets(&self) -> u64 {
        self.notes.refused_onsets()
    }

    /// Handle a shell event. O(1) for a key, O(KEY_COUNT) on leaving Piano
    /// or blurring the window. Opening/closing the reader is control-side
    /// I/O. Any note-offs are queued before returning a layer change.
    pub fn handle(&mut self, event: Event, time_ns: u64) -> InputUpdate {
        if self.opened
            && let Event::Key(key) = event
            && key.action == KeyAction::Release
            && let Some((index, modifier)) = modifier_key(key.chord.key)
        {
            // Before the device reports this key, only the shell knows
            // it was held at activation. Once evdev has reported a
            // transition, a queued shell release cannot change it.
            self.unknown_modifiers = self.unknown_modifiers.without(modifier);
            if !self.observed_modifiers[index] {
                self.key_down[usize::from(key.chord.key.raw())] = false;
            }
        }
        let mut resolution = self.resolver.handle(event);
        let mut failure = None;
        if let Resolution::ModeChanged(change) = resolution {
            if change.from == Mode::Piano {
                self.close(time_ns);
            }
            if change.to == Mode::Piano {
                match self.source.open() {
                    Ok(()) => {
                        self.opened = true;
                        let reported = match event {
                            Event::Key(key) => key.chord.modifiers,
                            _ => Modifiers::NONE,
                        };
                        // A mode chord can leave a modifier held when the
                        // fd opens. The stream then sees only its release.
                        for key in MODIFIER_KEYS {
                            let held = self.resolver.held_mode(key).is_some();
                            self.key_down[usize::from(key.raw())] = held;
                        }
                        self.unknown_modifiers = reported.without(self.device_modifiers());
                    }
                    Err(error) => failure = Some(self.fail(error, time_ns)),
                }
            }
        }
        if matches!(
            resolution,
            Resolution::Note(_) | Resolution::Consumed(Target::Piano(_))
        ) {
            resolution = Resolution::Consumed(Target::Suppress);
        }
        InputUpdate {
            resolution,
            failure,
        }
    }

    /// Read at most one key event from the source. Returns false if the
    /// reader is inactive or produced no key. O(1) per delivered record.
    pub fn poll(&mut self, now_ns: u64) -> Result<bool, InputFailure> {
        if !self.opened || self.mode() != Mode::Piano {
            return Ok(false);
        }
        match self.source.read() {
            Ok(Some(event)) => {
                self.key(event);
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(error) => Err(self.fail(error, now_ns)),
        }
    }

    fn device_modifiers(&self) -> Modifiers {
        MODIFIER_KEYS
            .into_iter()
            .filter(|key| self.key_down[usize::from(key.raw())])
            .fold(Modifiers::NONE, |modifiers, key| {
                modifiers | key.modifier().expect("modifier key table")
            })
    }

    fn key(&mut self, event: InputEvent) {
        let Some(key) = KeyCode::new(event.code) else {
            return;
        };
        let index = usize::from(event.code);
        if matches!(event.value, 0 | 1)
            && let Some((slot, modifier)) = modifier_key(key)
        {
            self.observed_modifiers[slot] = true;
            self.unknown_modifiers = self.unknown_modifiers.without(modifier);
        }
        match event.value {
            0 => {
                self.key_down[index] = false;
                if let Some(note) = self.key_note[index].take() {
                    let count = &mut self.pitch_count[usize::from(note)];
                    *count -= 1;
                    if *count == 0 {
                        self.notes.stop(event.time_ns, note);
                    }
                }
            }
            1 if !self.key_down[index] => {
                self.key_down[index] = true;
                let mods = self.device_modifiers() | self.unknown_modifiers;
                if let Some(binding) = self.resolver.piano_binding(Chord::new(key, mods)) {
                    self.apply(binding, index, event.time_ns);
                }
            }
            _ => {}
        }
    }

    fn apply(&mut self, binding: PianoBinding, key: usize, time_ns: u64) {
        match binding {
            PianoBinding::Note(semitones) => {
                let raw = 60 + 12 * i16::from(self.octave) + i16::from(semitones);
                if !(0..=127).contains(&raw) {
                    self.out_of_range = self.out_of_range.saturating_add(1);
                    return;
                }
                let count = &mut self.pitch_count[raw as usize];
                let note = raw as u8;
                // Multiple keys can reach the same pitch after an octave
                // change. End that pitch after the last key releases.
                if *count != 0 || self.notes.start(time_ns, note, self.velocity) {
                    *count += 1;
                    self.key_note[key] = Some(note);
                }
            }
            PianoBinding::OctaveDown => self.octave = (self.octave - 1).max(-5),
            PianoBinding::OctaveUp => self.octave = (self.octave + 1).min(5),
            PianoBinding::VelocityDown => self.velocity = self.velocity.saturating_sub(10).max(1),
            PianoBinding::VelocityUp => self.velocity = self.velocity.saturating_add(10).min(127),
        }
    }

    fn close(&mut self, time_ns: u64) {
        for (note, count) in self.pitch_count.iter_mut().enumerate() {
            if *count > 0 {
                self.notes.stop(time_ns, note as u8);
                *count = 0;
            }
        }
        self.key_down.fill(false);
        self.key_note.fill(None);
        self.unknown_modifiers = Modifiers::NONE;
        self.observed_modifiers.fill(false);
        if self.opened {
            self.source.close();
            self.opened = false;
        }
    }

    fn fail(&mut self, error: InputError, time_ns: u64) -> InputFailure {
        if !self.opened {
            self.source.close();
        }
        self.close(time_ns);
        let cause = if error == InputError::Disconnected {
            ModeCause::DeviceDisconnected
        } else {
            ModeCause::ReaderError
        };
        InputFailure {
            error,
            change: self.resolver.piano_failed(cause),
        }
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
impl PianoInput<crate::EvdevSource> {
    /// Borrow the currently open fd for readiness polling on the input
    /// thread. Read through `poll` after processing shell focus changes.
    pub fn readiness_fd(&self) -> Option<rustix::fd::BorrowedFd<'_>> {
        self.source.readiness_fd()
    }
}

impl<S: InputSource> Drop for PianoInput<S> {
    fn drop(&mut self) {
        self.close(self.notes.last_time());
    }
}
