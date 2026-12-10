//! [`Adapter`] implements `xyn_control::EngineControl` over any [`Backend`].
//!
//! Every edit, transaction and project restore takes the same path:
//!
//! 1. Validate: compute the target [`Mirror`] from the current one, or from the snapshot. Any
//!    refusal happens here, before the engine is touched.
//! 2. Reconcile: send the engine only the differences between what it holds and the target,
//!    one confirmed request at a time, updating the record of what it holds after each.
//! 3. If the engine refuses a request part-way, reconcile back to the state before the edit,
//!    so an error leaves the engine unchanged (the `EngineControl` contract).
//!
//! A timeout, a stuck audio device or a lost engine is different: the request may still apply
//! later, so the adapter can no longer say what the old engine holds. It replaces the engine with
//! a fresh one and rebuilds what the old one was last confirmed to hold, stopped where it was
//! (a stop that was stuck then succeeds). Only if that fails too does it refuse every edit and
//! transport call until a project restore (open, undo, redo, snapshot) restarts the engine and
//! rebuilds it. That is the crash boundary of ADR 004 for this slice.

use std::{collections::BTreeMap, path::PathBuf};

use serde_json::Value;
use xyn_control::EngineControl;
use xyn_protocol::{
    Command, Error, ErrorCode, Tempo, TransportCommand, TransportMode, TransportState,
};

use crate::{
    backend::{Backend, BackendError, ClipLoad, MASTER_OUTPUT},
    source::Sources,
    state::{Context, Mirror, TrackKind, TrackState, error, unsupported},
};

/// What the engine holds now, plus the engine's own clip order per track (it removes clips by
/// index, so the adapter must know each clip's position).
#[derive(Debug, Clone)]
struct Live {
    mirror: Mirror,
    order: BTreeMap<String, Vec<String>>,
}

impl Live {
    fn fresh() -> Self {
        Self {
            mirror: Mirror::fresh(),
            order: BTreeMap::new(),
        }
    }
}

/// The engine adapter. Called only on the session's control thread.
#[derive(Debug)]
pub struct Adapter<B> {
    backend: B,
    asset_root: PathBuf,
    live: Live,
    transport: TransportState,
    /// Why the engine state became unknown, if it did.
    failed: Option<String>,
    /// Source files already hashed and parsed (`crate::source`).
    sources: Sources,
}

fn engine_error(err: &BackendError) -> Error {
    let code = match err {
        BackendError::Rejected(_) => ErrorCode::LoadFailed,
        BackendError::Timeout(_) | BackendError::Stalled { .. } => ErrorCode::RtBusy,
        BackendError::Disconnected => ErrorCode::IoError,
    };
    error(code, format!("Maolan: {err}"))
}

/// The request failed, but a fresh engine took over with the project as it was before it.
fn recovered_error(err: &BackendError) -> Error {
    let mut error = engine_error(err);
    error
        .message
        .push_str("; a fresh engine took over with the project as it was, stopped");
    error
}

impl<B: Backend> Adapter<B> {
    /// Wrap a backend whose engine is fresh: no tracks, master at 0 dB. `asset_root` is the
    /// project store root that registered asset paths are relative to.
    pub fn new(backend: B, asset_root: impl Into<PathBuf>) -> Self {
        Self {
            backend,
            asset_root: asset_root.into(),
            live: Live::fresh(),
            transport: TransportState::default(),
            failed: None,
            sources: Sources::default(),
        }
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Why the adapter is refusing work, if the engine state became unknown.
    pub fn failure(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    fn ready(&self) -> Result<(), Error> {
        match &self.failed {
            None => Ok(()),
            Some(why) => Err(error(
                ErrorCode::IoError,
                format!(
                    "the Maolan engine stopped answering ({why}); reopen the project to restart it"
                ),
            )),
        }
    }

    fn fail(&mut self, err: &BackendError) -> Error {
        tracing::error!(%err, "engine state unknown; refusing work until a restore");
        self.failed = Some(err.to_string());
        engine_error(err)
    }

    /// Validate edits and compute the state the engine should reach. O(commands × lookups).
    fn plan(&self, commands: &[Command]) -> Result<Mirror, (usize, Error)> {
        let cx = Context {
            asset_root: &self.asset_root,
            sample_rate: self.backend.device().sample_rate_hz,
            sources: &self.sources,
        };
        let mut target = self.live.mirror.clone();
        for (index, command) in commands.iter().enumerate() {
            target.apply(command, &cx).map_err(|err| (index, err))?;
        }
        Ok(target)
    }

    /// Move the engine to `target`; on a refusal, move it back. O(tracks + clips) requests in
    /// the worst case, each one confirmed before the next.
    fn move_to(&mut self, target: &Mirror) -> Result<(), Error> {
        let before = self.live.mirror.clone();
        match self.reconcile(target) {
            Ok(()) => Ok(()),
            Err(err) if err.leaves_state_unknown() => {
                self.recover(&err, &before)?;
                Err(recovered_error(&err))
            }
            Err(err) => match self.reconcile(&before) {
                Ok(()) => Err(engine_error(&err)),
                Err(again) => {
                    self.fail(&again);
                    Err(engine_error(&err))
                }
            },
        }
    }

    /// Send only the differences. `self.live` records each request as soon as it is confirmed,
    /// so a failure part-way leaves an exact record to roll back from.
    fn reconcile(&mut self, target: &Mirror) -> Result<(), BackendError> {
        let live_audio: Vec<String> = self
            .live
            .mirror
            .tracks
            .iter()
            .filter(|(_, track)| track.kind == TrackKind::Audio)
            .map(|(id, _)| id.clone())
            .collect();

        // Tracks that go, with their clips.
        for id in &live_audio {
            if target.tracks.get(id).map(|track| track.kind) != Some(TrackKind::Audio) {
                self.backend
                    .remove_track(&self.live.mirror.engine_name(id))?;
                self.live.mirror.tracks.remove(id);
                self.live
                    .mirror
                    .clips
                    .retain(|_, clip| &clip.track_id != id);
                self.live.order.remove(id);
            }
        }
        // Only now: the target's master can carry the ID of an audio track that just went
        // (an older project's track, kept by the mixer migration, and a new project's master).
        self.adopt_master(target);

        // Clips that go or change, last index first so earlier indices stay valid.
        let tracks: Vec<String> = self.live.order.keys().cloned().collect();
        for track in tracks {
            let name = self.live.mirror.engine_name(&track);
            let mut index = self.live.order[&track].len();
            while index > 0 {
                index -= 1;
                let id = self.live.order[&track][index].clone();
                if !self.clip_matches(&id, target) {
                    self.backend.remove_clip(&name, index)?;
                    self.live
                        .order
                        .get_mut(&track)
                        .expect("track order")
                        .remove(index);
                    self.live.mirror.clips.remove(&id);
                }
            }
        }

        // Tracks that come, then field changes on every track (new ones start at defaults).
        for (id, wanted) in &target.tracks {
            if wanted.kind == TrackKind::Audio && !self.live.mirror.tracks.contains_key(id) {
                let name = self.live.mirror.engine_name(id);
                self.backend.add_track(&name)?;
                self.live
                    .mirror
                    .tracks
                    .insert(id.clone(), TrackState::new(TrackKind::Audio));
                self.live.order.insert(id.clone(), Vec::new());
                if let Err(err) = self.backend.route_to_output(&name) {
                    // An unrouted track is unusable; take it out again before reporting.
                    if !err.leaves_state_unknown() {
                        self.backend.remove_track(&name)?;
                        self.live.mirror.tracks.remove(id);
                        self.live.order.remove(id);
                    }
                    return Err(err);
                }
            }
            self.set_fields(id, wanted)?;
        }

        // Clips that come, appended in the engine's order.
        for id in target.clips.keys() {
            if !self.live.mirror.clips.contains_key(id) {
                let clip = target.clips[id].clone();
                let load = target.clip_load(id);
                let name = self.live.mirror.engine_name(&clip.track_id);
                self.backend.add_clip(&name, &load)?;
                self.live
                    .order
                    .get_mut(&clip.track_id)
                    .expect("clip on a live audio track")
                    .push(id.clone());
                self.live.mirror.clips.insert(id.clone(), clip);
            }
        }

        // No engine state: assets are only paths until a clip uses them, and the tempo map only
        // converts ticks to samples for seeking.
        self.live.mirror.assets = target.assets.clone();
        self.live.mirror.tempo_map = target.tempo_map.clone();
        debug_assert_eq!(&self.live.mirror, target);
        Ok(())
    }

    /// The master is the engine's hardware output, which always exists. Carry its live state
    /// over to the target's master ID (they differ only between projects).
    fn adopt_master(&mut self, target: &Mirror) {
        let Some((target_id, _)) = target.master() else {
            return;
        };
        let live = match self.live.mirror.master() {
            Some((id, _)) if id == target_id => return,
            Some((id, _)) => {
                let id = id.clone();
                self.live.mirror.tracks.remove(&id).expect("live master")
            }
            None => TrackState::new(TrackKind::Master),
        };
        self.live.mirror.tracks.insert(target_id.clone(), live);
    }

    fn clip_matches(&self, id: &str, target: &Mirror) -> bool {
        match (self.live.mirror.clips.get(id), target.clips.get(id)) {
            (Some(live), Some(wanted)) => {
                live == wanted && self.live.mirror.clip_load(id) == target.clip_load(id)
            }
            _ => false,
        }
    }

    /// Level, mute and arm. Mute and arm are toggles in Maolan, so the adapter holds their state
    /// and only toggles on a real change (idempotent `track.set`).
    fn set_fields(&mut self, id: &str, wanted: &TrackState) -> Result<(), BackendError> {
        let name = self.live.mirror.engine_name(id);
        debug_assert!(wanted.kind != TrackKind::Master || name == MASTER_OUTPUT);
        let live = self.live.mirror.tracks[id].clone();
        if live.gain_db != wanted.gain_db {
            self.backend.set_level(&name, wanted.gain_db)?;
            self.live_track(id).gain_db = wanted.gain_db;
        }
        if live.muted != wanted.muted {
            self.backend.toggle_mute(&name)?;
            self.live_track(id).muted = wanted.muted;
        }
        if live.armed != wanted.armed {
            self.backend.toggle_arm(&name)?;
            self.live_track(id).armed = wanted.armed;
        }
        Ok(())
    }

    fn live_track(&mut self, id: &str) -> &mut TrackState {
        self.live.mirror.tracks.get_mut(id).expect("live track")
    }

    /// The engine stopped answering: its audio device stopped taking audio, a request timed
    /// out, or the engine task is gone. Start a fresh engine and rebuild `held`, what the old
    /// one was last confirmed to hold, stopped where the old transport said it was if it said,
    /// else at the last known position. If that fails too, refuse work until a restore.
    /// O(tracks + clips) requests.
    fn recover(&mut self, err: &BackendError, held: &Mirror) -> Result<(), Error> {
        tracing::warn!(%err, "the engine stopped answering; starting a fresh one");
        let sample = match err {
            BackendError::Stalled { sample } => Some(*sample),
            _ => None,
        };
        match self.rebuild(held, sample) {
            Ok(()) => {
                tracing::info!("a fresh engine holds the project");
                Ok(())
            }
            Err(again) => Err(self.fail(&again)),
        }
    }

    fn rebuild(&mut self, held: &Mirror, sample: Option<u64>) -> Result<(), BackendError> {
        self.backend.restart()?;
        self.live = Live::fresh();
        self.transport.mode = TransportMode::Stopped;
        self.reconcile(held)?;
        if self.transport.bpm != Tempo::default() {
            self.backend.set_tempo(f64::from(self.transport.bpm))?;
        }
        // The engine's cursor goes back to the stalled sample itself; the API reports the
        // whole tick at or before it, as a normal stop does.
        let rate = self.sample_rate();
        let tempo_map = &self.live.mirror.tempo_map;
        let (seek, tick) = match sample {
            Some(sample) => (sample, tempo_map.sample_to_tick(sample, rate).unwrap_or(0)),
            None => {
                let tick = self.transport.position_ticks;
                (tempo_map.tick_to_sample(tick, rate).unwrap_or(0), tick)
            }
        };
        if seek > 0 {
            self.backend.seek(seek)?;
        }
        self.transport.position_ticks = if seek > 0 { tick } else { 0 };
        Ok(())
    }

    /// Start over on a fresh engine after the state became unknown.
    fn restart(&mut self) -> Result<(), Error> {
        self.backend.restart().map_err(|err| self.fail(&err))?;
        self.live = Live::fresh();
        self.transport.mode = TransportMode::Stopped;
        self.transport.position_ticks = 0;
        self.failed = None;
        tracing::info!("engine restarted");
        Ok(())
    }

    fn sample_rate(&self) -> u32 {
        self.backend.device().sample_rate_hz
    }
}

impl<B: Backend> EngineControl for Adapter<B> {
    fn apply(&mut self, command: &Command) -> Result<(), Error> {
        self.ready()?;
        let target = self
            .plan(std::slice::from_ref(command))
            .map_err(|(_, err)| err)?;
        self.move_to(&target)
    }

    fn apply_transaction(&mut self, commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        self.ready().map_err(|err| (None, err))?;
        let target = self
            .plan(commands)
            .map_err(|(index, err)| (Some(index), err))?;
        self.move_to(&target).map_err(|err| (None, err))
    }

    fn transport(&mut self, command: TransportCommand) -> Result<TransportState, Error> {
        self.ready()?;
        let rate = self.sample_rate();
        let mut next = self.transport;
        let result = match command {
            TransportCommand::Play => self.backend.play().map(|()| {
                next.mode = TransportMode::Playing;
            }),
            TransportCommand::Stop => self.backend.stop().map(|sample| {
                next.mode = TransportMode::Stopped;
                if let Some(tick) = self.live.mirror.tempo_map.sample_to_tick(sample, rate) {
                    next.position_ticks = tick;
                }
            }),
            // Takes are not imported into the project yet (wiring plan, prompt 45), and capture
            // alignment is unproven (spike finding F1). Recording would lose the take.
            TransportCommand::Record => return Err(unsupported("recording")),
            TransportCommand::Seek(tick) => {
                let sample = self
                    .live
                    .mirror
                    .tempo_map
                    .tick_to_sample(tick, rate)
                    .ok_or_else(|| error(ErrorCode::InvalidArgument, "seek beyond the timeline"))?;
                self.backend
                    .seek(sample)
                    .map(|()| next.position_ticks = tick)
            }
            TransportCommand::SetTempo(bpm) => self
                .backend
                .set_tempo(f64::from(bpm))
                .map(|()| next.bpm = bpm),
        };
        match result {
            Ok(()) => {
                self.transport = next;
                Ok(next)
            }
            Err(err) if err.leaves_state_unknown() => {
                let held = self.live.mirror.clone();
                self.recover(&err, &held)?;
                // The fresh engine is stopped, which is what a stop asked for.
                if command == TransportCommand::Stop {
                    Ok(self.transport)
                } else {
                    Err(recovered_error(&err))
                }
            }
            Err(err) => Err(engine_error(&err)),
        }
    }

    fn restore_project(&mut self, snapshot: &Value) -> Result<(), Error> {
        let target = Mirror::from_snapshot(
            snapshot,
            &Context {
                asset_root: &self.asset_root,
                sample_rate: self.sample_rate(),
                sources: &self.sources,
            },
        )?;
        if self.failed.is_some() {
            self.restart()?;
        }
        self.move_to(&target)
    }

    fn session_sample_rate(&self) -> u32 {
        self.sample_rate()
    }
}

#[cfg(test)]
impl<B> Adapter<B> {
    pub(crate) fn live_mirror(&self) -> &Mirror {
        &self.live.mirror
    }
}

/// Clip loads in engine order per engine track name, for tests and diagnostics.
impl<B: Backend> Adapter<B> {
    pub fn clip_order(&self) -> BTreeMap<String, Vec<ClipLoad>> {
        self.live
            .order
            .iter()
            .map(|(track, clips)| {
                (
                    self.live.mirror.engine_name(track),
                    clips
                        .iter()
                        .map(|id| self.live.mirror.clip_load(id))
                        .collect(),
                )
            })
            .collect()
    }
}
