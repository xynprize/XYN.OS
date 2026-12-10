//! The hint line: what the pointer is over, named as FL Studio's hint bar names it, with its current value and the
//! shortcut that does the same thing (docs/design/03-components.md, "Top bar"; docs/design/01-principles.md).
//!
//! A control takes part in two steps:
//!
//! 1. It has a variant of [`Over`], small and copyable, that says which control the pointer is on (a strip's
//!    fader, a step of the rack), and an arm in [`describe`] that turns it into a [`Hint`] from the state as it is
//!    now. The hint is made afresh each time the window is drawn, so a value follows a drag or a change made
//!    elsewhere while the pointer rests.
//! 2. The part of the window that draws the control reports when the pointer comes onto it and leaves it (in the
//!    Iced shell: `Message::Hover(over)` and `Message::Unhover(over)`, or `hint::hinted` around a widget).
//!
//! The shortcut is never written in the hint: a hint names its action by the keymap's target id
//! ([`Hint::action`]), and the hint line asks the keymap ([`crate::keys::Keys`]) which chord does it. A control
//! with no action, or an action no chord is bound to, shows no shortcut. A value the session does not report is
//! not shown.

use crate::keys::Keys;
use crate::mixer::{Kind, Mixer, Strip, db_text};
use crate::paint::{Control, Hit};
use crate::playlist::{Arrangement, Spot, Transport};
use crate::rack::{self, Rack};
use crate::roll::{self, Roll, SNAPS, Sheet, Tool, pitch_name};
use crate::windows::Window;

/// Which control the pointer is on. Each part of the window adds its own variants.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Over {
    /// Something on the mixer's strips.
    Strip(Hit),
    /// Something in the playlist.
    Lane(Spot),
    /// A key or display of the top bars.
    Bar(Button),
    /// Something in the channel rack.
    Rack(rack::Spot),
    /// Something in the piano roll.
    Roll(roll::Spot),
    /// Something in a channel settings window.
    Channel(crate::channel::Hit),
    /// A control in the Settings window.
    Setting(Setting),
}

/// A control in the Settings window: what it is and what changing it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub name: &'static str,
    pub does: &'static str,
}

/// The top bars' keys and displays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Play,
    Stop,
    Record,
    Position,
    Tempo,
    AddTrack,
    RestartEngine,
    Undo,
    /// The keys that open, bring forward or close a window.
    Window(Window),
    /// The key that shows or hides the browser.
    Browser,
    /// A window's title bar: dragged, it moves the window.
    Title(Window),
    /// A window's fill button.
    Fill(Window),
    /// A window's close button.
    Close(Window),
    /// A window's resize corner.
    Grip(Window),
    /// Opens the Settings window.
    Settings,
    /// The PAT and SONG keys.
    Pattern,
    Song,
    /// The pattern picker.
    Picker,
}

/// What the hint line says of a control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    /// What it is: "Kick volume", "Play".
    pub name: String,
    /// Its value now, as the session reports it: "-6.0 dB", "Muted". None when it has no value, or the session
    /// reports none.
    pub value: Option<String>,
    /// What a press on it does, when the name does not say: "right-click to solo".
    pub does: Option<String>,
    /// The keymap target id of the action it does, for its shortcut: `view:transport.toggle`.
    pub action: Option<&'static str>,
}

impl Hint {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: None,
            does: None,
            action: None,
        }
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn does(mut self, does: impl Into<String>) -> Self {
        self.does = Some(does.into());
        self
    }

    pub fn action(mut self, action: &'static str) -> Self {
        self.action = Some(action);
        self
    }
}

/// The hint line as it is drawn: the name in the bold face, then the value, then what a press does, and the
/// shortcut at the right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub rest: String,
    pub shortcut: Option<String>,
}

impl Line {
    pub fn of(hint: &Hint, keys: &Keys) -> Self {
        let rest = [hint.value.as_deref(), hint.does.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        Self {
            name: hint.name.clone(),
            rest,
            shortcut: hint.action.and_then(|action| keys.shortcut(action)),
        }
    }
}

/// What the hint line describes from: the state as the window draws it now.
#[derive(Debug, Clone, Copy)]
pub struct Now<'a> {
    pub mixer: &'a Mixer,
    pub arrangement: &'a Arrangement,
    pub transport: &'a Transport,
    /// Where the playhead is drawn, in ticks.
    pub playhead: f64,
    pub rack: &'a Rack,
    pub sheet: &'a Sheet,
    pub roll: &'a Roll,
    pub windows: &'a crate::windows::Windows,
    /// The channel settings window, when one is open.
    pub channel: Option<&'a crate::channel::Channel>,
}

/// Keymap target ids of the actions the shell's controls do.
pub mod action {
    pub const TRANSPORT_TOGGLE: &str = "view:transport.toggle";
    pub const UNDO: &str = "route:project.undo";
    pub const RECORD: &str = "route:transport.record";
    pub const ARRANGE: &str = "view:arrange";
    pub const CHANNEL_RACK: &str = "view:channel-rack";
    pub const PIANO_ROLL: &str = "view:piano-roll";
    pub const MIXER: &str = "view:mixer";
    pub const SCROLL_X: &str = "view:scroll.x";
    pub const SCROLL_Y: &str = "view:scroll.y";
    pub const ZOOM_X: &str = "view:zoom.x";
    pub const ZOOM_Y: &str = "view:zoom.y";
    /// The wheel on a knob or a fader, and with Ctrl for fine steps.
    pub const TURN: &str = "control:turn";
    pub const TURN_FINE: &str = "control:turn.fine";
    /// A knob or a fader back to its rest (0 dB).
    pub const RESET: &str = "control:reset";
    /// FL Studio's right-click on a mute light.
    pub const SOLO: &str = "control:solo";
    /// Right-click in the editors: a note, a step.
    pub const DELETE: &str = "edit:delete";
    pub const BROWSER: &str = "view:browser";
    /// FL Studio's F12.
    pub const CLOSE_ALL: &str = "view:close-all";
    /// Fills the workspace with the window in front, or puts it back.
    pub const FILL: &str = "view:window.fill";
    /// Puts every window back where the layout first has it.
    pub const RESET_WINDOWS: &str = "view:window.reset";
    pub const TOOL_DRAW: &str = "view:tool.draw";
    pub const TOOL_DELETE: &str = "view:tool.delete";
    /// Not in any preset yet: the XynOS lines bind them for the piano roll.
    pub const NOTE_DELETE: &str = "view:note.delete";
    pub const NOTE_UP: &str = "view:note.up";
    pub const NOTE_DOWN: &str = "view:note.down";
    /// Not in any preset yet: FL Studio opens its settings with F10.
    pub const SETTINGS: &str = "view:settings";
    /// Not in any preset yet: FL Studio's L switches between pattern and song.
    pub const PLAY_MODE: &str = "view:transport.mode";
    /// Not in any preset yet: the picker's next and previous pattern. On the wheel over the picker, a turn down is
    /// the next pattern and a turn up the one before.
    pub const PATTERN_NEXT: &str = "view:pattern.next";
    pub const PATTERN_PREVIOUS: &str = "view:pattern.previous";
}

fn kind(strip: &Strip) -> &'static str {
    match strip.look.kind {
        Kind::Master => "master",
        Kind::Bus => "bus",
        Kind::Instrument => "instrument track",
        Kind::Audio => "audio track",
        Kind::Return => "return",
    }
}

/// The hint for what the pointer is over, or None if there is nothing there any more (a strip removed elsewhere).
pub fn describe(over: Over, now: Now<'_>) -> Option<Hint> {
    let strips = now.mixer.strips();
    let mute = |index: usize| {
        let strip = strips.get(index)?;
        Some(
            Hint::named(format!("{} mute", strip.held.name))
                .value(if strip.held.muted { "Muted" } else { "Heard" })
                .does("click to mute or unmute, right-click to solo")
                .action(action::SOLO),
        )
    };
    let arm = |index: usize| {
        let strip = strips.get(index)?;
        Some(
            Hint::named(format!("{} record arm", strip.held.name))
                .value(if strip.held.armed { "Armed" } else { "Off" })
                .does("click to arm for recording"),
        )
    };
    let select = |index: usize| {
        let strip = strips.get(index)?;
        let hint = Hint::named(strip.held.name.clone()).value(kind(strip));
        Some(if index == now.mixer.selected() {
            hint.does("selected")
        } else {
            hint.does("click to select")
        })
    };
    let bar_of = |tick: u64| (tick as f64 / now.arrangement.bar_ticks()).floor() as u64 + 1;
    let counter = |ticks: f64| {
        Transport::counter(
            ticks,
            now.arrangement.beats_per_bar,
            now.arrangement.beat_ticks,
        )
    };
    match over {
        Over::Strip(hit) => match hit {
            Hit::Fader(index) => {
                let strip = strips.get(index)?;
                Some(
                    Hint::named(format!("{} volume", strip.held.name))
                        .value(format!("{} dB", db_text(strip.held.gain_db)))
                        .does("drag or turn the wheel, Ctrl for fine; right-click for 0 dB")
                        .action(action::TURN),
                )
            }
            Hit::Arm(index) => arm(index),
            Hit::Light(index) => mute(index),
            Hit::Select(index) => select(index),
            Hit::Add => Some(Hint::named("Add track").does("adds an audio track")),
            Hit::Unwired(index, control) => {
                let strip = strips.get(index)?;
                let name = match control {
                    Control::Pan => "pan",
                    Control::Separation => "stereo separation",
                    Control::Phase => "invert phase",
                    Control::Swap => "swap left and right",
                    Control::Effects => "effects",
                };
                Some(Hint::named(format!("{} {name}", strip.held.name)).does("no engine call yet"))
            }
        },
        Over::Lane(spot) => match spot {
            Spot::Seek(tick) => Some(
                Hint::named("Song position")
                    .value(counter(tick as f64))
                    .does("click to move the playhead here"),
            ),
            Spot::Light(index) => mute(index),
            Spot::Arm(index) => arm(index),
            Spot::Select(index) => select(index),
            Spot::Clip(index) => {
                let strip = strips.get(index)?;
                Some(Hint::named(format!("Clip on {}", strip.held.name)).does("click to select"))
            }
            Spot::Place(index, tick) => {
                let strip = strips.get(index)?;
                Some(
                    Hint::named(format!("{}, bar {}", strip.held.name, bar_of(tick)))
                        .does("click to place a pattern"),
                )
            }
            Spot::Add => Some(Hint::named("Add track").does("adds an audio track")),
        },
        Over::Bar(button) => Some(match button {
            // The keymap's toggle plays when stopped and stops when playing, so its chord is shown only on the
            // key whose press it would do now.
            Button::Play if now.transport.playing => Hint::named("Play").value("Playing"),
            Button::Play => Hint::named("Play")
                .value("Stopped")
                .action(action::TRANSPORT_TOGGLE),
            Button::Stop if now.transport.playing => Hint::named("Stop")
                .value("Playing")
                .action(action::TRANSPORT_TOGGLE),
            Button::Stop => Hint::named("Stop").value("Stopped"),
            Button::Record if now.transport.recording => Hint::named("Record")
                .value("Recording")
                .does("stop ends the take and places it on its track"),
            Button::Record => Hint::named("Record")
                .value("Off")
                .does("records the armed tracks; the first arm opens the audio input")
                .action(action::RECORD),
            Button::Position => Hint::named("Song position")
                .value(format!("bar.beat {}", counter(now.playhead)))
                .does("click the ruler to move it"),
            Button::Tempo => Hint::named("Tempo").value(format!("{:.3} BPM", now.transport.bpm)),
            Button::AddTrack => Hint::named("Add track").does("adds an audio track"),
            Button::RestartEngine => Hint::named("Restart engine")
                .does("restarts the audio engine service; the project is opened again"),
            Button::Settings => Hint::named("Settings")
                .does("audio device, MIDI inputs, folders, plug-ins and scaling")
                .action(action::SETTINGS),
            Button::Pattern => Hint::named("Pattern mode")
                .value(if now.mixer.play_mode().is_some() {
                    "On"
                } else {
                    "Off"
                })
                .does("loops the picked pattern on its instrument track")
                .action(action::PLAY_MODE),
            Button::Song => Hint::named("Song mode")
                .value(if now.mixer.play_mode().is_none() {
                    "On"
                } else {
                    "Off"
                })
                .does("plays the playlist")
                .action(action::PLAY_MODE),
            Button::Picker => {
                let value = now.mixer.brush().map_or_else(
                    || "No patterns".to_owned(),
                    |id| {
                        now.mixer.project()["patterns"][&id]["name"]
                            .as_str()
                            .unwrap_or(&id)
                            .to_owned()
                    },
                );
                Hint::named("Pattern")
                    .value(value)
                    .does("turn the wheel to pick; a press on an empty bar places it")
                    .action(action::PATTERN_NEXT)
            }
            Button::Undo => Hint::named("Undo")
                .does("takes back the last change")
                .action(action::UNDO),
            Button::Window(window) => Hint::named(window.name())
                .value(if !now.windows.is_open(window) {
                    "Closed"
                } else if now.windows.front() == Some(window) {
                    "In front"
                } else {
                    "Open"
                })
                .does("opens it, brings it forward, or closes it if in front")
                .action(window.action()),
            Button::Browser => Hint::named("Browser")
                .value(if now.windows.browser {
                    "Shown"
                } else {
                    "Hidden"
                })
                .does("shows or hides the browser")
                .action(action::BROWSER),
            Button::Title(window) => Hint::named(format!("{} window", window.name()))
                .does("drag to move it, double-click to fill the workspace")
                .action(window.action()),
            Button::Fill(window) => Hint::named(if now.windows.is_maximized(window) {
                "Restore"
            } else {
                "Fill the workspace"
            })
            .action(action::FILL),
            Button::Close(window) => Hint::named(format!("Close {}", window.name().to_lowercase()))
                .action(window.action()),
            Button::Grip(window) => Hint::named(format!("Resize {}", window.name().to_lowercase()))
                .does("drag the corner"),
        }),
        Over::Rack(spot) => rack_hint(spot, now, mute),
        Over::Roll(spot) => roll_hint(spot, now),
        Over::Channel(hit) => now.channel.map(|channel| channel.hint(hit)),
        Over::Setting(setting) => Some(Hint::named(setting.name).does(setting.does)),
    }
}

/// The name of a rack row: its track's, or its pattern's for a pattern on no track.
fn row_name(now: Now<'_>, line: usize) -> Option<String> {
    let row = now.rack.lines.get(line)?;
    match (row.strip, &row.pattern) {
        (Some(index), _) => Some(now.mixer.strips().get(index)?.held.name.clone()),
        (None, Some(pattern)) => Some(pattern.name.clone()),
        (None, None) => None,
    }
}

fn rack_hint(spot: rack::Spot, now: Now<'_>, mute: impl Fn(usize) -> Option<Hint>) -> Option<Hint> {
    let strips = now.mixer.strips();
    match spot {
        rack::Spot::Light(index) => mute(index),
        rack::Spot::Pan(index) => Some(
            Hint::named(format!("{} pan", strips.get(index)?.held.name)).does("no engine call yet"),
        ),
        rack::Spot::Level(index) => {
            let strip = strips.get(index)?;
            Some(
                Hint::named(format!("{} volume", strip.held.name))
                    .value(format!("{} dB", db_text(strip.held.gain_db)))
                    .does("drag or turn the wheel, Ctrl for fine; right-click for 0 dB")
                    .action(action::TURN),
            )
        }
        rack::Spot::Choose(line) => {
            let row = now.rack.lines.get(line)?;
            let value = row
                .pattern
                .as_ref()
                .map_or("no pattern yet".to_owned(), |pattern| pattern.name.clone());
            let does = if now.rack.focus == Some(line) {
                "click again to open the piano roll; right-click for channel settings"
            } else {
                "click to edit it in the piano roll; right-click for channel settings"
            };
            Some(
                Hint::named(row_name(now, line)?)
                    .value(value)
                    .does(does)
                    .action(action::PIANO_ROLL),
            )
        }
        rack::Spot::Step(line, step) => {
            let row = now.rack.lines.get(line)?;
            let steps = row.steps();
            let velocity = *steps.get(step)?;
            let value = if velocity == 0 {
                "Off".to_owned()
            } else {
                format!("On, velocity {velocity}")
            };
            let does = if row.pattern.is_none() {
                "click to make this track's pattern with this step lit"
            } else {
                "click to switch"
            };
            Some(
                Hint::named(format!(
                    "{} step {} of {}",
                    row_name(now, line)?,
                    step + 1,
                    steps.len()
                ))
                .value(value)
                .does(does),
            )
        }
        rack::Spot::Swing => Some(Hint::named("Swing").does("no engine call yet")),
        rack::Spot::Add => Some(Hint::named("Add track").does("adds an audio track")),
    }
}

/// A place in a pattern as bar.beat.step, counted from 1, in 4/4 sixteenths of the opening meter's bar.
fn place(tick: u32, bar: u32) -> String {
    let beat = xyn_protocol::TICKS_PER_BEAT;
    let step = beat / 4;
    format!(
        "{}.{}.{}",
        tick / bar + 1,
        (tick % bar) / beat + 1,
        (tick % beat) / step + 1
    )
}

fn roll_hint(spot: roll::Spot, now: Now<'_>) -> Option<Hint> {
    let notes = now
        .sheet
        .pattern
        .as_ref()
        .map_or(&[][..], |p| p.notes.as_slice());
    match spot {
        roll::Spot::Tool(tool) => {
            let (name, target) = match tool {
                Tool::Draw => ("Draw tool", action::TOOL_DRAW),
                Tool::Delete => ("Delete tool", action::TOOL_DELETE),
            };
            Some(
                Hint::named(name)
                    .value(if now.roll.tool == tool { "On" } else { "Off" })
                    .action(target),
            )
        }
        roll::Spot::Snap => Some(
            Hint::named("Snap")
                .value(SNAPS[now.roll.snap].0)
                .does("click for the next"),
        ),
        roll::Spot::Note(index, edge) => {
            let note = notes.get(index)?;
            let hint = Hint::named(format!("{} note", pitch_name(note.pitch))).value(format!(
                "at {}, {} ticks, velocity {}",
                place(note.start, now.sheet.bar),
                note.length,
                note.velocity
            ));
            Some(match (now.roll.tool, edge) {
                (Tool::Delete, _) => hint.does("click to delete").action(action::NOTE_DELETE),
                (Tool::Draw, true) => hint.does("drag to resize"),
                (Tool::Draw, false) => hint
                    .does("drag to move, right-click to delete")
                    .action(action::NOTE_DELETE),
            })
        }
        roll::Spot::Grid(tick, pitch) => {
            let hint = Hint::named(format!(
                "{} at {}",
                pitch_name(pitch),
                place(tick, now.sheet.bar)
            ));
            Some(match now.roll.tool {
                Tool::Draw if now.sheet.pattern.is_none() => {
                    hint.does("click to make the pattern with this note")
                }
                Tool::Draw => hint.does("click to add a note"),
                Tool::Delete => hint,
            })
        }
        roll::Spot::Velocity(index, velocity) => {
            let note = notes.get(index)?;
            Some(
                Hint::named(format!("{} note velocity", pitch_name(note.pitch)))
                    .value(note.velocity.to_string())
                    .does(format!("click to set {velocity}")),
            )
        }
    }
}

#[cfg(test)]
mod rack_and_roll {
    use super::*;

    #[test]
    fn a_step_says_whose_it_is_and_whether_it_is_lit() {
        let mixer = Mixer::demo_without_clips();
        let arrangement = Arrangement::of(&mixer);
        let transport = Transport::of(mixer.project());
        let rack = Rack::of(&mixer, None);
        let sheet = Sheet::of(&mixer, &rack);
        let roll = Roll::default();
        let now = Now {
            mixer: &mixer,
            arrangement: &arrangement,
            transport: &transport,
            playhead: 0.0,
            rack: &rack,
            sheet: &sheet,
            roll: &roll,
            windows: &crate::windows::Windows::new(),
            channel: None,
        };
        let step = describe(Over::Rack(rack::Spot::Step(0, 4)), now).unwrap();
        assert_eq!(step.name, "Kick step 5 of 16");
        assert_eq!(step.value.as_deref(), Some("Off"));
        let pane = describe(Over::Bar(Button::Window(Window::PianoRoll)), now).unwrap();
        assert_eq!(pane.action, Some(action::PIANO_ROLL));
        assert_eq!(pane.value.as_deref(), Some("Closed"));
        let grid = describe(Over::Roll(roll::Spot::Grid(3840 + 960, 60)), now).unwrap();
        assert_eq!(grid.name, "C4 at 2.2.1");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Keys;

    fn with<T>(act: impl FnOnce(Now<'_>) -> T) -> T {
        let mixer = Mixer::demo_without_clips();
        let arrangement = Arrangement::of(&mixer);
        let transport = Transport::of(mixer.project());
        let rack = Rack::of(&mixer, None);
        let sheet = Sheet::of(&mixer, &rack);
        let roll = Roll::default();
        act(Now {
            mixer: &mixer,
            arrangement: &arrangement,
            transport: &transport,
            playhead: 0.0,
            rack: &rack,
            sheet: &sheet,
            roll: &roll,
            windows: &crate::windows::Windows::new(),
            channel: None,
        })
    }

    #[test]
    fn a_fader_says_whose_it_is_and_its_level_now() {
        with(|now| {
            let strip = &now.mixer.strips()[2];
            let hint = describe(Over::Strip(Hit::Fader(2)), now).unwrap();
            assert_eq!(hint.name, format!("{} volume", strip.held.name));
            assert_eq!(
                hint.value,
                Some(format!("{} dB", db_text(strip.held.gain_db)))
            );
            assert_eq!(hint.action, Some(action::TURN));
            assert_eq!(
                Line::of(&hint, &Keys::xynos()).shortcut.as_deref(),
                Some("Wheel")
            );
        });
    }

    #[test]
    fn the_shortcut_comes_from_the_keymap_and_follows_it() {
        with(|now| {
            let play = describe(Over::Bar(Button::Play), now).unwrap();
            let line = Line::of(&play, &Keys::xynos());
            assert_eq!(line.name, "Play");
            assert_eq!(line.rest, "Stopped");
            assert_eq!(line.shortcut.as_deref(), Some("Space"));
            // Rebound, the hint line says the new chord; unbound, it says none.
            let moved = Keys::from_bindings([("Enter", action::TRANSPORT_TOGGLE)]).unwrap();
            assert_eq!(Line::of(&play, &moved).shortcut.as_deref(), Some("Enter"));
            assert_eq!(Line::of(&play, &Keys::default()).shortcut, None);
            // Stopped, the toggle would play: its chord is not shown on Stop.
            let stop = describe(Over::Bar(Button::Stop), now).unwrap();
            assert_eq!(Line::of(&stop, &Keys::xynos()).shortcut, None);
            let playing = Transport {
                playing: true,
                ..*now.transport
            };
            let now_playing = Now {
                transport: &playing,
                ..now
            };
            let stop = describe(Over::Bar(Button::Stop), now_playing).unwrap();
            assert_eq!(
                Line::of(&stop, &Keys::xynos()).shortcut.as_deref(),
                Some("Space")
            );
            let play = describe(Over::Bar(Button::Play), now_playing).unwrap();
            assert_eq!(Line::of(&play, &Keys::xynos()).shortcut, None);
            let undo = describe(Over::Bar(Button::Undo), now).unwrap();
            assert_eq!(
                Line::of(&undo, &Keys::xynos()).shortcut.as_deref(),
                Some("Ctrl+Z")
            );
        });
    }

    #[test]
    fn record_shows_its_key_until_it_records() {
        with(|now| {
            let record = describe(Over::Bar(Button::Record), now).unwrap();
            let line = Line::of(&record, &Keys::xynos());
            assert_eq!(line.name, "Record");
            assert!(line.rest.starts_with("Off"), "{}", line.rest);
            assert_eq!(line.shortcut.as_deref(), Some("R"));
            let recording = Transport {
                playing: true,
                recording: true,
                ..*now.transport
            };
            let now = Now {
                transport: &recording,
                ..now
            };
            let record = describe(Over::Bar(Button::Record), now).unwrap();
            assert_eq!(record.value.as_deref(), Some("Recording"));
            assert_eq!(Line::of(&record, &Keys::xynos()).shortcut, None);
        });
    }

    #[test]
    fn a_control_with_no_engine_call_shows_no_value() {
        with(|now| {
            let hint = describe(Over::Strip(Hit::Unwired(2, Control::Pan)), now).unwrap();
            assert_eq!(
                hint.value, None,
                "pan is not reported, so no number is shown"
            );
            assert_eq!(hint.does.as_deref(), Some("no engine call yet"));
        });
    }

    #[test]
    fn a_strip_that_is_gone_has_no_hint() {
        with(|now| {
            assert_eq!(describe(Over::Strip(Hit::Fader(999)), now), None);
            assert_eq!(describe(Over::Lane(Spot::Light(999)), now), None);
        });
    }

    #[test]
    fn the_ruler_and_rows_say_where_a_press_lands() {
        with(|now| {
            let bar = now.arrangement.bar_ticks() as u64;
            let seek = describe(Over::Lane(Spot::Seek(2 * bar)), now).unwrap();
            assert_eq!(seek.value.as_deref(), Some("3.1"));
            let place = describe(Over::Lane(Spot::Place(2, 2 * bar)), now).unwrap();
            assert!(place.name.ends_with("bar 3"), "{}", place.name);
        });
    }
}
