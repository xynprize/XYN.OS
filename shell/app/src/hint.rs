//! The hint line in Iced: the sunk display in the menu row that names what the pointer is over, its value and its
//! shortcut (`xyn_shell_core::hint`), and the pieces a part of the window uses to take part.
//!
//! - The frame (`xyn_shell_core::chrome`): each key or display it draws gives a place and an [`Over::Bar`](xyn_shell_core::hint::Over::Bar), and its
//!   presses canvas publishes the change as the pointer moves (`Framed` in `main.rs`).
//! - A canvas: keep the last [`Over`](xyn_shell_core::hint::Over) in the canvas's state, and when what is under the pointer changes publish
//!   `Message::Hover(new)`, or `Message::Unhover(old)` when it is on nothing any more (see `Strips` and
//!   `Playlist` in `main.rs`).
//! - A key: the shell turns every key press into a [`Chord`] ([`chord`]) and asks the keymap what it does, so a
//!   new action is a keymap target id handled in `Shell::act`, never a key written in code.

use iced::widget::{container, row, space, text};
use iced::{Background, Border, Element, Length, alignment, keyboard};
use xyn_shell_core::hint::Line;
use xyn_shell_core::keys::{Chord, Key};
use xyn_shell_core::paint::{Design, Face};

use crate::{Message, colour, face};

/// The hint line's least width, from the mockup (`design/preview/layout.html`, `#hint`).
pub const LEAST: f32 = 430.0;

/// The sunk display: the hint for what the pointer is over, or, over nothing, the session's last word (what it
/// refused, or what a control with no engine call did), as docs/design/08-tracks.md has the hint line say why.
pub fn line<'a>(hint: Option<Line>, status: String) -> Element<'a, Message> {
    let design = Design::get();
    let words: Element<'a, Message> = match hint {
        Some(Line {
            name,
            rest,
            shortcut,
        }) => {
            let mut said = row![
                text(name)
                    .font(face(Face::Label600))
                    .size(11)
                    .color(colour(design.text)),
                text(rest)
                    .font(face(Face::Ui400))
                    .size(11)
                    .color(colour(design.text_secondary)),
                space::horizontal(),
            ]
            .spacing(6)
            .align_y(alignment::Vertical::Center);
            if let Some(chord) = shortcut {
                said = said.push(
                    text(chord)
                        .font(face(Face::Mono600))
                        .size(11)
                        .color(colour(design.accent)),
                );
            }
            said.into()
        }
        None => text(status)
            .font(face(Face::Ui400))
            .size(11)
            .color(colour(design.text_muted))
            .into(),
    };
    container(words)
        .padding([0, 8])
        .height(Length::Fixed(18.0))
        .width(Length::Fixed(LEAST))
        .align_y(alignment::Vertical::Center)
        .clip(true)
        .style(move |_| container::Style {
            background: Some(Background::Color(colour(design.well))),
            border: Border {
                color: colour(design.border),
                width: 1.0,
                radius: 3.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A key press as the keymap writes chords. Keys the keymap has no name for give none, and so
/// does a press with Super (the logo key) held: the keymap has no Super chords, and Super+R must
/// not do what R does.
pub fn chord(key: &keyboard::Key, modifiers: keyboard::Modifiers) -> Option<Chord> {
    use keyboard::key::Named;
    if modifiers.logo() {
        return None;
    }
    let key = match key.as_ref() {
        keyboard::Key::Character(letter) => {
            let mut chars = letter.chars();
            let first = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Key::Char(first.to_ascii_uppercase())
        }
        keyboard::Key::Named(named) => match named {
            Named::Space => Key::Space,
            Named::Tab => Key::Tab,
            Named::Enter => Key::Enter,
            Named::Escape => Key::Escape,
            Named::Backspace => Key::Backspace,
            Named::Delete => Key::Delete,
            Named::Insert => Key::Insert,
            Named::Home => Key::Home,
            Named::End => Key::End,
            Named::PageUp => Key::PageUp,
            Named::PageDown => Key::PageDown,
            Named::ArrowUp => Key::Up,
            Named::ArrowDown => Key::Down,
            Named::ArrowLeft => Key::Left,
            Named::ArrowRight => Key::Right,
            Named::F1 => Key::F(1),
            Named::F2 => Key::F(2),
            Named::F3 => Key::F(3),
            Named::F4 => Key::F(4),
            Named::F5 => Key::F(5),
            Named::F6 => Key::F(6),
            Named::F7 => Key::F(7),
            Named::F8 => Key::F(8),
            Named::F9 => Key::F(9),
            Named::F10 => Key::F(10),
            Named::F11 => Key::F(11),
            Named::F12 => Key::F(12),
            _ => return None,
        },
        keyboard::Key::Unidentified => return None,
    };
    Some(Chord {
        key,
        ctrl: modifiers.control(),
        shift: modifiers.shift(),
        alt: modifiers.alt(),
    })
}

#[cfg(test)]
mod chord_tests {
    use iced::keyboard::{self, Modifiers};

    use super::chord;

    #[test]
    fn super_chords_do_nothing() {
        let r = keyboard::Key::Character("r".into());
        assert!(chord(&r, Modifiers::empty()).is_some());
        assert_eq!(chord(&r, Modifiers::LOGO), None);
    }
}
