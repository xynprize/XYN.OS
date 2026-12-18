use std::{cell::RefCell, collections::VecDeque, io, num::NonZeroUsize, rc::Rc};

use xyn_input::{
    Chord, Event, FramedNote, InputError, InputEvent, InputSource, KeyAction, KeyCode as K,
    KeyEvent, Keymap, LiveNotes, Mode, ModeCause, ModeChanged, Modifiers as M, PianoInput,
    Resolution, Target,
};

#[derive(Debug, Default)]
struct Fake {
    io: VecDeque<Result<InputEvent, InputError>>,
    opens: usize,
    closes: usize,
    reads: usize,
    open: bool,
    denied: bool,
}

#[derive(Debug, Clone, Default)]
struct Source(Rc<RefCell<Fake>>);

impl Source {
    fn key(&self, time_ns: u64, code: K, value: i32) {
        self.0.borrow_mut().io.push_back(Ok(InputEvent {
            time_ns,
            code: code.raw(),
            value,
        }));
    }

    fn chord(&self, time_ns: u64, key: K) {
        self.key(time_ns, key, 1);
        self.key(time_ns, key, 0);
    }

    fn fail(&self, error: InputError) {
        self.0.borrow_mut().io.push_back(Err(error));
    }
}

impl InputSource for Source {
    fn open(&mut self) -> Result<(), InputError> {
        let mut fake = self.0.borrow_mut();
        assert!(!fake.open);
        if fake.denied {
            return Err(InputError::PermissionDenied);
        }
        fake.opens += 1;
        fake.open = true;
        fake.io.clear();
        Ok(())
    }

    fn read(&mut self) -> Result<Option<InputEvent>, InputError> {
        let mut fake = self.0.borrow_mut();
        assert!(fake.open, "never read a closed input source");
        fake.reads += 1;
        fake.io.pop_front().transpose()
    }

    fn close(&mut self) {
        let mut fake = self.0.borrow_mut();
        if fake.open {
            fake.closes += 1;
        }
        fake.open = false;
        fake.io.clear();
    }
}

fn shell_key(key: K, modifiers: M, action: KeyAction) -> Event {
    Event::Key(KeyEvent {
        chord: Chord::new(key, modifiers),
        action,
        text_owned: false,
    })
}

fn toggle(input: &mut PianoInput<Source>, time_ns: u64, modifiers: M) -> xyn_input::InputUpdate {
    let event = input.handle(shell_key(K::KEY_T, modifiers, KeyAction::Press), time_ns);
    input.handle(shell_key(K::KEY_T, modifiers, KeyAction::Release), time_ns);
    event
}

fn prepare(capacity: usize) -> (PianoInput<Source>, LiveNotes, Source) {
    let source = Source::default();
    let (mut input, live) = PianoInput::new(
        Keymap::defaults(),
        source.clone(),
        NonZeroUsize::new(capacity).unwrap(),
    );
    assert_eq!(input.mode(), Mode::Studio);
    assert_eq!(source.0.borrow().opens, 0);
    assert_eq!(toggle(&mut input, 0, M::CTRL).failure, None);
    assert_eq!(input.mode(), Mode::Piano);
    // The mode chord modifier was held when the raw fd opened.
    source.key(0, K::KEY_LEFTCTRL, 0);
    assert!(input.poll(0).unwrap());
    (input, live, source)
}

fn pump(input: &mut PianoInput<Source>) {
    while input.poll(u64::MAX).unwrap() {}
}

fn note(frame: usize, note: u8, velocity: u8, on: bool) -> FramedNote {
    FramedNote {
        frame,
        note,
        velocity,
        on,
    }
}

fn ms(ms: u64) -> u64 {
    ms * 1_000_000
}

fn drain(live: &mut LiveNotes, start_ns: u64, frames: usize) -> Vec<FramedNote> {
    let mut out = [FramedNote::default(); 256];
    let count = live.drain_block(start_ns, frames, 48_000, &mut out);
    out[..count].to_vec()
}

#[test]
fn reader_is_closed_and_no_events_are_pulled_during_typing() {
    let (mut input, mut live, source) = prepare(8);
    source.key(ms(1), K::KEY_Z, 1);
    pump(&mut input);
    let update = input.handle(Event::TextFocus(true), ms(2));
    assert_eq!(
        update.resolution,
        Resolution::ModeChanged(ModeChanged {
            from: Mode::Piano,
            to: Mode::Typing,
            cause: ModeCause::TextFocus,
        })
    );
    assert!(!source.0.borrow().open);
    assert_eq!(
        drain(&mut live, 0, 128),
        [note(48, 60, 100, true), note(96, 60, 0, false)]
    );
    let reads = source.0.borrow().reads;
    source.chord(ms(3), K::KEY_Q);
    for _ in 0..4 {
        assert!(!input.poll(ms(3)).unwrap());
    }
    assert_eq!(source.0.borrow().reads, reads);
    assert_eq!(source.0.borrow().closes, 1);
    assert!(matches!(
        input.handle(Event::TextFocus(false), ms(4)).resolution,
        Resolution::ModeChanged(_)
    ));
    assert_eq!(source.0.borrow().opens, 2);
    assert!(!input.poll(ms(4)).unwrap());
    source.chord(ms(5), K::KEY_W);
    pump(&mut input);
    assert_eq!(
        drain(&mut live, ms(4), 128),
        [note(48, 74, 100, true), note(48, 74, 0, false)]
    );
}

#[test]
fn every_piano_exit_releases_held_notes_before_reporting_the_change() {
    for cause in [
        ModeCause::TogglePiano,
        ModeCause::ToggleOff,
        ModeCause::TextFocus,
        ModeCause::WindowFocus,
        ModeCause::DeviceDisconnected,
        ModeCause::ReaderError,
    ] {
        let (mut input, mut live, source) = prepare(8);
        source.key(ms(1), K::KEY_Z, 1);
        source.key(ms(1), K::KEY_Q, 1);
        pump(&mut input);
        assert_eq!(
            drain(&mut live, 0, 64),
            [note(48, 60, 100, true), note(48, 72, 100, true)]
        );
        let update = match cause {
            ModeCause::TogglePiano => toggle(&mut input, ms(2), M::CTRL).resolution,
            ModeCause::ToggleOff => toggle(&mut input, ms(2), M::CTRL | M::SHIFT).resolution,
            ModeCause::TextFocus => input.handle(Event::TextFocus(true), ms(2)).resolution,
            ModeCause::WindowFocus => input.handle(Event::WindowFocus(false), ms(2)).resolution,
            ModeCause::DeviceDisconnected | ModeCause::ReaderError => {
                let error = if cause == ModeCause::DeviceDisconnected {
                    InputError::Disconnected
                } else {
                    InputError::Io(io::ErrorKind::BrokenPipe)
                };
                source.fail(error);
                let failure = input.poll(ms(2)).unwrap_err();
                assert_eq!(failure.error, error);
                Resolution::ModeChanged(failure.change)
            }
        };
        assert_eq!(
            update,
            Resolution::ModeChanged(ModeChanged {
                from: Mode::Piano,
                to: input.mode(),
                cause,
            })
        );
        assert_ne!(input.mode(), Mode::Piano, "{cause:?}");
        assert!(!source.0.borrow().open);
        assert_eq!(
            drain(&mut live, ms(2), 64),
            [note(0, 60, 0, false), note(0, 72, 0, false)]
        );
        assert!(!input.poll(ms(3)).unwrap());
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn piano_toggle_cannot_enable_raw_input_by_itself() {
    let (mut input, _) = PianoInput::new(
        Keymap::defaults(),
        xyn_input::EvdevSource::default(),
        NonZeroUsize::new(8).unwrap(),
    );
    let update = input.handle(shell_key(K::KEY_T, M::CTRL, KeyAction::Press), 0);
    assert_eq!(update.failure.unwrap().error, InputError::PermissionDenied);
    assert_eq!(input.mode(), Mode::Studio);
    assert!(input.readiness_fd().is_none());
    assert!(!input.poll(1).unwrap());
}

#[test]
fn permission_denial_leaves_studio_working_and_reader_closed() {
    let source = Source::default();
    source.0.borrow_mut().denied = true;
    let (mut input, mut live) = PianoInput::new(
        Keymap::defaults(),
        source.clone(),
        NonZeroUsize::new(4).unwrap(),
    );
    let update = toggle(&mut input, 0, M::CTRL);
    assert_eq!(update.failure.unwrap().error, InputError::PermissionDenied);
    assert_eq!(input.mode(), Mode::Studio);
    assert!(!input.poll(0).unwrap());
    assert_eq!(source.0.borrow().reads, 0);
    assert!(drain(&mut live, 0, 64).is_empty());
    source.0.borrow_mut().denied = false;
    assert_eq!(toggle(&mut input, 0, M::CTRL).failure, None);
    assert_eq!(input.mode(), Mode::Piano);
}

#[test]
fn timestamps_land_on_exact_frames_across_rates_and_block_sizes() {
    let samples = |frame: u64, rate: u32| (frame * 1_000_000_000).div_ceil(u64::from(rate));
    for rate in [44_100, 48_000, 96_000] {
        for frames in [32, 64, 128, 1024] {
            let (mut input, mut live, source) = prepare(4);
            let start = ms(100);
            let next = start + samples(frames, rate);
            source.key(start - 1, K::KEY_Z, 1);
            source.key(start + samples(frames / 2, rate), K::KEY_Z, 0);
            source.chord(next + samples(5, rate), K::KEY_Q);
            pump(&mut input);
            let output = &mut [FramedNote::default(); 8];
            let count = live.drain_block(start, frames as usize, rate, output);
            assert_eq!(
                &output[..count],
                [
                    note(0, 60, 100, true),
                    note(frames as usize / 2, 60, 0, false)
                ]
            );
            assert_eq!(live.late_events(), 1);
            let count = live.drain_block(next, frames as usize, rate, output);
            assert_eq!(
                &output[..count],
                [note(5, 72, 100, true), note(5, 72, 0, false)]
            );
        }
    }
}

#[test]
fn note_mapping_survives_octave_changes_and_clamps_limits() {
    let (mut input, mut live, source) = prepare(32);
    source.key(ms(1), K::KEY_Z, 1);
    source.key(ms(1), K::KEY_Z, 2);
    source.chord(ms(1), K::KEY_EQUAL);
    source.chord(ms(2), K::KEY_P);
    source.key(ms(3), K::KEY_Z, 0);
    for _ in 0..16 {
        source.chord(ms(4), K::KEY_EQUAL);
        source.chord(ms(4), K::KEY_RIGHTBRACE);
    }
    source.chord(ms(5), K::KEY_Z);
    source.chord(ms(5), K::KEY_P);
    for _ in 0..24 {
        source.chord(ms(6), K::KEY_MINUS);
        source.chord(ms(6), K::KEY_LEFTBRACE);
    }
    source.chord(ms(7), K::KEY_0);
    pump(&mut input);
    assert_eq!(input.out_of_range_presses(), 1);
    assert_eq!(
        drain(&mut live, 0, 512),
        [
            note(48, 60, 100, true),
            note(96, 100, 100, true),
            note(96, 100, 0, false),
            note(144, 60, 0, false),
            note(240, 120, 127, true),
            note(240, 120, 0, false),
            note(336, 27, 1, true),
            note(336, 27, 0, false),
        ]
    );
}

#[test]
fn shell_does_not_sound_notes_and_both_control_keys_suppress_plain_notes() {
    let (mut input, mut live, source) = prepare(8);
    assert_eq!(
        input
            .handle(shell_key(K::KEY_Z, M::NONE, KeyAction::Press), ms(1))
            .resolution,
        Resolution::Consumed(Target::Suppress)
    );
    assert!(drain(&mut live, 0, 128).is_empty());
    source.key(ms(1), K::KEY_LEFTCTRL, 1);
    source.key(ms(1), K::KEY_RIGHTCTRL, 1);
    source.key(ms(1), K::KEY_LEFTCTRL, 0);
    source.chord(ms(1), K::KEY_S);
    source.key(ms(2), K::KEY_RIGHTCTRL, 0);
    source.chord(ms(2), K::KEY_S);
    pump(&mut input);
    assert_eq!(
        drain(&mut live, 0, 128),
        [note(96, 61, 100, true), note(96, 61, 0, false)]
    );
}

#[test]
fn overflow_drops_oldest_pending_onsets_but_keeps_all_releases() {
    let (mut input, mut live, source) = prepare(2);
    source.key(ms(1), K::KEY_Z, 1);
    pump(&mut input);
    assert_eq!(drain(&mut live, 0, 64), [note(48, 60, 100, true)]);
    source.key(ms(2), K::KEY_X, 1);
    source.key(ms(3), K::KEY_C, 1);
    source.key(ms(4), K::KEY_V, 1);
    for key in [K::KEY_Z, K::KEY_X, K::KEY_C, K::KEY_V] {
        source.key(ms(5), key, 0);
    }
    pump(&mut input);
    assert_eq!(
        drain(&mut live, 0, 512),
        [
            note(144, 64, 100, true),
            note(192, 65, 100, true),
            note(240, 60, 0, false),
            note(240, 62, 0, false),
            note(240, 64, 0, false),
            note(240, 65, 0, false),
        ]
    );
    assert_eq!(live.overwritten_onsets(), 1);
    assert_eq!(input.refused_onsets(), 0);
}

#[test]
fn exhausted_release_reserve_stops_admitting_new_notes() {
    let (mut input, mut live, source) = prepare(2);
    for t in 1..=150 {
        source.chord(ms(t), K::KEY_Z);
    }
    pump(&mut input);
    let drained = drain(&mut live, 0, 8_000);
    assert_eq!(drained.iter().filter(|event| !event.on).count(), 130);
    assert_eq!(drained.iter().filter(|event| event.on).count(), 2);
    assert_eq!(live.overwritten_onsets(), 128);
    assert_eq!(input.refused_onsets(), 20);
    source.chord(ms(151), K::KEY_Z);
    pump(&mut input);
    assert_eq!(
        drain(&mut live, ms(151), 32),
        [note(0, 60, 100, true), note(0, 60, 0, false)]
    );
}

#[test]
fn drain_uses_preallocated_memory_and_leaves_short_output_pending() {
    let (mut input, mut live, source) = prepare(4);
    source.chord(ms(1), K::KEY_Z);
    pump(&mut input);
    let mut output = [FramedNote::default(); 1];
    let allocs = allocation_counter::measure(|| {
        assert_eq!(live.drain_block(0, 64, 48_000, &mut output), 1);
        assert_eq!(output[0], note(48, 60, 100, true));
        assert_eq!(live.drain_block(ms(2), 64, 48_000, &mut output), 1);
        assert_eq!(output[0], note(0, 60, 0, false));
    });
    assert_eq!(allocs.count_total, 0, "{allocs:?}");
    assert_eq!(allocs.count_current, 0, "{allocs:?}");
    assert_eq!(allocs.bytes_total, 0, "{allocs:?}");
    assert_eq!(allocs.bytes_current, 0, "{allocs:?}");
    assert_eq!(live.late_events(), 1);
}

#[test]
fn overlapping_keys_at_one_pitch_release_after_the_last_key() {
    let (mut input, mut live, source) = prepare(8);
    source.key(ms(1), K::KEY_Q, 1);
    source.chord(ms(2), K::KEY_EQUAL);
    source.key(ms(3), K::KEY_Z, 1);
    source.key(ms(4), K::KEY_Q, 0);
    source.key(ms(5), K::KEY_Z, 0);
    pump(&mut input);
    assert_eq!(
        drain(&mut live, 0, 512),
        [note(48, 72, 100, true), note(240, 72, 0, false)]
    );
}

#[test]
fn changing_keymaps_releases_held_pitches_and_waits_for_the_next_press() {
    let (mut input, mut live, source) = prepare(8);
    source.key(ms(1), K::KEY_Z, 1);
    pump(&mut input);
    let map = Keymap::new([xyn_input::Binding {
        mode: Mode::Piano,
        chord: Chord::new(K::KEY_Z, M::NONE),
        target: Target::Piano(xyn_input::PianoBinding::Note(12)),
    }])
    .unwrap();
    input.replace_keymap(map, ms(2));
    source.key(ms(3), K::KEY_Z, 2);
    source.key(ms(3), K::KEY_Z, 0);
    source.chord(ms(4), K::KEY_Z);
    pump(&mut input);
    assert_eq!(
        drain(&mut live, 0, 512),
        [
            note(48, 60, 100, true),
            note(96, 60, 0, false),
            note(192, 72, 100, true),
            note(192, 72, 0, false),
        ]
    );
}

fn start_from_shell_with_ctrl(held_key: Option<K>) -> (PianoInput<Source>, LiveNotes, Source) {
    let source = Source::default();
    let (mut input, live) = PianoInput::new(
        Keymap::defaults(),
        source.clone(),
        NonZeroUsize::new(8).unwrap(),
    );
    if let Some(key) = held_key {
        input.handle(shell_key(key, M::CTRL, KeyAction::Press), 0);
    }
    assert_eq!(toggle(&mut input, 0, M::CTRL).failure, None);
    (input, live, source)
}

#[test]
fn shell_only_ctrl_release_unblocks_the_first_raw_note() {
    let (mut input, mut live, source) = start_from_shell_with_ctrl(None);
    input.handle(
        shell_key(K::KEY_LEFTCTRL, M::NONE, KeyAction::Release),
        ms(1),
    );
    source.chord(ms(2), K::KEY_Z);
    pump(&mut input);
    assert_eq!(
        drain(&mut live, 0, 128),
        [note(96, 60, 100, true), note(96, 60, 0, false)]
    );
}

#[test]
fn ctrl_release_on_another_keyboard_clears_the_shell_seed() {
    let (mut input, mut live, selected_keyboard) =
        start_from_shell_with_ctrl(Some(K::KEY_RIGHTCTRL));
    // Ctrl was held on a different keyboard. Only the shell sees its keyup.
    input.handle(
        shell_key(K::KEY_RIGHTCTRL, M::NONE, KeyAction::Release),
        ms(1),
    );
    selected_keyboard.chord(ms(2), K::KEY_Z);
    pump(&mut input);
    assert_eq!(
        drain(&mut live, 0, 128),
        [note(96, 60, 100, true), note(96, 60, 0, false)]
    );
}

#[test]
fn a_late_shell_release_cannot_undo_a_newer_raw_ctrl_press() {
    let (mut input, mut live, source) = start_from_shell_with_ctrl(Some(K::KEY_LEFTCTRL));
    source.key(ms(2), K::KEY_LEFTCTRL, 1);
    pump(&mut input);
    input.handle(
        shell_key(K::KEY_LEFTCTRL, M::NONE, KeyAction::Release),
        ms(1),
    );
    source.chord(ms(3), K::KEY_Z);
    source.key(ms(4), K::KEY_LEFTCTRL, 0);
    source.chord(ms(5), K::KEY_Z);
    pump(&mut input);
    assert_eq!(
        drain(&mut live, 0, 256),
        [note(240, 60, 100, true), note(240, 60, 0, false)]
    );
}

#[test]
fn ctrl_released_before_reopen_allows_octave_adjustment_and_first_note() {
    // The first reader observed Left Ctrl, but the next reader has not.
    let (mut input, mut live, source) = prepare(8);
    toggle(&mut input, ms(1), M::CTRL);
    assert_eq!(input.mode(), Mode::Studio);

    input.handle(shell_key(K::KEY_LEFTCTRL, M::CTRL, KeyAction::Press), ms(2));
    // The release races the Ctrl+T toggle. Source::open discards events
    // from before the new reader opened, so only the shell delivers it.
    source.key(ms(3), K::KEY_LEFTCTRL, 0);
    assert_eq!(toggle(&mut input, ms(3), M::CTRL).failure, None);
    assert_eq!(source.0.borrow().opens, 2);
    input.handle(
        shell_key(K::KEY_LEFTCTRL, M::NONE, KeyAction::Release),
        ms(3),
    );
    source.chord(ms(4), K::KEY_EQUAL);
    source.chord(ms(5), K::KEY_Z);
    pump(&mut input);
    assert_eq!(
        drain(&mut live, 0, 256),
        [note(240, 72, 100, true), note(240, 72, 0, false)]
    );
}
