//! The XynOS shell's core: what the mixer shows and does, with no toolkit in it. It began as the part both
//! prototypes of the D06 toolkit spike shared (`spikes/shell-toolkit/SPIKE.md`); Iced draws it now.
//!
//! [`desk`] links to the control service (or holds a session of its own, with an engine that accepts every command
//! and plays nothing, for the demo and the tests), and the mixer's
//! state as the session reports it ([`mixer`]). [`paint`] turns that state into a list of plain shapes, from the
//! mockup's measures, the design's tokens and its rendered sprites, and says what a pointer is on. The shell
//! draws that list and sends its changes through the mixer.
//! [`hint`] says what the pointer is over for the hint line, with the shortcut from the keymap ([`keys`]).

pub mod channel;
pub mod chrome;
pub mod desk;
pub mod hint;
pub mod keys;
pub mod library;
pub mod mixer;
pub mod paint;
pub mod playlist;
pub mod rack;
pub mod roll;
pub mod system;
pub mod windows;
