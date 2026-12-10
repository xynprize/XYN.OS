use proptest::prelude::*;
use xyn_input::{
    Binding, BindingError, Chord, Event, KeyAction, KeyCode as K, KeyEvent, Keymap, Mode,
    ModeCause, ModeChanged, Modifiers as M, NAMED_KEYS, Resolution as R, Resolver, Target,
};

fn key(key: K, modifiers: M, action: KeyAction) -> Event {
    Event::Key(KeyEvent {
        chord: Chord::new(key, modifiers),
        action,
        text_owned: false,
    })
}

fn press(resolver: &mut Resolver, key_code: K, modifiers: M) -> R {
    let result = resolver.handle(key(key_code, modifiers, KeyAction::Press));
    resolver.handle(key(key_code, modifiers, KeyAction::Release));
    result
}

fn changed(from: Mode, to: Mode, cause: ModeCause) -> R {
    R::ModeChanged(ModeChanged { from, to, cause })
}

fn binding(mode: Mode, key: K, modifiers: M, target: Target) -> Binding {
    Binding {
        mode,
        chord: Chord::new(key, modifiers),
        target,
    }
}

#[test]
fn focus_overrides_restore_the_selected_layer_and_off_remembers_piano() {
    use Mode::*;
    use ModeCause::*;
    let mut resolver = Resolver::new(Keymap::defaults());
    let toggle = M::CTRL | M::SHIFT;
    let steps = [
        (
            key(K::KEY_T, M::CTRL, KeyAction::Press),
            changed(Studio, Piano, TogglePiano),
        ),
        (
            key(K::KEY_T, M::CTRL, KeyAction::Repeat),
            R::Consumed(Target::Suppress),
        ),
        (
            key(K::KEY_T, M::NONE, KeyAction::Release),
            R::Consumed(Target::Suppress),
        ),
        (Event::TextFocus(true), changed(Piano, Typing, TextFocus)),
        (Event::TextFocus(true), R::PassThrough),
        (key(K::KEY_SPACE, M::NONE, KeyAction::Press), R::PassThrough),
        (Event::WindowFocus(false), changed(Typing, Off, WindowFocus)),
        (key(K::KEY_T, toggle, KeyAction::Press), R::PassThrough),
        (Event::WindowFocus(true), changed(Off, Typing, WindowFocus)),
        (Event::TextFocus(false), changed(Typing, Piano, TextFocus)),
        (Event::TextFocus(false), R::PassThrough),
        (
            key(K::KEY_T, toggle, KeyAction::Press),
            changed(Piano, Off, ToggleOff),
        ),
        (
            key(K::KEY_T, toggle, KeyAction::Release),
            R::Consumed(Target::Suppress),
        ),
        (key(K::KEY_T, M::CTRL, KeyAction::Press), R::PassThrough),
        (key(K::KEY_T, M::CTRL, KeyAction::Release), R::PassThrough),
        (
            key(K::KEY_T, toggle, KeyAction::Press),
            changed(Off, Piano, ToggleOff),
        ),
        (
            key(K::KEY_T, toggle, KeyAction::Release),
            R::Consumed(Target::Suppress),
        ),
        (
            key(K::KEY_T, M::CTRL, KeyAction::Press),
            changed(Piano, Studio, TogglePiano),
        ),
    ];
    for (event, expected) in steps {
        assert_eq!(resolver.handle(event), expected, "{event:?}");
    }
}

#[test]
fn studio_keys_and_piano_chords_follow_the_map_without_retriggering() {
    let target = Target::Action(43);
    let mut resolver = Resolver::new(
        Keymap::new([
            binding(Mode::Studio, K::KEY_C, M::NONE, target),
            binding(Mode::Studio, K::KEY_T, M::CTRL, Target::TogglePiano),
            binding(Mode::Piano, K::KEY_S, M::CTRL, target),
        ])
        .unwrap(),
    );
    assert_eq!(
        resolver.handle(key(K::KEY_C, M::NONE, KeyAction::Press)),
        R::Consumed(target)
    );
    assert_eq!(
        resolver.handle(key(K::KEY_C, M::NONE, KeyAction::Press)),
        R::Consumed(Target::Suppress)
    );
    assert!(matches!(
        press(&mut resolver, K::KEY_T, M::CTRL),
        R::ModeChanged(_)
    ));
    assert_eq!(resolver.held_mode(K::KEY_C), Some(Mode::Studio));
    assert_eq!(
        resolver.handle(key(K::KEY_C, M::SHIFT, KeyAction::Release)),
        R::Consumed(Target::Suppress)
    );
    assert_eq!(resolver.held_mode(K::KEY_C), None);
    assert_eq!(press(&mut resolver, K::KEY_C, M::NONE), R::PassThrough);
    assert_eq!(press(&mut resolver, K::KEY_S, M::CTRL), R::Consumed(target));
    resolver.handle(Event::WindowFocus(false));
    assert_eq!(press(&mut resolver, K::KEY_S, M::CTRL), R::PassThrough);
}

#[test]
fn typing_protects_edit_keys_and_honors_widget_owned_shortcuts() {
    let target = Target::Action(1);
    let mut resolver = Resolver::new(
        Keymap::new([
            binding(Mode::Typing, K::KEY_Q, M::SHIFT, target),
            binding(Mode::Typing, K::KEY_SPACE, M::SHIFT, target),
            binding(Mode::Typing, K::KEY_C, M::CTRL, target),
            binding(Mode::Typing, K::KEY_S, M::CTRL, target),
        ])
        .unwrap(),
    );
    resolver.handle(Event::TextFocus(true));
    for (key, mods) in [
        (K::KEY_Q, M::SHIFT),
        (K::KEY_SPACE, M::SHIFT),
        (K::KEY_C, M::CTRL),
    ] {
        assert_eq!(press(&mut resolver, key, mods), R::PassThrough);
    }
    let owned = Event::Key(KeyEvent {
        chord: Chord::new(K::KEY_S, M::CTRL),
        action: KeyAction::Press,
        text_owned: true,
    });
    assert_eq!(resolver.handle(owned), R::PassThrough);
    assert_eq!(
        resolver.handle(key(K::KEY_S, M::CTRL, KeyAction::Release)),
        R::PassThrough
    );
    assert_eq!(press(&mut resolver, K::KEY_S, M::CTRL), R::Consumed(target));
}

#[test]
fn focus_loss_clears_held_keys_and_ignores_all_background_keys() {
    let mut resolver = Resolver::new(Keymap::defaults());
    resolver.handle(key(K::KEY_T, M::CTRL, KeyAction::Press));
    assert_eq!(resolver.held_mode(K::KEY_T), Some(Mode::Studio));
    resolver.handle(Event::WindowFocus(false));
    assert_eq!(resolver.held_mode(K::KEY_T), None);
    assert_eq!(
        press(&mut resolver, K::KEY_T, M::CTRL | M::SHIFT),
        R::PassThrough
    );
    resolver.handle(Event::WindowFocus(true));
    assert_eq!(
        resolver.handle(key(K::KEY_T, M::CTRL, KeyAction::Repeat)),
        R::PassThrough
    );
    assert_eq!(resolver.mode(), Mode::Piano);
}

#[test]
fn reserved_desktop_keys_never_bind() {
    let combos = [
        (K::KEY_R, M::SUPER),
        (K::KEY_F1, M::CTRL | M::ALT),
        (K::KEY_F12, M::CTRL | M::ALT | M::SHIFT),
        (K::KEY_DELETE, M::CTRL | M::ALT),
        (K::KEY_TAB, M::ALT | M::SHIFT),
        (K::KEY_F4, M::ALT),
        (K::KEY_PRINT, M::NONE),
        (K::KEY_SYSRQ, M::NONE),
        (K::KEY_POWER, M::NONE),
        (K::KEY_SLEEP, M::NONE),
        (K::KEY_PLAYPAUSE, M::NONE),
        (K::KEY_VOLUMEUP, M::CTRL),
    ];
    for (key, modifiers) in combos {
        let reserved = Chord::new(key, modifiers);
        for mode in [Mode::Off, Mode::Studio, Mode::Piano, Mode::Typing] {
            let entry = Binding {
                mode,
                chord: reserved,
                target: Target::Action(1),
            };
            assert_eq!(
                Keymap::new([entry]).unwrap_err(),
                BindingError::Reserved(reserved)
            );
        }
    }
    for key in [
        K::KEY_SELECTIVE_SCREENSHOT,
        K::KEY_MEDIA_REPEAT,
        K::KEY_STOP_RECORD,
    ] {
        for modifiers in [M::NONE, M::CTRL, M::ALT | M::SHIFT] {
            let chord = Chord::new(key, modifiers);
            assert_eq!(
                Keymap::new([binding(Mode::Studio, key, modifiers, Target::Action(1))])
                    .unwrap_err(),
                BindingError::Reserved(chord)
            );
            assert_eq!(
                press(&mut Resolver::new(Keymap::defaults()), key, modifiers),
                R::PassThrough
            );
        }
    }
    let plain = binding(Mode::Off, K::KEY_C, M::NONE, Target::Action(1));
    assert_eq!(
        Keymap::new([plain]).unwrap_err(),
        BindingError::PlainKey(Mode::Off)
    );
}

#[test]
fn physical_names_match_sample_linux_uapi_values() {
    for (name, code) in [
        ("KEY_Q", 16),
        ("KEY_T", 20),
        ("KEY_C", 46),
        ("KEY_LEFTALT", 56),
        ("KEY_F12", 88),
        ("KEY_RIGHTCTRL", 97),
        ("KEY_UP", 103),
        ("KEY_DELETE", 111),
        ("KEY_RIGHTMETA", 126),
        ("KEY_PLAYPAUSE", 164),
        ("KEY_PRINT", 210),
        ("KEY_FRAMEBACK", 0x1b4),
        ("KEY_PAUSE_RECORD", 0x272),
        ("KEY_STOP_RECORD", 0x271),
        ("KEY_MEDIA_REPEAT", 0x1b7),
        ("KEY_SELECTIVE_SCREENSHOT", 0x27a),
    ] {
        assert!(NAMED_KEYS.contains(&(name, K::new(code).unwrap())));
    }
    assert_eq!(K::KEY_LEFTCTRL.modifier(), K::KEY_RIGHTCTRL.modifier());
    assert_eq!(K::KEY_LEFTALT.modifier(), K::KEY_RIGHTALT.modifier());
    assert_eq!(K::KEY_LEFTSHIFT.modifier(), K::KEY_RIGHTSHIFT.modifier());
    assert_eq!(K::KEY_LEFTMETA.modifier(), K::KEY_RIGHTMETA.modifier());
    assert!(K::new(0x2ff).is_some());
    assert!(K::new(0x300).is_none());
}

proptest! {
    #[test]
    fn release_never_leaves_a_key_held_and_typing_admits_edit_keys(
        steps in prop::collection::vec((0_u8..8, 0_usize..10, any::<bool>()), 1..128)
    ) {
        let text_keys = [
            K::KEY_C, K::KEY_R, K::KEY_0, K::KEY_5, K::KEY_SPACE, K::KEY_BACKSPACE,
            K::KEY_UP, K::KEY_LEFT, K::KEY_ENTER, K::KEY_DELETE,
        ];
        let mut bindings = Vec::new();
        for key in text_keys {
            bindings.push(binding(Mode::Studio, key, M::NONE, Target::Action(1)));
            bindings.push(binding(Mode::Typing, key, M::SHIFT, Target::Action(1)));
        }
        let mut resolver = Resolver::new(Keymap::new(bindings).unwrap());
        for (operation, index, shifted) in steps {
            let code = text_keys[index];
            let mods = if shifted { M::SHIFT } else { M::NONE };
            match operation {
                0 => { resolver.handle(Event::WindowFocus(true)); }
                1 => { resolver.handle(Event::WindowFocus(false)); }
                2 => { resolver.handle(Event::TextFocus(true)); }
                3 => { resolver.handle(Event::TextFocus(false)); }
                4 | 5 => {
                    let fresh_typing = resolver.mode() == Mode::Typing && resolver.held_mode(code).is_none();
                    let result = resolver.handle(key(code, mods, KeyAction::Press));
                    if fresh_typing {
                        prop_assert_eq!(result, R::PassThrough);
                    }
                }
                6 => {
                    let held = resolver.held_mode(code);
                    resolver.handle(key(code, mods, KeyAction::Repeat));
                    prop_assert_eq!(resolver.held_mode(code), held);
                }
                _ => {
                    resolver.handle(key(code, mods, KeyAction::Release));
                    prop_assert_eq!(resolver.held_mode(code), None);
                }
            }
        }
    }
}
