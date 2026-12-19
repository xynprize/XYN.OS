use std::{
    collections::{HashMap, HashSet},
    fmt,
};

use toml::Spanned;

use crate::{Binding, Chord, Keymap, Mode, Modifiers, NAMED_KEYS, PianoBinding, Target};

#[derive(Debug, Clone, Copy, Default)]
pub enum Preset {
    #[default]
    XynOs,
    FlStudio,
    ProTools,
}

impl Preset {
    pub fn file(self) -> KeymapFile<'static> {
        let (name, text) = match self {
            Self::XynOs => ("xynos.toml", include_str!("../keymaps/xynos.toml")),
            Self::FlStudio => ("fl-studio.toml", include_str!("../keymaps/fl-studio.toml")),
            Self::ProTools => ("pro-tools.toml", include_str!("../keymaps/pro-tools.toml")),
        };
        KeymapFile { name, text }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct KeymapFile<'a> {
    pub name: &'a str,
    pub text: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Route,
    View,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub id: u32,
    pub label: String,
    pub requires_arguments: bool,
}

pub trait ActionCatalog {
    fn lookup(&self, kind: ActionKind, name: &str) -> Option<Action>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError {
    pub file: String,
    pub line: usize,
    pub key: String,
    pub message: String,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}: {}: {}",
            self.file, self.line, self.key, self.message
        )
    }
}

impl std::error::Error for LoadError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Description {
    pub mode: Mode,
    pub chord: Chord,
    pub key: String,
    pub target: String,
    pub label: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    pub file: String,
    pub line: usize,
    pub binding: Description,
}

#[derive(Debug)]
pub struct LoadedKeymap {
    pub keymap: Keymap,
    descriptions: Vec<Description>,
    pub gaps: Vec<Gap>,
}

impl LoadedKeymap {
    /// Resolve a script or macro target against the map that produced it.
    pub fn invocation_name(&self, target: Target) -> Option<&str> {
        self.keymap.invocation_name(target)
    }

    /// Resolvable bindings sorted by mode and physical chord for display.
    pub fn describe(&self) -> &[Description] {
        &self.descriptions
    }
}

struct Entry {
    binding: Description,
    resolved: Option<Target>,
    file: String,
    line: usize,
}

type Entries = HashMap<(Mode, Chord), Entry>;

/// Parse a preset and optional override on the control side. Merging is
/// O(bindings) expected time. Sorting the display snapshot is O(n log n).
pub fn load_keymap(
    preset: KeymapFile<'_>,
    user: Option<KeymapFile<'_>>,
    catalog: &impl ActionCatalog,
) -> Result<LoadedKeymap, LoadError> {
    let mut entries = Entries::new();
    parse(preset, &mut entries, catalog)?;
    if let Some(user) = user {
        parse(user, &mut entries, catalog)?;
    }
    let mut entries: Vec<_> = entries.into_values().collect();
    entries.sort_by_key(|e| {
        (
            e.binding.mode,
            e.binding.chord.key,
            e.binding.chord.modifiers.bits(),
        )
    });
    let mut descriptions = Vec::new();
    let mut gaps = Vec::new();
    let mut bindings = Vec::new();
    let mut invocation_names = Vec::new();
    for Entry {
        binding,
        resolved,
        file,
        line,
    } in entries
    {
        if let Some(mut target) = resolved {
            if matches!(target, Target::Script(_) | Target::Macro(_)) {
                let (_, name) = binding
                    .target
                    .split_once(':')
                    .expect("validated invocation");
                let id = invocation_names.len() as u32;
                invocation_names.push(name.into());
                target = if matches!(target, Target::Script(_)) {
                    Target::Script(id)
                } else {
                    Target::Macro(id)
                };
            }
            bindings.push(Binding {
                mode: binding.mode,
                chord: binding.chord,
                target,
            });
            descriptions.push(binding);
        } else {
            gaps.push(Gap {
                file,
                line,
                binding,
            });
        }
    }
    let mut keymap =
        Keymap::new(bindings).expect("loader validates each resolved binding before merging");
    keymap.invocation_names = invocation_names;
    Ok(LoadedKeymap {
        keymap,
        descriptions,
        gaps,
    })
}

fn parse(
    file: KeymapFile<'_>,
    entries: &mut Entries,
    catalog: &impl ActionCatalog,
) -> Result<(), LoadError> {
    type Table = HashMap<String, Spanned<HashMap<String, Spanned<String>>>>;
    let newlines: Vec<_> = file
        .text
        .match_indices('\n')
        .map(|(offset, _)| offset)
        .collect();
    let line_at = |offset| 1 + newlines.partition_point(|&newline| newline < offset);
    let mut seen = HashSet::new();
    let mut tables: Vec<_> = toml::from_str::<Table>(file.text)
        .map_err(|error| {
            let line = line_at(error.span().map_or(0, |span| span.start));
            let text = file.text.lines().nth(line - 1).unwrap_or_default().trim();
            let key = if let Some(quoted) = text.strip_prefix('"') {
                quoted.split('"').next().unwrap_or_default()
            } else if let Some(quoted) = text.strip_prefix('\'') {
                quoted.split('\'').next().unwrap_or_default()
            } else {
                text.split('=').next().unwrap_or_default().trim()
            };
            failure(file, line, key, error.message())
        })?
        .into_iter()
        .collect();
    tables.sort_by_key(|(_, table)| table.span().start);
    for (section, table) in tables {
        let default_modes: &[Mode] = match section.as_str() {
            "studio" => &[Mode::Studio],
            "piano" => &[Mode::Piano],
            "chords" => &[Mode::Off, Mode::Studio, Mode::Piano, Mode::Typing],
            "toggles" => &[Mode::Off, Mode::Studio, Mode::Piano],
            _ => {
                return Err(failure(
                    file,
                    line_at(table.span().start),
                    &section,
                    "unknown section",
                ));
            }
        };
        let mut table: Vec<_> = table.into_inner().into_iter().collect();
        table.sort_by_key(|(_, value)| value.span().start);
        for (key, value) in table {
            let span = value.span();
            let line = line_at(span.start);
            let err = |message| failure(file, line, &key, message);
            let chord = parse_chord(&key).ok_or_else(|| err("invalid physical chord"))?;
            if chord.is_reserved() || chord.key.modifier().is_some() {
                return Err(err("binding is reserved by the desktop"));
            }
            if matches!(section.as_str(), "chords" | "toggles")
                && chord.modifiers == Modifiers::NONE
            {
                return Err(err("section requires a modifier chord"));
            }
            let source = file.text[span.end..]
                .split('\n')
                .next()
                .unwrap_or_default()
                .trim()
                .strip_prefix('#')
                .map(str::trim)
                .map(|comment| comment.strip_prefix("source:").unwrap_or(comment).trim())
                .filter(|comment| !comment.is_empty())
                .unwrap_or(file.name);
            let value = value.into_inner();
            let modes = if section == "toggles" && value == "piano" {
                &[Mode::Studio, Mode::Piano]
            } else {
                default_modes
            };
            if modes.iter().any(|&mode| !seen.insert((mode, chord))) {
                return Err(err("duplicate binding in mode"));
            }
            if value == "none" {
                for &mode in modes {
                    entries.remove(&(mode, chord));
                }
                continue;
            }
            let (resolved, label) = resolve(&section, &value, catalog).map_err(err)?;
            for &mode in modes {
                if mode == Mode::Piano
                    && chord.modifiers == Modifiers::NONE
                    && !matches!(resolved, Some(Target::Piano(_)))
                {
                    return Err(err("plain Piano bindings require a piano target"));
                }
                entries.insert(
                    (mode, chord),
                    Entry {
                        binding: Description {
                            mode,
                            chord,
                            key: key.clone(),
                            target: value.clone(),
                            label: label.clone(),
                            source: source.into(),
                        },
                        resolved,
                        file: file.name.into(),
                        line,
                    },
                );
            }
        }
    }
    Ok(())
}

fn resolve(
    section: &str,
    value: &str,
    catalog: &impl ActionCatalog,
) -> Result<(Option<Target>, String), &'static str> {
    if section == "toggles" {
        return match value {
            "piano" => Ok((Some(Target::TogglePiano), "Toggle Piano".into())),
            "off" => Ok((Some(Target::ToggleOff), "Toggle shortcut layer".into())),
            _ => Err("invalid toggle target"),
        };
    }
    if section == "piano" {
        let piano = match value {
            "piano:octave-down" => Some(PianoBinding::OctaveDown),
            "piano:octave-up" => Some(PianoBinding::OctaveUp),
            "piano:velocity-down" => Some(PianoBinding::VelocityDown),
            "piano:velocity-up" => Some(PianoBinding::VelocityUp),
            _ if value.starts_with("note:") => {
                let pitch = value[5..]
                    .parse::<u8>()
                    .ok()
                    .filter(|&n| n <= 127)
                    .ok_or("invalid note offset")?;
                Some(PianoBinding::Note(pitch))
            }
            _ => None,
        };
        if let Some(binding) = piano {
            return Ok((Some(Target::Piano(binding)), value.into()));
        }
    }
    let (kind, name) = value
        .split_once(':')
        .filter(|(_, name)| !name.is_empty())
        .ok_or("invalid target")?;
    let kind = match kind {
        "route" => ActionKind::Route,
        "view" => ActionKind::View,
        "script" | "macro" if valid_script_name(name) => {
            let target = if kind == "script" {
                Target::Script(0)
            } else {
                Target::Macro(0)
            };
            return Ok((Some(target), name.into()));
        }
        "script" | "macro" => return Err("invalid script name"),
        _ => return Err("unsupported target kind"),
    };
    match catalog.lookup(kind, name) {
        Some(action) if action.requires_arguments => Err("target requires arguments"),
        Some(action) => Ok((Some(Target::Action(action.id)), action.label)),
        None => Ok((None, value.into())),
    }
}

fn failure(file: KeymapFile<'_>, line: usize, key: &str, message: &str) -> LoadError {
    LoadError {
        file: file.name.into(),
        line,
        key: key.into(),
        message: message.into(),
    }
}

pub(crate) fn parse_chord(key: &str) -> Option<Chord> {
    let (mods, key) = key.rsplit_once('+').unwrap_or(("", key));
    let mut modifiers = Modifiers::NONE;
    for part in mods.split('+').filter(|_| !mods.is_empty()) {
        let bit = match part.trim().to_ascii_lowercase().as_str() {
            "ctrl" => Modifiers::CTRL,
            "alt" => Modifiers::ALT,
            "shift" => Modifiers::SHIFT,
            "super" => Modifiers::SUPER,
            _ => return None,
        };
        if modifiers.contains(bit) {
            return None;
        }
        modifiers = modifiers | bit;
    }
    let key = key.trim().to_ascii_uppercase();
    let lookup = match key.as_str() {
        "-" => "KEY_MINUS".into(),
        "=" => "KEY_EQUAL".into(),
        "[" => "KEY_LEFTBRACE".into(),
        "]" => "KEY_RIGHTBRACE".into(),
        "ESCAPE" => "KEY_ESC".into(),
        name if name.starts_with("KEY_") => key,
        name if name.starts_with("NUM") => format!("KEY_KP{}", &name[3..]),
        name => format!("KEY_{name}"),
    };
    NAMED_KEYS
        .iter()
        .find(|(name, _)| *name == lookup)
        .map(|(_, key)| Chord::new(*key, modifiers))
}

pub(crate) fn defaults() -> Keymap {
    struct NoActions;
    impl ActionCatalog for NoActions {
        fn lookup(&self, _kind: ActionKind, _name: &str) -> Option<Action> {
            None
        }
    }
    load_keymap(Preset::default().file(), None, &NoActions)
        .expect("built-in XynOS keymap is valid")
        .keymap
}

pub(crate) fn valid_script_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
