use std::{
    cell::Cell,
    env,
    fs::File,
    io::{self, BufRead, BufReader, Write},
    num::NonZeroUsize,
};

use xyn_input::{
    Chord, Event, FramedNote, InputError, InputEvent, InputSource, KeyAction, KeyEvent, Keymap,
    ModeChanged, Modifiers, NAMED_KEYS, PianoInput, Resolution,
};

const FRAMES: usize = 64;
const SAMPLE_RATE: u32 = 48_000;

struct FixtureSource<'a>(&'a Cell<Option<Result<InputEvent, InputError>>>);

impl InputSource for FixtureSource<'_> {
    fn open(&mut self) -> Result<(), InputError> {
        Ok(())
    }

    fn read(&mut self) -> Result<Option<InputEvent>, InputError> {
        self.0.take().transpose()
    }

    fn close(&mut self) {
        self.0.take();
    }
}

enum Step {
    Shell(u64, Event),
    Source(u64, Result<InputEvent, InputError>),
    Block(u64),
}

fn parse_step(fields: &[&str]) -> Option<Step> {
    let &[kind, time, ref args @ ..] = fields else {
        return None;
    };
    let time_ns = time.parse().ok()?;
    let key = |name| {
        NAMED_KEYS
            .iter()
            .find_map(|&(label, code)| (label == name).then_some(code))
    };
    Some(match (kind, args) {
        ("shell", &[name, action, modifiers]) => {
            let action = match action {
                "0" => KeyAction::Release,
                "1" => KeyAction::Press,
                "2" => KeyAction::Repeat,
                _ => return None,
            };
            let modifiers = match modifiers {
                "none" => Modifiers::NONE,
                "ctrl" => Modifiers::CTRL,
                "ctrl+shift" => Modifiers::CTRL | Modifiers::SHIFT,
                _ => return None,
            };
            Step::Shell(
                time_ns,
                Event::Key(KeyEvent {
                    chord: Chord::new(key(name)?, modifiers),
                    action,
                    text_owned: false,
                }),
            )
        }
        ("raw", &[name, value]) => {
            let value = value.parse().ok()?;
            if !(0..=2).contains(&value) {
                return None;
            }
            Step::Source(
                time_ns,
                Ok(InputEvent {
                    time_ns,
                    code: key(name)?.raw(),
                    value,
                }),
            )
        }
        ("text", &[focused]) => Step::Shell(time_ns, Event::TextFocus(focused.parse().ok()?)),
        ("window", &[focused]) => Step::Shell(time_ns, Event::WindowFocus(focused.parse().ok()?)),
        ("disconnect", &[]) => Step::Source(time_ns, Err(InputError::Disconnected)),
        ("block", &[]) => Step::Block(time_ns),
        _ => return None,
    })
}

fn print_mode(output: &mut impl Write, time_ns: u64, change: ModeChanged) -> io::Result<()> {
    writeln!(
        output,
        "{time_ns} ns: {:?} -> {:?} ({:?})",
        change.from, change.to, change.cause
    )
}

/// Process O(records + emitted notes) with fixed-size key and output buffers.
fn replay(reader: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let pending = Cell::new(None);
    let (mut input, mut live) = PianoInput::new(
        Keymap::defaults(),
        FixtureSource(&pending),
        NonZeroUsize::new(FRAMES).expect("nonzero ring capacity"),
    );
    let mut notes = [FramedNote::default(); FRAMES];
    for (index, line) in reader.lines().enumerate() {
        let line = line?;
        let fields: Vec<_> = line
            .split('#')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        if fields.is_empty() {
            continue;
        }
        let step = parse_step(&fields).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid fixture record on line {}", index + 1),
            )
        })?;
        match step {
            Step::Shell(time, event) => {
                let update = input.handle(event, time);
                if let Resolution::ModeChanged(change) = update.resolution {
                    print_mode(&mut output, time, change)?;
                }
                if let Some(failure) = update.failure {
                    print_mode(&mut output, time, failure.change)?;
                }
            }
            Step::Source(time, event) => {
                pending.set(Some(event));
                let result = input.poll(time);
                pending.take();
                if let Err(failure) = result {
                    print_mode(&mut output, time, failure.change)?;
                }
            }
            Step::Block(start) => loop {
                let count = live.drain_block(start, FRAMES, SAMPLE_RATE, &mut notes);
                for note in &notes[..count] {
                    let state = if note.on { "on" } else { "off" };
                    writeln!(
                        output,
                        "{start} ns frame {}: note {} {state} velocity {}",
                        note.frame, note.note, note.velocity
                    )?;
                }
                if count < notes.len() {
                    break;
                }
            },
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let path = args
        .next()
        .filter(|_| args.next().is_none())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "usage: replay <fixture.events>",
            )
        })?;
    replay(BufReader::new(File::open(path)?), io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replays_focus_and_disconnect_with_framed_releases() {
        let fixture = include_bytes!("../tests/fixtures/replay.events");
        let mut output = Vec::new();
        replay(fixture.as_slice(), &mut output).unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "0 ns: Studio -> Piano (TogglePiano)\n\
             250000 ns: Piano -> Typing (TextFocus)\n\
             0 ns frame 6: note 60 on velocity 100\n\
             0 ns frame 12: note 60 off velocity 0\n\
             1333333 ns: Typing -> Piano (TextFocus)\n\
             1666667 ns: Piano -> Studio (DeviceDisconnected)\n\
             1700000 ns: Studio -> Off (WindowFocus)\n\
             1333333 ns frame 8: note 62 on velocity 100\n\
             1333333 ns frame 16: note 62 off velocity 0\n\
             2666667 ns: Off -> Studio (WindowFocus)\n"
        );
    }

    #[test]
    fn disconnect_releases_stay_in_their_block_when_the_output_buffer_fills() {
        let mut fixture = b"shell 0 KEY_T 1 ctrl\nraw 0 KEY_LEFTCTRL 0\n".to_vec();
        for _ in 0..31 {
            fixture.extend_from_slice(b"raw 125000 KEY_Z 1\nraw 125000 KEY_Z 0\n");
        }
        fixture.extend_from_slice(
            b"raw 187500 KEY_Z 1\nraw 187500 KEY_X 1\ndisconnect 250000\nblock 0\nblock 1333333\n",
        );
        let mut output = Vec::new();
        replay(fixture.as_slice(), &mut output).unwrap();
        let output = String::from_utf8(output).unwrap();
        let notes: Vec<_> = output
            .lines()
            .filter(|line| line.contains(" frame "))
            .collect();
        assert_eq!(notes.len(), 66);
        assert!(notes.iter().all(|line| line.starts_with("0 ns frame ")));
        assert_eq!(
            notes[64..],
            [
                "0 ns frame 12: note 60 off velocity 0",
                "0 ns frame 12: note 62 off velocity 0",
            ]
        );
    }

    #[test]
    fn reports_bad_fixture_lines_without_echoing_keys() {
        let input = b"# event fixture\nraw 0 KEY_Z 9\n";
        let error = replay(input.as_slice(), io::sink()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "invalid fixture record on line 2");
    }
}
