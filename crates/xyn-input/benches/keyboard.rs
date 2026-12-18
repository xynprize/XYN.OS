use std::{cell::Cell, hint::black_box, num::NonZeroUsize};

use criterion::{BatchSize, BenchmarkId, Criterion, criterion_group, criterion_main};
use xyn_input::{
    Binding, Chord, Event, FramedNote, InputError, InputEvent, InputSource, KeyAction, KeyCode,
    KeyEvent, Keymap, Mode, Modifiers, PianoBinding, PianoInput, Preset, Resolution, Resolver,
    Target, load_keymap,
};

#[path = "../tests/support/keymap_catalog.rs"]
mod keymap_catalog;
use keymap_catalog::Catalog;

const SAMPLE_RATE: u32 = 48_000;
const NS_PER_FRAME: u64 = 1_000_000_000 / SAMPLE_RATE as u64;
const MAX_QUEUED: usize = 128;

fn key(chord: Chord, action: KeyAction) -> Event {
    Event::Key(KeyEvent {
        chord,
        action,
        text_owned: false,
    })
}

fn resolver(c: &mut Criterion) {
    let chord = Chord::new(KeyCode::KEY_F5, Modifiers::NONE);
    let target = Target::Action(0);
    let keymap = Keymap::new([Binding {
        mode: Mode::Studio,
        chord,
        target,
    }])
    .unwrap();
    let mut resolver = Resolver::new(keymap);
    let press = key(chord, KeyAction::Press);
    let release = key(chord, KeyAction::Release);
    assert_eq!(resolver.handle(press), Resolution::Consumed(target));
    assert_eq!(
        resolver.handle(release),
        Resolution::Consumed(Target::Suppress)
    );

    c.bench_function("resolver/studio-press-release", |b| {
        b.iter(|| {
            black_box(resolver.handle(black_box(press)));
            black_box(resolver.handle(black_box(release)));
        });
    });
}

struct FixtureSource<'a>(&'a Cell<Option<InputEvent>>);

impl InputSource for FixtureSource<'_> {
    fn open(&mut self) -> Result<(), InputError> {
        Ok(())
    }

    fn read(&mut self) -> Result<Option<InputEvent>, InputError> {
        Ok(self.0.take())
    }

    fn close(&mut self) {
        self.0.take();
    }
}

fn drain(c: &mut Criterion) {
    let mut group = c.benchmark_group("live-notes-drain-48000");
    for frames in [64, 1024] {
        for queued in [0, 8, MAX_QUEUED] {
            group.bench_function(BenchmarkId::new(format!("{frames}-frames"), queued), |b| {
                let toggle = Chord::new(KeyCode::KEY_F12, Modifiers::NONE);
                let note = Chord::new(KeyCode::KEY_Z, Modifiers::NONE);
                let keymap = Keymap::new([
                    Binding {
                        mode: Mode::Studio,
                        chord: toggle,
                        target: Target::TogglePiano,
                    },
                    Binding {
                        mode: Mode::Piano,
                        chord: note,
                        target: Target::Piano(PianoBinding::Note(0)),
                    },
                ])
                .unwrap();
                let pending = Cell::new(None);
                let (mut input, mut live) = PianoInput::new(
                    keymap,
                    FixtureSource(&pending),
                    NonZeroUsize::new(MAX_QUEUED).unwrap(),
                );
                input.handle(key(toggle, KeyAction::Press), 0);
                assert_eq!(input.mode(), Mode::Piano);

                let mut output = [FramedNote::default(); MAX_QUEUED];
                let mut next_start = 0;
                let mut enqueue = || {
                    let start = next_start;
                    next_start += 30_000_000;
                    for index in 0..queued {
                        // One note-on/off pair per frame fits 128 events in 64 frames.
                        let time_ns = start + (index / 2) as u64 * NS_PER_FRAME;
                        let value = i32::from(index.is_multiple_of(2));
                        pending.set(Some(InputEvent {
                            time_ns,
                            code: note.key.raw(),
                            value,
                        }));
                        assert!(input.poll(time_ns).unwrap());
                    }
                    start
                };
                let start = enqueue();
                assert_eq!(
                    live.drain_block(start, frames, SAMPLE_RATE, &mut output),
                    queued
                );
                for (index, event) in output[..queued].iter().enumerate() {
                    assert_eq!(event.frame, index / 2);
                    assert_eq!(event.note, 60);
                    assert_eq!(event.on, index.is_multiple_of(2));
                }

                // Refill this queue between timed drains. Each setup pairs with one drain.
                b.iter_batched(
                    &mut enqueue,
                    |start| {
                        black_box(live.drain_block(
                            black_box(start),
                            frames,
                            SAMPLE_RATE,
                            black_box(output.as_mut_slice()),
                        ))
                    },
                    BatchSize::PerIteration,
                );
            });
        }
    }
    group.finish();
}

fn presets(c: &mut Criterion) {
    let mut group = c.benchmark_group("keymap-load");
    for preset in [Preset::XynOs, Preset::FlStudio, Preset::ProTools] {
        let file = preset.file();
        group.bench_function(file.name, |b| {
            b.iter(|| black_box(load_keymap(black_box(file), None, &Catalog).unwrap()));
        });
    }
    group.finish();
}

criterion_group!(benches, resolver, drain, presets);
criterion_main!(benches);
