use std::collections::BTreeSet;

use xyn_input::{
    Action, ActionCatalog, ActionKind, Chord, Event, KeyAction, KeyCode as K, KeyEvent, KeymapFile,
    Mode, Modifiers as M, Preset, Resolution, Resolver, Target, load_keymap,
};

const ACTIONS: &[&str] = &[
    "route:project.undo",
    "route:transport.record",
    "view:transport.toggle",
    "view:project.save",
    "view:arrange",
    "view:channel-rack",
    "view:piano-roll",
    "view:plugin-picker",
    "view:mixer",
    "view:tool.mute",
    "route:project.save",
];

struct Catalog;

impl ActionCatalog for Catalog {
    fn lookup(&self, kind: ActionKind, name: &str) -> Option<Action> {
        let prefix = match kind {
            ActionKind::Route => "route:",
            ActionKind::View => "view:",
        };
        let id = ACTIONS
            .iter()
            .position(|action| action.strip_prefix(prefix) == Some(name))?;
        Some(Action {
            id: id as u32,
            label: name.into(),
            requires_arguments: kind == ActionKind::Route && name == "project.save",
        })
    }
}

fn fixture(text: &str) -> KeymapFile<'_> {
    KeymapFile {
        name: "user.toml",
        text,
    }
}

const FL_GAPS: &[&str] = &[
    "view:tool.delete",
    "view:tool.draw",
    "view:tool.paint",
    "view:tool.playback",
    "view:tool.select",
    "view:tool.slice",
    "view:tool.zoom",
];
const PT_GAPS: &[&str] = &[
    "view:edit-mix.toggle",
    "view:edit-mode.grid",
    "view:edit-mode.shuffle",
    "view:edit-mode.slip",
    "view:edit-mode.spot",
    "view:edit.copy",
    "view:edit.cut",
    "view:edit.duplicate",
    "view:edit.fade",
    "view:edit.fade-in",
    "view:edit.fade-out",
    "view:edit.paste",
    "view:edit.separate",
    "view:edit.trim-end",
    "view:edit.trim-start",
    "view:edit.zoom-in",
    "view:edit.zoom-out",
    "view:edit.zoom-toggle",
    "view:tool.grab",
    "view:tool.pencil",
    "view:tool.scrub",
    "view:tool.select",
    "view:tool.trim",
    "view:tool.zoom",
];

#[test]
fn preset_gaps_match_fixture_catalog_snapshot() {
    for (preset, expected) in [
        (Preset::XynOs, FL_GAPS),
        (Preset::FlStudio, FL_GAPS),
        (Preset::ProTools, PT_GAPS),
    ] {
        let loaded = load_keymap(preset.file(), None, &Catalog).unwrap();
        let gaps: BTreeSet<_> = loaded
            .gaps
            .iter()
            .map(|gap| gap.binding.target.as_str())
            .collect();
        assert_eq!(gaps, expected.iter().copied().collect(), "{preset:?}");
        assert!(loaded.describe().iter().any(
            |binding| binding.source.contains("defaults") || binding.source.contains("manual")
        ));
    }
}

#[test]
fn presets_round_trip_toml_and_keep_effective_bindings() {
    for preset in [Preset::XynOs, Preset::FlStudio, Preset::ProTools] {
        let file = preset.file();
        let original = load_keymap(file, None, &Catalog).unwrap();
        let table: toml::Table = toml::from_str(file.text).unwrap();
        let encoded = toml::to_string(&table).unwrap();
        let reloaded = load_keymap(fixture(&encoded), None, &Catalog).unwrap();
        let shape = |map: &xyn_input::LoadedKeymap| {
            map.describe()
                .iter()
                .map(|e| (e.mode, e.chord, e.target.clone(), e.label.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(shape(&original), shape(&reloaded));
    }
}

#[test]
fn override_unbind_and_unavailable_targets_replace_only_matching_slots() {
    let user = fixture(
        "[studio]\nT = \"none\"\nF5 = \"view:plugin-picker\" # source: Ethan\nF9 = \"view:future\"\nNum3 = \"view:mixer\"\n[chords]\n\"ctrl+KEY_S\" = \"none\"\n",
    );
    let loaded = load_keymap(Preset::FlStudio.file(), Some(user), &Catalog).unwrap();
    let studio = |key| loaded.keymap.lookup(Mode::Studio, Chord::new(key, M::NONE));
    assert_eq!(studio(K::KEY_T), None);
    assert_eq!(studio(K::KEY_F5), Some(Target::Action(7)));
    assert_eq!(studio(K::KEY_F9), None);
    assert_eq!(studio(K::KEY_KP3), Some(Target::Action(8)));
    assert_eq!(
        loaded
            .keymap
            .lookup(Mode::Piano, Chord::new(K::KEY_T, M::NONE)),
        Some(Target::Piano(xyn_input::PianoBinding::Note(19)))
    );
    assert_eq!(
        loaded
            .keymap
            .lookup(Mode::Piano, Chord::new(K::KEY_S, M::CTRL)),
        None
    );
    assert!(loaded.describe().iter().any(|binding| binding.key == "F5"
        && binding.source == "Ethan"
        && binding.label == "plugin-picker"));
    assert!(
        loaded
            .gaps
            .iter()
            .any(|gap| gap.binding.key == "F9" && gap.file == "user.toml" && gap.line == 4)
    );
}

#[test]
fn diagnostics_include_file_line_and_key() {
    for (text, line, key, message) in [
        (
            "[studio]\nT = \"view:tool.mute\"\nT = \"none\"",
            3,
            "T",
            "duplicate",
        ),
        (
            "[chords]\n\"Ctrl+T\" = \"view:mixer\"\n[toggles]\n\"ctrl+KEY_T\" = \"piano\"",
            4,
            "ctrl+KEY_T",
            "duplicate",
        ),
        ("[studio]\n\"Super+R\" = \"none\"", 2, "Super+R", "reserved"),
        (
            "[chords]\n\"Alt+Tab\" = \"view:mixer\"",
            2,
            "Alt+Tab",
            "reserved",
        ),
        (
            "[chords]\nSpace = \"view:transport.toggle\"",
            2,
            "Space",
            "modifier",
        ),
        (
            "[studio]\n\"Hyper+A\" = \"view:mixer\"",
            2,
            "Hyper+A",
            "physical",
        ),
        ("[studio]\nT = \"route:project.save\"", 2, "T", "arguments"),
        ("[studio]\nT = \"bogus\"", 2, "T", "target"),
        ("[piano]\nZ = \"note:128\"", 2, "Z", "offset"),
        ("[toggles]\n\"Ctrl+T\" = \"invalid\"", 2, "Ctrl+T", "toggle"),
        ("[studio]\nT = 9", 2, "T", "string"),
        ("[typo]\nT = \"view:mixer\"", 1, "typo", "section"),
    ] {
        let error = load_keymap(fixture(text), None, &Catalog).unwrap_err();
        assert_eq!(
            (error.file.as_str(), error.line, error.key.as_str()),
            ("user.toml", line, key),
            "{text}: {error}"
        );
        assert!(error.message.contains(message), "{text}: {error}");
    }
}

#[test]
fn fl_shortcuts_resolve_in_studio_and_typing_protects_letters_and_space() {
    let loaded = load_keymap(Preset::FlStudio.file(), None, &Catalog).unwrap();
    let mut resolver = Resolver::new(loaded.keymap);
    let send = |resolver: &mut Resolver, key, modifiers| {
        let chord = Chord::new(key, modifiers);
        let result = resolver.handle(Event::Key(KeyEvent {
            chord,
            action: KeyAction::Press,
            text_owned: false,
        }));
        resolver.handle(Event::Key(KeyEvent {
            chord,
            action: KeyAction::Release,
            text_owned: false,
        }));
        result
    };
    for (key, modifiers, id) in [
        (K::KEY_T, M::NONE, 9),
        (K::KEY_SPACE, M::NONE, 2),
        (K::KEY_S, M::CTRL, 3),
        (K::KEY_F5, M::NONE, 4),
        (K::KEY_F6, M::NONE, 5),
        (K::KEY_F7, M::NONE, 6),
        (K::KEY_F8, M::NONE, 7),
        (K::KEY_F9, M::NONE, 8),
    ] {
        assert_eq!(
            send(&mut resolver, key, modifiers),
            Resolution::Consumed(Target::Action(id))
        );
    }
    resolver.handle(Event::TextFocus(true));
    assert_eq!(
        send(&mut resolver, K::KEY_T, M::NONE),
        Resolution::PassThrough
    );
    assert_eq!(
        send(&mut resolver, K::KEY_SPACE, M::NONE),
        Resolution::PassThrough
    );
}
