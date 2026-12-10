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

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};

use serde_json::Value;
use sha2::{Digest, Sha256};
use xyn_control::{
    EngineControl, FinishedMidiTake, FinishedTake, PlacedPattern, ProjectContext, RecordedNote,
    WaveEncoding,
};
use xyn_protocol::{
    Command, Error, ErrorCode, PlayMode, Tempo, TransportCommand, TransportMode, TransportState,
};

use crate::{
    backend::{
        Backend, BackendError, ClipKind, ClipLoad, MASTER_OUTPUT, RecordedMidi, RecordedTake,
    },
    source::Sources,
    state::{
        Context, EngineMix, Mirror, TrackKind, TrackState, error, midi_clip, midi_path, unsupported,
    },
};

/// The only rate Maolan 0.4.29's plug-in host activates plug-ins at.
const SAMPLER_RATE: u32 = 48_000;

/// The engine clip ID of the pattern that pattern mode loops.
const PREVIEW_CLIP: &str = "pattern-mode";

/// The pattern `mode` plays, cut from `project` as a clip at tick 0 (the model's own rules,
/// through `placed_patterns`). `None` when song mode, or when the pattern is gone.
fn preview_of(mode: &PlayMode, project: &Value) -> Option<PlacedPattern> {
    let PlayMode::Pattern {
        pattern_id,
        track_id,
    } = mode
    else {
        return None;
    };
    let snapshot = serde_json::json!({
        "patterns": project.get("patterns").cloned().unwrap_or_else(|| serde_json::json!({})),
        "clips": {PREVIEW_CLIP: {"trackId": track_id, "patternId": pattern_id, "startTick": 0}},
    });
    xyn_control::placed_patterns(&snapshot).ok()?.pop()
}

/// The folder a bundle's asset paths are relative to, when the project is a bundle.
fn bundle_root_of(context: &ProjectContext) -> Option<PathBuf> {
    context.bundle.then(|| context.asset_root.clone()).flatten()
}

/// What the engine holds now, plus the engine's own clip order per track and clip kind (it
/// removes clips by index among the track's clips of one kind, so the adapter must know each
/// clip's position).
#[derive(Debug, Clone)]
struct Live {
    mirror: Mirror,
    /// Confirmed level and balance are independent operations, keyed by engine name.
    mix: BTreeMap<String, EngineMix>,
    /// Confirmed mute includes solo gating, whereas the mirror retains the user's mute.
    muted: BTreeSet<String>,
    order: BTreeMap<String, Vec<String>>,
    /// The exact file the engine opened, even during a partial project switch.
    audio_loads: BTreeMap<String, ClipLoad>,
    /// Tracks whose live input the engine plays through the strip now. Derived from the input
    /// monitor mode and the arm (`TrackState::hears_input`), but kept as the engine's own
    /// state, because the two fields change in separate requests.
    monitoring: BTreeSet<String>,
    midi_order: BTreeMap<String, Vec<String>>,
    /// Instrument tracks the open MIDI inputs are routed to: the armed ones, as an armed audio
    /// track hears its audio input.
    midi_routed: BTreeSet<String>,
    /// The loop range the engine holds, in samples.
    loop_samples: Option<(u64, u64)>,
}

impl Live {
    fn fresh() -> Self {
        Self {
            mirror: Mirror::fresh(),
            mix: BTreeMap::new(),
            muted: BTreeSet::new(),
            order: BTreeMap::new(),
            audio_loads: BTreeMap::new(),
            monitoring: BTreeSet::new(),
            midi_order: BTreeMap::new(),
            midi_routed: BTreeSet::new(),
            loop_samples: None,
        }
    }

    fn forget_track(&mut self, id: &str) {
        let name = self.mirror.engine_name(id);
        self.mix.remove(&name);
        self.muted.remove(&name);
        self.mirror.tracks.remove(id);
        self.mirror.clips.retain(|_, clip| clip.track_id != id);
        self.mirror.midi_clips.retain(|_, clip| clip.track_id != id);
        if let Some(clips) = self.order.remove(id) {
            for clip in clips {
                self.audio_loads.remove(&clip);
            }
        }
        self.midi_order.remove(id);
        self.monitoring.remove(id);
        self.midi_routed.remove(id);
    }
}

/// Edits whose engine effect depends on the model's own rules (what a pattern clip plays, a
/// cloned track's contents, an instrument's sound): the adapter takes the project after them.
fn needs_project(command: &Command) -> bool {
    matches!(
        command,
        Command::PatternSetSteps(_)
            | Command::PatternSetNotes(_)
            | Command::PatternDuplicate(_)
            | Command::NoteAdd(_)
            | Command::NoteRemove(_)
            | Command::NoteMove(_)
            | Command::NoteResize(_)
            | Command::NoteSetVelocity(_)
            | Command::NoteQuantize(_)
            | Command::NoteTranspose(_)
            | Command::NoteDuplicate(_)
            | Command::ClipPlace(_)
            | Command::InstrumentSet(_)
            | Command::InstrumentSetSample(_)
            | Command::TrackClone(_)
    )
}

/// Where finished takes go, under the project store root. The daemon's startup salvage looks
/// here too (`contracts/control-api.md`, Recorded takes).
pub const TAKES_DIR: &str = "takes";

#[derive(Debug)]
struct WavAlias(PathBuf);

impl Drop for WavAlias {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        if let Some(parent) = self.0.parent() {
            let _ = std::fs::remove_dir(parent);
        }
    }
}

/// The engine adapter. Called only on the session's control thread.
#[derive(Debug)]
pub struct Adapter<B> {
    backend: B,
    asset_root: PathBuf,
    host_root: PathBuf,
    wav_dir: PathBuf,
    wav_links: BTreeMap<(PathBuf, String), WavAlias>,
    /// A stable private base. Maolan caches streams by filename even after a clip is removed.
    wav_cache: Option<tempfile::TempDir>,
    project_generation: u64,
    /// The open project bundle's folder, which its assets' paths are relative to; `None` for a
    /// plain project (`ProjectContext`).
    bundle_root: Option<PathBuf>,
    /// Where pattern clips are written as MIDI files for the engine to read.
    midi_dir: PathBuf,
    live: Live,
    /// What the project asks the engine to hold in song mode. In pattern mode the engine holds
    /// [`Adapter::shape`] of it instead.
    song: Mirror,
    play_mode: PlayMode,
    /// The pattern that pattern mode loops, from the last project the adapter saw.
    preview: Option<PlacedPattern>,
    transport: TransportState,
    /// Why the engine state became unknown, if it did.
    failed: Option<String>,
    /// Source files already hashed and parsed (`crate::source`).
    sources: Sources,
    /// Takes from the last recording, until the session collects them.
    finished: Vec<(u64, FinishedTake)>,
    /// MIDI takes from the last recording, until the session collects them.
    finished_midi: Vec<FinishedMidiTake>,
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
        let asset_root = asset_root.into();
        Self {
            backend,
            midi_dir: asset_root.join(".xyn-daemon").join("midi"),
            wav_dir: asset_root.clone(),
            wav_links: BTreeMap::new(),
            wav_cache: None,
            host_root: asset_root.clone(),
            asset_root,
            project_generation: 0,
            bundle_root: None,
            live: Live::fresh(),
            song: Mirror::fresh(),
            play_mode: PlayMode::Song,
            preview: None,
            transport: TransportState::default(),
            failed: None,
            sources: Sources::default(),
            finished: Vec::new(),
            finished_midi: Vec::new(),
        }
    }

    /// Write pattern clips' MIDI files here instead (the engine reads them by path).
    pub fn with_midi_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.midi_dir = dir.into();
        self
    }

    pub(crate) fn with_wav_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.wav_dir = dir.into();
        self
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
                    "the Maolan engine stopped answering ({why}); reopen the project or run engine.restart"
                ),
            )),
        }
    }

    fn fail(&mut self, err: &BackendError) -> Error {
        tracing::error!(%err, "engine state unknown; refusing work until a restore");
        self.failed = Some(err.to_string());
        engine_error(err)
    }

    fn context(&self) -> Context<'_> {
        Context {
            asset_root: &self.asset_root,
            bundle_root: self.bundle_root.as_deref(),
            sample_rate: self.backend.device().sample_rate_hz,
            sources: &self.sources,
        }
    }

    /// Validate edits and compute the state the engine should reach. O(commands × lookups).
    fn plan(&self, commands: &[Command]) -> Result<Mirror, (usize, Error)> {
        let cx = self.context();
        let mut target = self.song.clone();
        for (index, command) in commands.iter().enumerate() {
            target.apply(command, &cx).map_err(|err| (index, err))?;
        }
        Ok(target)
    }

    /// Maolan only loads a plug-in or its state between process cycles, and refuses while the
    /// transport plays. Refuse a sound change then, before anything moves. Maolan 0.4.29's
    /// plug-in host also activates every CLAP at 48 kHz whatever the device runs at, so the
    /// sampler would play at the wrong pitch on another rate: refuse it there too.
    fn check_sound_change(&self, target: &Mirror) -> Result<(), Error> {
        let rate = self.sample_rate();
        if rate != SAMPLER_RATE && target.tracks.values().any(|track| track.sampler.is_some()) {
            return Err(unsupported(&format!(
                "an instrument's sound on a {rate} Hz device (Maolan's plug-in host runs plug-ins at 48 kHz)"
            )));
        }
        if self.transport.mode != TransportMode::Playing {
            return Ok(());
        }
        let changes = target.tracks.iter().any(|(id, wanted)| {
            let live = self.live.mirror.tracks.get(id);
            wanted.sampler.is_some()
                && live
                    .is_none_or(|live| live.sampler != wanted.sampler || live.kind != wanted.kind)
                || live.is_some_and(|live| live.sampler.is_some() && live.sampler != wanted.sampler)
        });
        if changes {
            return Err(error(
                ErrorCode::RtBusy,
                "stop playback to change an instrument's sound (Maolan loads plug-ins only while stopped)",
            ));
        }
        Ok(())
    }

    /// Move the engine to `target`; on a refusal, move it back. O(tracks + clips) requests in
    /// the worst case, each one confirmed before the next.
    /// What the engine holds for `song` in the current play mode. Pattern mode keeps the
    /// tracks, levels and sounds, and replaces the playlist with the previewed pattern at tick 0
    /// on its instrument track, looped over the pattern. O(pattern events).
    fn shape(&self, song: &Mirror) -> Result<Mirror, Error> {
        let PlayMode::Pattern { track_id, .. } = &self.play_mode else {
            return Ok(song.clone());
        };
        let mut engine = song.clone();
        engine.clips.clear();
        engine.patterns.clear();
        engine.midi_clips.clear();
        engine.loop_ticks = None;
        let on_instrument = song
            .tracks
            .get(track_id)
            .is_some_and(|track| track.kind == TrackKind::Instrument);
        if let Some(preview) = self.preview.as_ref().filter(|_| on_instrument) {
            let clip = midi_clip(preview, &song.tempo_map, self.sample_rate())?;
            engine.loop_ticks = Some((0, preview.length_ticks));
            engine.patterns.insert(PREVIEW_CLIP.into(), preview.clone());
            engine.midi_clips.insert(PREVIEW_CLIP.into(), clip);
        }
        Ok(engine)
    }

    /// Move the engine to what `song` sounds like in the current play mode; on success it is
    /// the new song state.
    /// When the edit took the previewed instrument track away, falls back to song mode, as
    /// the session does; unchanged on failure.
    fn move_to(&mut self, song: &Mirror) -> Result<(), Error> {
        if self.transport.mode == TransportMode::Recording {
            // Maolan writes a take only at the stop, to its track: a track that goes first
            // takes its take with it.
            let recording_goes = self.live.mirror.tracks.iter().any(|(id, track)| {
                track.armed && !song.tracks.get(id).is_some_and(|wanted| wanted.armed)
            });
            if recording_goes {
                return Err(error(
                    ErrorCode::Busy,
                    "a track that is recording would be removed or disarmed, and its take lost; \
                     stop recording first",
                ));
            }
            // Opening the audio input replaces the engine, which holds the takes until the stop.
            if self.opens_input(song) {
                return Err(error(
                    ErrorCode::Busy,
                    "arming an audio track opens the audio input, which restarts the engine and \
                     would lose the takes being recorded; stop recording first",
                ));
            }
        }
        let before = self.play_mode.clone();
        if let PlayMode::Pattern { track_id, .. } = &self.play_mode
            && !song
                .tracks
                .get(track_id)
                .is_some_and(|track| track.kind == TrackKind::Instrument)
        {
            self.play_mode = PlayMode::Song;
        }
        let moved = self
            .shape(song)
            .and_then(|target| self.move_engine(&target));
        if let Err(err) = moved {
            self.play_mode = before;
            return Err(err);
        }
        self.song = song.clone();
        Ok(())
    }

    fn move_engine(&mut self, target: &Mirror) -> Result<(), Error> {
        self.prepare_wav_links(target)?;
        let before = self.live.mirror.clone();
        if let Err(err) = self.open_input_for(target) {
            self.recover(&err, &before)?;
            return Err(engine_error(&err));
        }
        match self.reconcile(target) {
            Ok(()) => {
                self.prune_midi();
                self.prune_wav_links();
                Ok(())
            }
            Err(err) if err.leaves_state_unknown() => {
                self.recover(&err, &before)?;
                Err(recovered_error(&err))
            }
            Err(err) => match self.reconcile(&before) {
                Ok(()) => {
                    self.prune_wav_links();
                    Err(engine_error(&err))
                }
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
        let live_tracks: Vec<(String, TrackKind)> = self
            .live
            .mirror
            .tracks
            .iter()
            .filter(|(_, track)| track.is_engine_track())
            .map(|(id, track)| (id.clone(), track.kind))
            .collect();

        // Tracks that go or change kind, with their clips and instrument.
        for (id, kind) in &live_tracks {
            if target.tracks.get(id).map(|track| track.kind) != Some(*kind) {
                self.backend
                    .remove_track(&self.live.mirror.engine_name(id))?;
                self.live.forget_track(id);
            }
        }
        // Only now: the target's master can carry the ID of an audio track that just went
        // (an older project's track, kept by the mixer migration, and a new project's master).
        self.adopt_master(target);

        // Clips that go or change, last index first so earlier indices stay valid.
        self.remove_stale_clips(target, ClipKind::Audio)?;
        self.remove_stale_clips(target, ClipKind::Midi)?;

        let any_solo = target
            .tracks
            .values()
            .any(|track| track.is_engine_track() && track.solo);
        // Tracks that come, then field changes on every track (new ones start at defaults).
        for (id, wanted) in &target.tracks {
            if wanted.is_engine_track() && !self.live.mirror.tracks.contains_key(id) {
                self.add_track(id, wanted.kind)?;
            }
            self.set_fields(id, wanted, wanted.effectively_muted(any_solo))?;
            self.sync_instrument(id, wanted, target)?;
        }

        // Clips that come, appended in the engine's order.
        for id in target.clips.keys() {
            if !self.live.mirror.clips.contains_key(id) {
                let clip = target.clips[id].clone();
                let load = self.audio_load(target, id);
                let name = self.live.mirror.engine_name(&clip.track_id);
                self.backend.add_clip(&name, &load)?;
                self.live
                    .order
                    .get_mut(&clip.track_id)
                    .expect("clip on a live audio track")
                    .push(id.clone());
                self.live.audio_loads.insert(id.clone(), load);
                self.live.mirror.clips.insert(id.clone(), clip);
            }
        }
        for id in target.midi_clips.keys() {
            if !self.live.mirror.midi_clips.contains_key(id) {
                let clip = target.midi_clips[id].clone();
                self.write_midi(&clip.sha256, &clip.bytes)?;
                let load = target.midi_load(id, &self.midi_dir);
                let name = self.live.mirror.engine_name(&clip.track_id);
                self.backend.add_clip(&name, &load)?;
                self.live
                    .midi_order
                    .get_mut(&clip.track_id)
                    .expect("pattern clip on a live instrument track")
                    .push(id.clone());
                self.live.mirror.midi_clips.insert(id.clone(), clip);
            }
        }

        let wanted_loop = target.loop_samples(self.sample_rate());
        if self.live.loop_samples != wanted_loop {
            self.backend.set_loop(wanted_loop)?;
            self.live.loop_samples = wanted_loop;
        }

        // No engine state of their own: assets are only paths until a clip uses them, the tempo
        // map converts ticks to samples, and patterns play through `midi_clips`.
        self.live.mirror.assets = target.assets.clone();
        self.live.mirror.tempo_map = target.tempo_map.clone();
        self.live.mirror.patterns = target.patterns.clone();
        self.live.mirror.loop_ticks = target.loop_ticks;
        debug_assert_eq!(&self.live.mirror, target);
        Ok(())
    }

    fn add_track(&mut self, id: &str, kind: TrackKind) -> Result<(), BackendError> {
        let name = self.live.mirror.engine_name(id);
        match kind {
            TrackKind::Instrument => self.backend.add_instrument_track(&name)?,
            _ => self.backend.add_track(&name)?,
        }
        self.live
            .mirror
            .tracks
            .insert(id.to_owned(), TrackState::new(kind));
        self.live.order.insert(id.to_owned(), Vec::new());
        self.live.midi_order.insert(id.to_owned(), Vec::new());
        if let Err(err) = self.backend.route_to_output(&name) {
            // An unrouted track is unusable; take it out again before reporting.
            if !err.leaves_state_unknown() {
                self.backend.remove_track(&name)?;
                self.live.forget_track(id);
            }
            return Err(err);
        }
        Ok(())
    }

    fn remove_stale_clips(&mut self, target: &Mirror, kind: ClipKind) -> Result<(), BackendError> {
        let tracks: Vec<String> = self.order_of(kind).keys().cloned().collect();
        for track in tracks {
            let name = self.live.mirror.engine_name(&track);
            let mut index = self.order_of(kind)[&track].len();
            while index > 0 {
                index -= 1;
                let id = self.order_of(kind)[&track][index].clone();
                let keep = match kind {
                    ClipKind::Audio => self.clip_matches(&id, target),
                    ClipKind::Midi => {
                        self.live.mirror.midi_clips.get(&id) == target.midi_clips.get(&id)
                    }
                };
                if !keep {
                    self.backend.remove_clip(&name, kind, index)?;
                    let order = match kind {
                        ClipKind::Audio => &mut self.live.order,
                        ClipKind::Midi => &mut self.live.midi_order,
                    };
                    order.get_mut(&track).expect("track order").remove(index);
                    match kind {
                        ClipKind::Audio => {
                            self.live.mirror.clips.remove(&id);
                            self.live.audio_loads.remove(&id);
                        }
                        ClipKind::Midi => {
                            self.live.mirror.midi_clips.remove(&id);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn order_of(&self, kind: ClipKind) -> &BTreeMap<String, Vec<String>> {
        match kind {
            ClipKind::Audio => &self.live.order,
            ClipKind::Midi => &self.live.midi_order,
        }
    }

    /// Unload the old sound, then load the new one. The plug-in reads its zone files at load,
    /// so a changed sound is a reload even when only one zone moved.
    fn sync_instrument(
        &mut self,
        id: &str,
        wanted: &TrackState,
        target: &Mirror,
    ) -> Result<(), BackendError> {
        if self.live.mirror.tracks[id].sampler == wanted.sampler {
            return Ok(());
        }
        let name = self.live.mirror.engine_name(id);
        if self.live.mirror.tracks[id].sampler.is_some() {
            self.backend.unload_instrument(&name)?;
            self.live_track(id).sampler = None;
        }
        if let Some(sampler) = &wanted.sampler {
            let state = target.instrument_state(sampler);
            self.backend.load_instrument(&name, &state)?;
            self.live_track(id).sampler = Some(sampler.clone());
        }
        Ok(())
    }

    /// Delete generated MIDI files the engine no longer plays. They are derived from the
    /// project and written again when needed. Best effort: a file left behind costs only disk.
    fn prune_midi(&self) {
        let Ok(entries) = std::fs::read_dir(&self.midi_dir) else {
            return;
        };
        let held: std::collections::BTreeSet<String> = self
            .live
            .mirror
            .midi_clips
            .values()
            .map(|clip| format!("{}.mid", clip.sha256))
            .collect();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".mid") && !held.contains(&name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// Write a pattern clip's MIDI file once; its name is its hash, so an existing file already
    /// holds these bytes. Through a temporary file and a rename, so the engine never reads a
    /// partial file.
    fn write_midi(&self, sha256: &str, bytes: &[u8]) -> Result<(), BackendError> {
        let path = midi_path(&self.midi_dir, sha256);
        if path.is_file() {
            return Ok(());
        }
        let io = |err: std::io::Error| {
            BackendError::Rejected(format!("cannot write {}: {err}", path.display()))
        };
        std::fs::create_dir_all(&self.midi_dir).map_err(io)?;
        let partial = self.midi_dir.join(format!(".{sha256}.mid.partial"));
        std::fs::write(&partial, bytes).map_err(io)?;
        std::fs::rename(&partial, &path).map_err(io)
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

    /// Prepare WAV aliases before touching the graph, in O(clips) lookups plus any uncached
    /// source inspection. The same source path and hash get the same engine filename on undo.
    fn prepare_wav_links(&mut self, target: &Mirror) -> Result<(), Error> {
        let mut staged = BTreeMap::new();
        for clip in target.clips.values() {
            let hash = &clip.asset_sha256;
            let asset = &target.assets[hash];
            if !asset.needs_wav_link(hash) {
                continue;
            }
            let key = (asset.path.clone(), hash.clone());
            if self.wav_links.contains_key(&key) || staged.contains_key(&key) {
                continue;
            }
            let alias = self.stage_wav_alias(&asset.path, hash).map_err(|err| {
                error(
                    ErrorCode::LoadFailed,
                    format!(
                        "cannot link verified audio source {}: {err}",
                        asset.path.display()
                    ),
                )
            })?;
            staged.insert(key, alias);
        }
        self.wav_links.extend(staged);
        Ok(())
    }

    fn stage_wav_alias(&mut self, path: &Path, hash: &str) -> io::Result<WavAlias> {
        let source = path.canonicalize()?;
        if self.sources.inspect(&source)?.sha256 != hash {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "source hash changed",
            ));
        }
        if self.wav_cache.is_none() {
            self.wav_cache = Some(
                tempfile::Builder::new()
                    .prefix("xyn-wav-")
                    .permissions(std::fs::Permissions::from_mode(0o700))
                    .tempdir_in(&self.wav_dir)?,
            );
        }
        let cache = self.wav_cache.as_ref().expect("WAV cache directory");
        let path_hash = Sha256::digest(path.as_os_str().as_encoded_bytes());
        let parent = cache.path().join(format!("{path_hash:x}"));
        match std::fs::DirBuilder::new().mode(0o700).create(&parent) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
        let alias = parent.join(format!("{hash}.wav"));
        symlink(source, &alias)?;
        Ok(WavAlias(alias))
    }

    fn audio_load(&self, mirror: &Mirror, id: &str) -> ClipLoad {
        let mut load = mirror.clip_load(id);
        let hash = &mirror.clips[id].asset_sha256;
        if let Some(alias) = self.wav_links.get(&(load.path.clone(), hash.clone())) {
            load.path.clone_from(&alias.0);
        }
        load
    }

    fn prune_wav_links(&mut self) {
        let live = &self.live.mirror;
        let used: BTreeSet<_> = live
            .clips
            .values()
            .map(|clip| {
                let hash = &clip.asset_sha256;
                (&live.assets[hash].path, hash)
            })
            .collect();
        self.wav_links
            .retain(|(path, hash), _| used.contains(&(path, hash)));
    }

    fn clip_matches(&self, id: &str, target: &Mirror) -> bool {
        match (self.live.mirror.clips.get(id), target.clips.get(id)) {
            (Some(live), Some(wanted)) => {
                live == wanted
                    && self
                        .live
                        .audio_loads
                        .get(id)
                        .is_some_and(|load| *load == self.audio_load(target, id))
            }
            _ => false,
        }
    }

    /// Update held values as each request is confirmed so rollback works after a partial edit.
    fn set_fields(
        &mut self,
        id: &str,
        wanted: &TrackState,
        muted: bool,
    ) -> Result<(), BackendError> {
        let name = self.live.mirror.engine_name(id);
        debug_assert!(wanted.kind != TrackKind::Master || name == MASTER_OUTPUT);
        let live = self.live.mirror.tracks[id].clone();
        let desired_mix = EngineMix::of(wanted);
        let mix = self.live.mix.entry(name.clone()).or_default();
        if mix.level_db != desired_mix.level_db {
            self.backend.set_level(&name, desired_mix.level_db)?;
            mix.level_db = desired_mix.level_db;
        }
        if mix.balance != desired_mix.balance {
            self.backend.set_balance(&name, desired_mix.balance)?;
            mix.balance = desired_mix.balance;
        }
        if live.phase_invert != wanted.phase_invert {
            self.backend.toggle_phase(&name)?;
            self.live_track(id).phase_invert = wanted.phase_invert;
        }
        if live.swap_lr != wanted.swap_lr {
            self.backend.set_swap(&name, wanted.swap_lr)?;
            self.live_track(id).swap_lr = wanted.swap_lr;
        }
        if live.stereo_separation != wanted.stereo_separation {
            self.backend
                .set_stereo_width(&name, 1.0 - wanted.stereo_separation)?;
            self.live_track(id).stereo_separation = wanted.stereo_separation;
        }
        if self.live.muted.contains(&name) != muted {
            self.backend.toggle_mute(&name)?;
            if muted {
                self.live.muted.insert(name.clone());
            } else {
                self.live.muted.remove(&name);
            }
        }
        if live.armed != wanted.armed {
            self.backend.toggle_arm(&name)?;
            self.live_track(id).armed = wanted.armed;
        }
        // An armed instrument track hears the MIDI inputs: its instrument plays them, and a
        // recording keeps what they played.
        let hears_midi = wanted.kind == TrackKind::Instrument && wanted.armed;
        if self.live.midi_routed.contains(id) != hears_midi {
            for device in self.backend.midi_input_devices() {
                self.backend.route_midi_input(&device, &name, hears_midi)?;
            }
            // Maolan keeps a live MIDI input from the instrument while clips play unless the
            // track monitors it; an armed instrument track is played as well as recorded.
            self.backend.toggle_midi_monitor(&name)?;
            if !self.live.midi_routed.remove(id) {
                self.live.midi_routed.insert(id.to_owned());
            }
        }
        if self.live.monitoring.contains(id) != wanted.hears_input() {
            self.backend.toggle_input_monitor(&name)?;
            if !self.live.monitoring.remove(id) {
                self.live.monitoring.insert(id.to_owned());
            }
        }
        let track = self.live_track(id);
        track.gain_db = wanted.gain_db;
        track.pan = wanted.pan;
        track.muted = wanted.muted;
        track.solo = wanted.solo;
        track.solo_safe = wanted.solo_safe;
        track.fx_off = wanted.fx_off;
        track.input_monitor = wanted.input_monitor;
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
                self.prune_wav_links();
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

    /// No microphone opens until the user asks for one (AGENTS.md: no implicit capture). The
    /// first track armed or set to hear its input asks: Maolan opens its capture device only
    /// when it opens the audio device, so a fresh engine takes over on the input, holding
    /// what the old one held, and keeps playing if it was. Once asked, the input stays open
    /// (or refused) until `engine.restart`, so arming never restarts the engine again.
    fn open_input_for(&mut self, target: &Mirror) -> Result<(), BackendError> {
        if !self.opens_input(target) || !self.backend.want_input(true) {
            return Ok(());
        }
        tracing::info!("a track asked for the audio input; opening it on a fresh engine");
        let held = self.live.mirror.clone();
        let rolling = self.transport.mode == TransportMode::Playing;
        let sample = if rolling {
            Some(self.backend.stop()?)
        } else {
            None
        };
        self.rebuild(&held, sample)?;
        if rolling {
            self.backend.play()?;
            self.transport.mode = TransportMode::Playing;
        }
        if !self.backend.device().capture {
            tracing::warn!("the audio input did not open; recording is refused");
        }
        Ok(())
    }

    /// Whether moving to `target` would open the audio input on a fresh engine: an audio track
    /// asks for it, and no input is open or already asked for.
    fn opens_input(&self, target: &Mirror) -> bool {
        let asks = target
            .tracks
            .values()
            .any(|track| track.kind == TrackKind::Audio && (track.armed || track.hears_input()));
        asks && !self.backend.device().capture && !self.backend.wants_input()
    }

    /// Start over on a fresh engine after the state became unknown. The input closes until a
    /// track asks for it again.
    fn restart(&mut self) -> Result<(), Error> {
        self.backend.want_input(false);
        self.backend.restart().map_err(|err| self.fail(&err))?;
        self.live = Live::fresh();
        self.song = Mirror::fresh();
        // A fresh engine starts at its initial tempo, stopped at zero, like a new adapter.
        self.transport = TransportState::default();
        self.failed = None;
        tracing::info!("engine restarted");
        Ok(())
    }

    fn move_to_project(&mut self, project: &Value) -> Result<(), Error> {
        self.ready()?;
        let target = Mirror::from_snapshot(project, &self.context())?;
        self.check_sound_change(&target)?;
        self.move_with_preview(&target, project)
    }

    /// `move_to`, with the pattern-mode preview taken from `project`; unchanged on failure.
    /// A project without the previewed pattern falls back to song mode.
    fn move_with_preview(&mut self, song: &Mirror, project: &Value) -> Result<(), Error> {
        let before = (self.play_mode.clone(), self.preview.clone());
        if let PlayMode::Pattern { pattern_id, .. } = &self.play_mode
            && project
                .get("patterns")
                .and_then(|patterns| patterns.get(pattern_id))
                .is_none()
        {
            self.play_mode = PlayMode::Song;
        }
        self.preview = preview_of(&self.play_mode, project);
        self.move_to(song)
            .inspect_err(|_| (self.play_mode, self.preview) = before)
    }

    fn sample_rate(&self) -> u32 {
        self.backend.device().sample_rate_hz
    }

    /// The engine just wrote `takes` and appended each to its track's clip list. Take those
    /// clips out again (the session places each take as a clip of its own, with undo), and move
    /// each file into the project store's takes directory, where the session imports it.
    /// O(takes) requests. A clip that cannot be removed leaves the engine holding a clip the
    /// project does not have, which is an unknown state.
    fn collect_takes(&mut self, takes: Vec<RecordedTake>) -> Result<(), BackendError> {
        let rate = self.sample_rate();
        for take in takes {
            let Some(id) = take.track.strip_prefix("xyn-").map(str::to_owned) else {
                tracing::warn!(track = %take.track, "a take on a track Xyn did not make");
                continue;
            };
            if self.live.mirror.tracks.get(&id).map(|track| track.kind)
                == Some(TrackKind::Instrument)
            {
                // An instrument track has no audio input: whatever audio the engine wrote for
                // it is not a take. It holds no audio clips of Xyn's, so this one is first.
                self.backend.remove_clip(&take.track, ClipKind::Audio, 0)?;
                let _ = std::fs::remove_file(&take.path);
                continue;
            }
            let Some(order) = self.live.order.get(&id) else {
                tracing::warn!(track = %take.track, "a take on a track that is gone");
                continue;
            };
            // Engine clips are the adapter's, in order, then this take.
            self.backend
                .remove_clip(&take.track, ClipKind::Audio, order.len())?;
            match publish_take(&take.path, &self.asset_root.join(TAKES_DIR)) {
                Ok(path) => self.finished.push((
                    self.project_generation,
                    FinishedTake {
                        track_id: id,
                        path,
                        start_sample: take.start,
                        channels: take.channels,
                        sample_rate: rate,
                        frames: take.frames,
                        encoding: WaveEncoding::Float32,
                        // Maolan moved the start back by the device's latency already.
                        capture_offset_frames: None,
                    },
                )),
                Err(err) => tracing::error!(
                    %err,
                    path = %take.path.display(),
                    "could not move a take into the project; it stays where the engine wrote it"
                ),
            }
        }
        Ok(())
    }

    /// The engine just wrote each armed instrument track's MIDI take and appended it to the
    /// track's MIDI clips. Take those clips out again and read the notes, which the session
    /// turns into patterns. The file goes once read: the notes live in the project.
    /// O(takes) requests plus O(notes log notes).
    fn collect_midi_takes(&mut self, takes: Vec<RecordedMidi>) -> Result<(), BackendError> {
        let rate = self.sample_rate();
        for take in takes {
            let Some(id) = take.track.strip_prefix("xyn-").map(str::to_owned) else {
                tracing::warn!(track = %take.track, "a MIDI take on a track Xyn did not make");
                continue;
            };
            let Some(order) = self.live.midi_order.get(&id) else {
                tracing::warn!(track = %take.track, "a MIDI take on a track that is gone");
                continue;
            };
            self.backend
                .remove_clip(&take.track, ClipKind::Midi, order.len())?;
            match read_midi_take(&take.path, rate) {
                Ok(notes) => {
                    // The file stays, beside the audio takes, until the notes are in the
                    // project: the session removes it then.
                    let source = publish_take(&take.path, &self.asset_root.join(TAKES_DIR))
                        .inspect_err(|err| {
                            tracing::warn!(%err, "a MIDI take stays where the engine wrote it");
                        })
                        .unwrap_or_else(|_| take.path.clone());
                    self.finished_midi.push(FinishedMidiTake {
                        track_id: id,
                        start_sample: take.start,
                        sample_rate: rate,
                        notes,
                        source: Some(source),
                    });
                }
                Err(err) => tracing::error!(
                    %err,
                    path = %take.path.display(),
                    "could not read a MIDI take; it stays where the engine wrote it"
                ),
            }
        }
        Ok(())
    }
}

impl<B: Backend> EngineControl for Adapter<B> {
    fn restart(&mut self) -> Result<(), Error> {
        Adapter::restart(self)
    }

    fn apply(&mut self, command: &Command) -> Result<(), Error> {
        self.ready()?;
        let target = self
            .plan(std::slice::from_ref(command))
            .map_err(|(_, err)| err)?;
        self.check_sound_change(&target)?;
        self.move_to(&target)
    }

    fn apply_transaction(&mut self, commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        self.ready().map_err(|err| (None, err))?;
        let target = self
            .plan(commands)
            .map_err(|(index, err)| (Some(index), err))?;
        self.check_sound_change(&target)
            .map_err(|err| (None, err))?;
        self.move_to(&target).map_err(|err| (None, err))
    }

    fn wants_project(&self, commands: &[Command]) -> bool {
        commands.iter().any(needs_project)
    }

    /// The project after the edit is the target, so pattern clips play exactly what the
    /// model places (`xyn_control::placed_patterns`). O(project size).
    fn apply_with_project(&mut self, _command: &Command, project: &Value) -> Result<(), Error> {
        self.move_to_project(project)
    }

    fn apply_transaction_with_project(
        &mut self,
        _commands: &[Command],
        project: &Value,
    ) -> Result<(), (Option<usize>, Error)> {
        self.move_to_project(project).map_err(|err| (None, err))
    }

    fn transport(&mut self, command: TransportCommand) -> Result<TransportState, Error> {
        self.ready()?;
        let rate = self.sample_rate();
        let mut next = self.transport;
        let recording = self.transport.mode == TransportMode::Recording;
        let result = match command {
            // Play while recording changes nothing: the takes keep rolling until a stop.
            TransportCommand::Play if recording => Ok(()),
            TransportCommand::Play => self.backend.play().map(|()| {
                next.mode = TransportMode::Playing;
            }),
            TransportCommand::Stop if recording => self.backend.stop_recording().and_then(|stop| {
                next.mode = TransportMode::Stopped;
                if let Some(tick) = self.live.mirror.tempo_map.sample_to_tick(stop.sample, rate) {
                    next.position_ticks = tick;
                }
                for why in &stop.failures {
                    tracing::error!(%why, "the engine could not write a take; it is lost");
                }
                self.collect_takes(stop.takes)?;
                self.collect_midi_takes(stop.midi_takes)
            }),
            TransportCommand::Stop => self.backend.stop().map(|sample| {
                next.mode = TransportMode::Stopped;
                if let Some(tick) = self.live.mirror.tempo_map.sample_to_tick(sample, rate) {
                    next.position_ticks = tick;
                }
            }),
            TransportCommand::Record if recording => Ok(()),
            TransportCommand::Record => {
                let armed = |kind| {
                    self.live
                        .mirror
                        .tracks
                        .values()
                        .any(|track| track.armed && track.kind == kind)
                };
                let (audio, instrument) = (armed(TrackKind::Audio), armed(TrackKind::Instrument));
                if instrument && !audio && self.backend.midi_input_devices().is_empty() {
                    return Err(error(
                        ErrorCode::Unsupported,
                        "no MIDI input is open, so an armed instrument track has nothing to \
                         record: connect a controller and choose it under Settings, MIDI",
                    ));
                }
                if (audio || !instrument) && !self.backend.device().capture {
                    let armed = audio;
                    return Err(error(
                        ErrorCode::Unsupported,
                        if armed {
                            "no audio input is open, so there is nothing to record: the device's \
                             input did not open (the engine log says why). Connect an input and \
                             run engine.restart, or start xynd-maolan with --input-device"
                        } else {
                            "no audio input is open yet: arm a track to record, which opens it"
                        },
                    ));
                }
                let rolling = self.transport.mode == TransportMode::Playing;
                self.backend
                    .set_record_enabled(true)
                    .and_then(|()| {
                        if rolling {
                            return Ok(());
                        }
                        // Leave record-enable off, so a later play does not record.
                        self.backend.play().map_err(|err| {
                            self.backend.set_record_enabled(false).err().unwrap_or(err)
                        })
                    })
                    .map(|()| next.mode = TransportMode::Recording)
            }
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
                // Maolan holds takes in memory until it writes them at the stop, and the
                // engine that held them is gone.
                if command == TransportCommand::Stop && recording {
                    let recovery = if !self.has_pending_takes() {
                        "this take is lost"
                    } else {
                        "completed takes are queued; stop again to import them"
                    };
                    return Err(error(
                        ErrorCode::RtBusy,
                        format!(
                            "Maolan: {err}. The engine stopped answering as the recording \
                             stopped, so {recovery}; a fresh engine took over, stopped"
                        ),
                    ));
                }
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
        let target = Mirror::from_snapshot(snapshot, &self.context())?;
        if self.failed.is_some() {
            self.restart()?;
        } else {
            self.check_sound_change(&target)?;
        }
        self.move_with_preview(&target, snapshot)
    }

    /// Switch between the playlist and one looped pattern, and start from the top as FL Studio
    /// does. On a refusal the mode, the engine and the position are unchanged.
    fn set_play_mode(&mut self, mode: &PlayMode, project: &Value) -> Result<TransportState, Error> {
        self.ready()?;
        let song = Mirror::from_snapshot(project, &self.context())?;
        let before = (self.play_mode.clone(), self.preview.clone());
        self.play_mode = mode.clone();
        if let Err(err) = self.move_with_preview(&song, project) {
            (self.play_mode, self.preview) = before;
            return Err(err);
        }
        // The switch stands even if the engine will not move the playhead.
        match self.backend.seek(0) {
            Ok(()) => self.transport.position_ticks = 0,
            Err(err) if err.leaves_state_unknown() => return Err(self.fail(&err)),
            Err(err) => tracing::warn!(%err, "play mode switched; playhead not moved"),
        }
        Ok(self.transport)
    }

    /// A bundle's assets live in its folder. The adapter keeps that folder for later edits; on
    /// a refusal it keeps the old one with the old graph.
    fn restore_project_with_context(
        &mut self,
        snapshot: &Value,
        context: &ProjectContext,
        _opening: bool,
    ) -> Result<(), Error> {
        if context.project_generation != self.project_generation && self.has_pending_takes() {
            return Err(error(
                ErrorCode::Busy,
                "stop to import pending takes before replacing the project",
            ));
        }
        let before = (
            self.asset_root.clone(),
            self.bundle_root.clone(),
            self.project_generation,
        );
        self.project_context_changed(context);
        self.restore_project(snapshot)
            .inspect_err(|_| (self.asset_root, self.bundle_root, self.project_generation) = before)
    }

    fn project_context_changed(&mut self, context: &ProjectContext) {
        self.asset_root = context
            .project_root
            .clone()
            .or_else(|| {
                (!context.bundle)
                    .then(|| context.asset_root.clone())
                    .flatten()
            })
            .unwrap_or_else(|| self.host_root.clone());
        self.bundle_root = bundle_root_of(context);
        self.project_generation = context.project_generation;
    }

    /// The adapter loads the Xyn Sampler itself (`MaolanBackend::load_instrument`).
    fn has_plugin_descriptor(&self, plugin_id: &str) -> bool {
        plugin_id == crate::state::XYN_SAMPLER_PLUGIN_ID
    }

    fn session_sample_rate(&self) -> u32 {
        self.sample_rate()
    }

    fn has_pending_takes(&self) -> bool {
        !self.finished.is_empty() || !self.finished_midi.is_empty()
    }

    fn recording_finished(&mut self) -> Vec<FinishedTake> {
        std::mem::take(&mut self.finished).into_iter().filter_map(|(owner, take)| {
            if owner == self.project_generation {
                Some(take)
            } else {
                tracing::warn!(path = %take.path.display(), "take belongs to another project; retaining the source without importing it");
                None
            }
        }).collect()
    }

    fn midi_recording_finished(&mut self) -> Vec<FinishedMidiTake> {
        std::mem::take(&mut self.finished_midi)
    }
}

/// The notes of a MIDI take the engine wrote, in samples from its start. The file's own tempo
/// map (Maolan writes 120 BPM at 480 PPQ) turns ticks into time. O(notes + tempos).
fn read_midi_take(path: &Path, rate: u32) -> Result<Vec<RecordedNote>, String> {
    let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
    let tracks = xyn_midi_file::read(&bytes).map_err(|err| format!("{err:?}"))?;
    let mut tempos = tracks
        .iter()
        .flat_map(|track| track.tempos.iter().copied())
        .collect::<Vec<_>>();
    tempos.sort_by_key(|tempo| tempo.tick);
    let mut notes = Vec::new();
    for track in &tracks {
        let sample = |tick: u64| {
            // Microseconds up to `tick`, through each tempo in force (120 BPM before the first).
            let (mut at, mut micros, mut per_quarter) = (0_u64, 0_u128, 500_000_u128);
            for tempo in tempos.iter().take_while(|tempo| tempo.tick <= tick) {
                micros += u128::from(tempo.tick - at) * per_quarter;
                (at, per_quarter) = (tempo.tick, u128::from(tempo.micros_per_quarter));
            }
            micros += u128::from(tick - at) * per_quarter;
            let ppq = u128::from(xyn_midi_file::PPQ);
            u64::try_from(micros * u128::from(rate) / (ppq * 1_000_000)).unwrap_or(u64::MAX)
        };
        for note in &track.notes {
            let start = sample(note.start);
            notes.push(RecordedNote {
                start_sample: start,
                length_samples: sample(note.start + note.length)
                    .saturating_sub(start)
                    .max(1),
                pitch: note.pitch,
                velocity: note.velocity,
            });
        }
    }
    notes.sort_by_key(|note| (note.start_sample, note.pitch));
    Ok(notes)
}

/// Move `file` into `dir` under its own name, never over another file (a number goes before
/// the extension instead). A rename, or a copy and a removal across file systems.
/// The path returned is canonical, as the session compares it with its canonical store root.
fn publish_take(file: &Path, dir: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let dir = &dir.canonicalize()?;
    let name = file
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a take path without a name"))?;
    let stem = Path::new(name)
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    let extension = Path::new(name).extension().map_or_else(
        || "wav".into(),
        |extension| extension.to_string_lossy().into_owned(),
    );
    for n in 0..1000 {
        let candidate = if n == 0 {
            dir.join(name)
        } else {
            dir.join(format!("{stem}-{n}.{extension}"))
        };
        if candidate.symlink_metadata().is_ok() {
            continue;
        }
        match std::fs::hard_link(file, &candidate) {
            Ok(()) => {
                std::fs::remove_file(file)?;
                return Ok(candidate);
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
                // Copy to a name nobody else uses, then publish it without replacing anything.
                let staged = dir.join(format!(".{stem}.partial"));
                std::fs::copy(file, &staged)?;
                std::fs::File::open(&staged)?.sync_all()?;
                let published = std::fs::hard_link(&staged, &candidate);
                std::fs::remove_file(&staged)?;
                match published {
                    Ok(()) => {
                        std::fs::remove_file(file)?;
                        return Ok(candidate);
                    }
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(err) => return Err(err),
                }
            }
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "a thousand takes already have this name",
    ))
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
                        .map(|id| self.live.audio_loads[id].clone())
                        .collect(),
                )
            })
            .collect()
    }

    /// Pattern clip loads in engine order per engine track name.
    pub fn midi_clip_order(&self) -> BTreeMap<String, Vec<ClipLoad>> {
        self.live
            .midi_order
            .iter()
            .map(|(track, clips)| {
                (
                    self.live.mirror.engine_name(track),
                    clips
                        .iter()
                        .map(|id| self.live.mirror.midi_load(id, &self.midi_dir))
                        .collect(),
                )
            })
            .collect()
    }
}
