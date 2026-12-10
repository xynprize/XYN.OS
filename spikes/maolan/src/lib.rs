//! D04 engine spike: Maolan behind a Xyn-owned backend port.
//!
//! The spike tests whether `maolan-engine` can sit behind the Xyn Control API without the API,
//! model or any client depending on engine types (docs/02 ADR 008, contracts/control-api.md).
//! Layering, outermost first:
//!
//! - [`dispatch::ControlDispatcher`] turns `xyn_protocol::Request` envelopes into port calls and
//!   owns the project revision.
//! - [`port::EngineBackend`] is the engine-neutral port. SoundCraft/Transit and Tracktion spikes
//!   implement the same trait, so the scenario runner and fixtures are shared (D05/D05b).
//! - [`maolan::MaolanBackend`] is the only module that names `maolan_engine` types.
//!
//! Spike code: kept out of the main workspace and lockfile on purpose. Not a selected engine.

pub mod analysis;
pub mod dispatch;
pub mod evidence;
pub mod ids;
pub mod maolan;
pub mod port;
