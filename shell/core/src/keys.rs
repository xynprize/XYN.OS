//! The shell's keymap: which chord does which action. It is the one table the shell both acts on and shows in
//! the hint line, so a shortcut the hint line names is always the key that works.
//!
//! Actions are named by the keymap's target ids (`view:transport.toggle`, `route:project.undo`), the vocabulary of
//! the keymap presets in `crates/xyn-input` (XynOS, FL Studio and Pro Tools, PR #117). Chords are written as the
//! presets write them: `Space`, `F5`, `Ctrl+Z`, `Ctrl+Shift+T`. Until that crate is on main the shell starts from
//! [`Keys::xynos`], the XynOS preset's lines for the actions the shell has; [`Keys::from_bindings`] takes the
//! `(key, target)` pairs that `xyn_input::LoadedKeymap::describe` gives, so the preset a person picks and their own
//! overrides drop in without touching the hint line or the dispatch.

use std::fmt;

/// A key, by what is printed on it: a letter or digit as its upper case, or a named key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Space,
    Tab,
    Enter,
    Escape,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    /// F1 to F24.
    F(u8),
    /// The mouse wheel turned, up or down, over a part.
    Wheel,
    /// The right button pressed on a part.
    RightClick,
    /// The middle button (the wheel) pressed on a part.
    MiddleClick,
    /// The left button pressed twice quickly on a part.
    DoubleClick,
}

const NAMED: [(&str, Key); 20] = [
    ("Space", Key::Space),
    ("Tab", Key::Tab),
    ("Enter", Key::Enter),
    ("Escape", Key::Escape),
    ("Backspace", Key::Backspace),
    ("Delete", Key::Delete),
    ("Insert", Key::Insert),
    ("Home", Key::Home),
    ("End", Key::End),
    ("PageUp", Key::PageUp),
    ("PageDown", Key::PageDown),
    ("Up", Key::Up),
    ("Down", Key::Down),
    ("Left", Key::Left),
    ("Right", Key::Right),
    ("Esc", Key::Escape),
    ("Wheel", Key::Wheel),
    ("RightClick", Key::RightClick),
    ("MiddleClick", Key::MiddleClick),
    ("DoubleClick", Key::DoubleClick),
];

impl Key {
    /// The key a preset names, in any case: `space`, `F5`, `z`, `-`.
    pub fn named(name: &str) -> Option<Self> {
        if let Some((_, key)) = NAMED
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
        {
            return Some(*key);
        }
        if let Some(number) = name.strip_prefix(['F', 'f'])
            && let Ok(number) = number.parse::<u8>()
            && (1..=24).contains(&number)
        {
            return Some(Self::F(number));
        }
        let mut chars = name.chars();
        let letter = chars.next()?;
        (chars.next().is_none() && !letter.is_whitespace() && !letter.is_control())
            .then(|| Self::Char(letter.to_ascii_uppercase()))
    }
}

impl fmt::Display for Key {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Char(letter) => write!(out, "{letter}"),
            Self::F(number) => write!(out, "F{number}"),
            named => {
                let (name, _) = NAMED
                    .iter()
                    .find(|(_, key)| key == named)
                    .expect("every named key has a name");
                out.write_str(name)
            }
        }
    }
}

/// A key with the modifiers held for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Chord {
    pub fn plain(key: Key) -> Self {
        Self {
            key,
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    /// A chord as the presets write it: modifiers and the key joined by `+`, in any order and case.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        // "Ctrl++" is Ctrl and the plus key.
        if text.ends_with("++") {
            parts.truncate(parts.len() - 2);
            parts.push("+");
        }
        let key = Key::named(parts.pop()?)?;
        let mut chord = Self::plain(key);
        for part in parts {
            let flag = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => &mut chord.ctrl,
                "shift" => &mut chord.shift,
                "alt" => &mut chord.alt,
                _ => return None,
            };
            if *flag {
                return None;
            }
            *flag = true;
        }
        Some(chord)
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (held, name) in [
            (self.ctrl, "Ctrl"),
            (self.shift, "Shift"),
            (self.alt, "Alt"),
        ] {
            if held {
                write!(out, "{name}+")?;
            }
        }
        write!(out, "{}", self.key)
    }
}

/// The lines of the XynOS preset (`crates/xyn-input/keymaps/xynos.toml`) whose actions the shell has today. The
/// preset's other lines (F8 and F9, the other tool letters, Ctrl+S) wait for those parts of the shell.
pub const XYNOS: &[(&str, &str)] = &[
    ("Space", "view:transport.toggle"),
    ("Ctrl+Z", "route:project.undo"),
    // FL Studio's record key. The XynOS preset on PR #117 gives R to the typing keyboard's piano; when that
    // keyboard reaches the shell, the preset's own record chord takes over here.
    ("R", "route:transport.record"),
    ("F5", "view:arrange"),
    ("F6", "view:channel-rack"),
    ("F7", "view:piano-roll"),
    ("F9", "view:mixer"),
    // FL Studio's Alt+F8 shows the browser, and F12 closes every window.
    ("Alt+F8", "view:browser"),
    ("F12", "view:close-all"),
    // FL Studio's "Arrange windows" puts them back as the layout first has them.
    ("Ctrl+Shift+H", "view:window.reset"),
    ("P", "view:tool.draw"),
    ("D", "view:tool.delete"),
    // Not in any preset yet (a gap for the keymap files): the piano roll's selected note.
    ("Delete", "view:note.delete"),
    ("Up", "view:note.up"),
    ("Down", "view:note.down"),
    // Not in any preset yet: the Settings window, on F10 as FL Studio has it.
    ("F10", "view:settings"),
    // Not in any preset yet: FL Studio's L switches pattern and song; its picker's keys are the numpad's minus and
    // plus, which the shell's keys do not tell apart, so the comma and period the TUI uses step the picker.
    ("L", "view:transport.mode"),
    (".", "view:pattern.next"),
    (",", "view:pattern.previous"),
];

/// Where a binding acts: everywhere, or only with the pointer over one part, so that the same wheel turn scrolls
/// the playlist and turns a knob. A key a part binds goes before the same key's global binding.
pub mod scope {
    pub const GLOBAL: &str = "global";
    pub const PLAYLIST: &str = "playlist";
    pub const PIANO_ROLL: &str = "piano-roll";
    pub const CHANNEL_RACK: &str = "channel-rack";
    /// Over a knob or a fader, in the mixer or the rack.
    pub const CONTROL: &str = "control";
    /// Over a mute light, in the mixer, the rack or the playlist.
    pub const LIGHT: &str = "light";
    /// A window's title bar.
    pub const TITLE: &str = "title";
    /// The pattern picker in the toolbar.
    pub const PICKER: &str = "pattern-picker";
    pub const ALL: [&str; 8] = [
        GLOBAL,
        PLAYLIST,
        PIANO_ROLL,
        CHANNEL_RACK,
        CONTROL,
        LIGHT,
        TITLE,
        PICKER,
    ];
}

/// The mouse lines of the XynOS keymap, by scope: FL Studio's habits (the wheel scrolls, Ctrl zooms, Shift goes
/// sideways, Alt zooms down; the wheel turns a knob, Ctrl for fine; right-click deletes in the editors and solos
/// on a mute light).
pub const XYNOS_MOUSE: &[(&str, &str, &str)] = &[
    (scope::PLAYLIST, "Wheel", "view:scroll.y"),
    (scope::PLAYLIST, "Shift+Wheel", "view:scroll.x"),
    (scope::PLAYLIST, "Ctrl+Wheel", "view:zoom.x"),
    (scope::PLAYLIST, "RightClick", "edit:delete"),
    (scope::PIANO_ROLL, "Wheel", "view:scroll.y"),
    (scope::PIANO_ROLL, "Shift+Wheel", "view:scroll.x"),
    (scope::PIANO_ROLL, "Ctrl+Wheel", "view:zoom.x"),
    (scope::PIANO_ROLL, "Alt+Wheel", "view:zoom.y"),
    (scope::PIANO_ROLL, "RightClick", "edit:delete"),
    (scope::CHANNEL_RACK, "Wheel", "view:scroll.y"),
    (scope::CHANNEL_RACK, "Shift+Wheel", "view:scroll.x"),
    (scope::CHANNEL_RACK, "RightClick", "edit:delete"),
    (scope::CONTROL, "Wheel", "control:turn"),
    (scope::CONTROL, "Ctrl+Wheel", "control:turn.fine"),
    (scope::CONTROL, "RightClick", "control:reset"),
    (scope::CONTROL, "MiddleClick", "control:reset"),
    (scope::LIGHT, "RightClick", "control:solo"),
    (scope::TITLE, "DoubleClick", "view:window.fill"),
    (scope::PICKER, "Wheel", "view:pattern.next"),
];

/// Chords and the actions they do, each in a scope ([`scope`]).
#[derive(Debug, Clone, Default)]
pub struct Keys {
    bindings: Vec<(String, Chord, String)>,
}

impl Keys {
    /// The XynOS preset's bindings for what the shell can do.
    pub fn xynos() -> Self {
        let mut keys = Self::from_bindings(XYNOS.iter().copied()).expect("the XynOS lines parse");
        for (scope, chord, target) in XYNOS_MOUSE {
            keys.bind(scope, chord, target)
                .expect("the XynOS mouse lines parse");
        }
        keys
    }

    /// Binds a chord in a scope, replacing what it did there; the target `none` unbinds it.
    pub fn bind(&mut self, scope: &str, chord: &str, target: &str) -> Result<(), String> {
        if !scope::ALL.contains(&scope) {
            return Err(format!("{scope:?} is not a part of the shell"));
        }
        let parsed =
            Chord::parse(chord).ok_or_else(|| format!("{chord:?} is not a key or chord"))?;
        self.bindings
            .retain(|(bound_scope, bound, _)| !(bound_scope == scope && *bound == parsed));
        if target != "none" {
            self.bindings
                .push((scope.to_owned(), parsed, target.to_owned()));
        }
        Ok(())
    }

    /// The XynOS bindings with the person's own over them: `shell-keys.json`, an object of scopes, each an object of
    /// chords and targets, as `{"global": {"F8": "view:browser"}, "playlist": {"Wheel": "view:zoom.x"}}`. A line
    /// that does not read is left out and named in the list returned, so one typo does not lose the rest.
    pub fn with_overrides(json: &str) -> (Self, Vec<String>) {
        let mut keys = Self::xynos();
        let mut wrong = Vec::new();
        let read: serde_json::Value = match serde_json::from_str(json) {
            Ok(read) => read,
            Err(why) => return (keys, vec![format!("shell-keys.json does not read: {why}")]),
        };
        let Some(scopes) = read.as_object() else {
            return (
                keys,
                vec!["shell-keys.json is not an object of scopes".to_owned()],
            );
        };
        for (scope, lines) in scopes {
            let Some(lines) = lines.as_object() else {
                wrong.push(format!("{scope}: not an object of chords"));
                continue;
            };
            for (chord, target) in lines {
                let Some(target) = target.as_str() else {
                    wrong.push(format!("{scope} {chord}: the target is not text"));
                    continue;
                };
                if let Err(why) = keys.bind(scope, chord, target) {
                    wrong.push(why);
                }
            }
        }
        (keys, wrong)
    }

    /// Every binding as `shell-keys.json` writes it, for a person to start their own file from.
    pub fn to_json(&self) -> String {
        let mut out = serde_json::Map::new();
        for scope in scope::ALL {
            let lines: serde_json::Map<String, serde_json::Value> = self
                .bindings
                .iter()
                .filter(|(bound, _, _)| bound == scope)
                .map(|(_, chord, target)| (chord.to_string(), target.clone().into()))
                .collect();
            if !lines.is_empty() {
                out.insert(scope.to_owned(), lines.into());
            }
        }
        serde_json::to_string_pretty(&out).expect("bindings serialize")
    }

    /// Bindings as a keymap describes them: the chord as written and the target. A later binding of the same
    /// chord replaces the earlier one, as an override does; the target `none` unbinds it.
    pub fn from_bindings<K: AsRef<str>, T: AsRef<str>>(
        bindings: impl IntoIterator<Item = (K, T)>,
    ) -> Result<Self, String> {
        let mut keys = Self::default();
        for (chord, target) in bindings {
            keys.bind(scope::GLOBAL, chord.as_ref(), target.as_ref())?;
        }
        Ok(keys)
    }

    /// The action a chord does everywhere, if any.
    pub fn target(&self, chord: Chord) -> Option<&str> {
        self.target_in(scope::GLOBAL, chord)
    }

    /// The action a chord does with the pointer over a part: the part's own binding, or the global one.
    pub fn target_in(&self, scope: &str, chord: Chord) -> Option<&str> {
        let find = |wanted: &str| {
            self.bindings
                .iter()
                .find(|(bound_scope, bound, _)| bound_scope == wanted && *bound == chord)
                .map(|(_, _, target)| target.as_str())
        };
        find(scope).or_else(|| find(scope::GLOBAL))
    }

    /// The chords that do an action, as the hint line writes them (`Space`, `Ctrl+Z`), the first bound first.
    pub fn shortcut(&self, target: &str) -> Option<String> {
        let chords: Vec<String> = self
            .bindings
            .iter()
            .filter(|(_, _, bound)| bound == target)
            .map(|(_, chord, _)| chord.to_string())
            .fold(Vec::new(), |mut chords, chord| {
                if !chords.contains(&chord) {
                    chords.push(chord);
                }
                chords
            });
        (!chords.is_empty()).then(|| chords.join(" or "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_read_and_write_as_the_presets_write_them() {
        for (written, shown) in [
            ("Space", "Space"),
            ("space", "Space"),
            ("F5", "F5"),
            ("z", "Z"),
            ("Ctrl+Z", "Ctrl+Z"),
            ("shift+ctrl+t", "Ctrl+Shift+T"),
            ("-", "-"),
            ("Ctrl++", "Ctrl++"),
        ] {
            let chord = Chord::parse(written).unwrap_or_else(|| panic!("{written}"));
            assert_eq!(chord.to_string(), shown, "{written}");
            assert_eq!(Chord::parse(shown), Some(chord));
        }
        for wrong in ["", "Ctrl+", "Hyper+Z", "Ctrl+Ctrl+Z", "F25", "ZZ"] {
            assert_eq!(Chord::parse(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn the_shell_starts_from_the_xynos_preset() {
        let keys = Keys::xynos();
        assert_eq!(
            keys.target(Chord::plain(Key::Space)),
            Some("view:transport.toggle")
        );
        assert_eq!(
            keys.shortcut("route:project.undo").as_deref(),
            Some("Ctrl+Z")
        );
        assert_eq!(keys.shortcut("view:mixer").as_deref(), Some("F9"));
        assert_eq!(keys.shortcut("view:plugin-picker"), None);
    }

    #[test]
    fn the_wheel_does_what_the_part_under_the_pointer_binds() {
        let keys = Keys::xynos();
        let wheel = Chord::parse("Wheel").unwrap();
        let ctrl = Chord::parse("Ctrl+Wheel").unwrap();
        assert_eq!(
            keys.target_in(scope::PLAYLIST, wheel),
            Some("view:scroll.y")
        );
        assert_eq!(keys.target_in(scope::PLAYLIST, ctrl), Some("view:zoom.x"));
        assert_eq!(keys.target_in(scope::CONTROL, wheel), Some("control:turn"));
        assert_eq!(
            keys.target_in(scope::CONTROL, ctrl),
            Some("control:turn.fine")
        );
        assert_eq!(
            keys.target_in(scope::PIANO_ROLL, Chord::parse("Alt+Wheel").unwrap()),
            Some("view:zoom.y")
        );
        assert_eq!(
            keys.target_in(scope::LIGHT, Chord::parse("RightClick").unwrap()),
            Some("control:solo")
        );
        // A part with no binding of its own takes the global one.
        assert_eq!(
            keys.target_in(scope::PLAYLIST, Chord::plain(Key::Space)),
            Some("view:transport.toggle")
        );
        assert_eq!(keys.target(wheel), None);
    }

    #[test]
    fn keys_json_moves_and_unbinds_and_names_what_does_not_read() {
        let (keys, wrong) = Keys::with_overrides(
            r#"{
                "global": {"F8": "view:browser", "F12": "none"},
                "playlist": {"Wheel": "view:zoom.x", "Ctrl+Wheel": "view:scroll.y"},
                "nowhere": {"F1": "view:mixer"},
                "control": {"Hyper+Wheel": "control:turn"}
            }"#,
        );
        assert_eq!(
            keys.target(Chord::parse("F8").unwrap()),
            Some("view:browser")
        );
        assert_eq!(keys.target(Chord::parse("F12").unwrap()), None);
        assert_eq!(
            keys.target_in(scope::PLAYLIST, Chord::parse("Wheel").unwrap()),
            Some("view:zoom.x")
        );
        // What it did not touch stays.
        assert_eq!(keys.target(Chord::parse("F9").unwrap()), Some("view:mixer"));
        assert_eq!(wrong.len(), 2, "{wrong:?}");
        // The file a person starts from reads back as the same bindings.
        let (again, wrong) = Keys::with_overrides(&Keys::xynos().to_json());
        assert!(wrong.is_empty());
        assert_eq!(again.to_json(), Keys::xynos().to_json());
        let (broken, wrong) = Keys::with_overrides("{");
        assert_eq!(broken.to_json(), Keys::xynos().to_json());
        assert_eq!(wrong.len(), 1);
    }

    #[test]
    fn an_override_moves_or_unbinds_a_chord() {
        let keys = Keys::from_bindings(
            XYNOS
                .iter()
                .copied()
                .chain([("Space", "none"), ("Enter", "view:transport.toggle")]),
        )
        .unwrap();
        assert_eq!(keys.target(Chord::plain(Key::Space)), None);
        assert_eq!(
            keys.shortcut("view:transport.toggle").as_deref(),
            Some("Enter")
        );
        let both = Keys::from_bindings([
            ("Space", "view:transport.toggle"),
            ("Enter", "view:transport.toggle"),
        ])
        .unwrap();
        assert_eq!(
            both.shortcut("view:transport.toggle").as_deref(),
            Some("Space or Enter")
        );
        assert!(Keys::from_bindings([("Hyper+Q", "view:mixer")]).is_err());
    }
}
