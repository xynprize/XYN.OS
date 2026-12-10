//! What the engine should hold, as the adapter knows it (ADR 008: the Xyn model owns the
//! project; this is only the engine-facing slice of it, keyed by Xyn IDs).
//!
//! [`Mirror::apply`] and [`Mirror::from_snapshot`] are pure: they validate an edit or a whole
//! project against the first slice of features the adapter can make audible, and produce the
//! state the engine should reach. Nothing here talks to the engine; `crate::adapter` moves the
//! engine from one mirror to the next.
//!
//! The rule for every command and every snapshot field is the same: if it would change what the
//! listener hears and the adapter cannot make the engine do it, refuse with `Unsupported`.
//! Edits that change nothing audible (markers, scene names, pattern contents that are not placed
//! on the timeline) are accepted with no engine work.

use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use xyn_control::PlacedPattern;
use xyn_protocol::{
    AudioFades, Command, Error, ErrorCode, InputMonitor, SamplerDefinition, SlotContent,
    SourceTrackKind, TempoMap, TempoPoint,
};

use crate::{
    backend::{ClipKind, ClipLoad, MASTER_OUTPUT},
    source::{Sources, WavProblem},
};

/// The one instrument plug-in the adapter loads (`xyn-plugin-wrap`).
pub(crate) const XYN_SAMPLER_PLUGIN_ID: &str = "org.xynos.sampler";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackKind {
    Audio,
    /// MIDI in, stereo out, played by the Xyn Sampler when it has a sound.
    Instrument,
    /// The one master track; it maps onto the engine's hardware output.
    Master,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TrackState {
    pub(crate) kind: TrackKind,
    pub(crate) gain_db: f32,
    pub(crate) pan: Option<f32>,
    pub(crate) phase_invert: bool,
    pub(crate) swap_lr: bool,
    pub(crate) stereo_separation: f32,
    pub(crate) fx_off: bool,
    pub(crate) solo: bool,
    pub(crate) solo_safe: bool,
    pub(crate) muted: bool,
    pub(crate) armed: bool,
    pub(crate) input_monitor: InputMonitor,
    /// An instrument track's sound; `None` plays nothing (no plug-in loaded).
    pub(crate) sampler: Option<SamplerDefinition>,
}

impl TrackState {
    pub(crate) fn new(kind: TrackKind) -> Self {
        Self {
            kind,
            gain_db: 0.0,
            pan: None,
            phase_invert: false,
            swap_lr: false,
            stereo_separation: 0.0,
            fx_off: false,
            solo: false,
            solo_safe: false,
            muted: false,
            armed: false,
            input_monitor: InputMonitor::Off,
            sampler: None,
        }
    }

    pub(crate) fn effectively_muted(&self, any_solo: bool) -> bool {
        self.muted || (self.is_engine_track() && any_solo && !self.solo && !self.solo_safe)
    }

    /// Whether the strip plays its live input: always (`on`), never (`off`), or while the
    /// track is armed (`auto`), as a tape machine does.
    pub(crate) fn hears_input(&self) -> bool {
        match self.input_monitor {
            InputMonitor::Off => false,
            InputMonitor::On => true,
            InputMonitor::Auto => self.armed,
        }
    }

    /// A track that exists in the engine as its own track (the master is the hardware output).
    pub(crate) fn is_engine_track(&self) -> bool {
        self.kind != TrackKind::Master
    }
}

/// Maolan scales both channels by level and attenuates one channel with its linear balance.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct EngineMix {
    pub(crate) level_db: f32,
    pub(crate) balance: f32,
}

impl EngineMix {
    pub(crate) fn of(track: &TrackState) -> Self {
        if !track.is_engine_track() {
            return Self {
                level_db: track.gain_db,
                balance: 0.0,
            };
        }
        let pan = track.pan.unwrap_or_default();
        let centre =
            10_f32.powf(xyn_render::PanLaw::default().centre_db / 20.0) * std::f32::consts::SQRT_2;
        let scale = pan.abs() + centre * (1.0 - pan.abs());
        let left = ((1.0 - pan) * 0.5).sqrt() * scale;
        let right = ((1.0 + pan) * 0.5).sqrt() * scale;
        let louder = left.max(right);
        let balance = if right >= left {
            1.0 - left / right
        } else {
            right / left - 1.0
        };
        Self {
            level_db: track.gain_db + 20.0 * louder.log10(),
            balance,
        }
    }
}

/// A placed pattern as the engine plays it: a Standard MIDI File of the clip's notes, already
/// cut to the clip and timed by the tempo map, laid at a sample position. Derived from
/// [`Mirror::patterns`] whenever the patterns or the tempo map change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MidiClip {
    pub(crate) track_id: String,
    pub(crate) start_sample: u64,
    pub(crate) length_samples: u64,
    /// SHA-256 of `bytes`; the file name, so a changed clip is a new file (Maolan caches clip
    /// events by name).
    pub(crate) sha256: String,
    pub(crate) bytes: Arc<[u8]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AssetState {
    /// Absolute path of the validated source.
    pub(crate) path: PathBuf,
    pub(crate) sample_rate: u32,
    pub(crate) frames: u64,
    /// The snapshot did not mark the path root-relative: it is inside a project bundle, or it
    /// comes from a plain project saved before assets were scoped (schema 10 and older), whose
    /// paths are root-relative too. Only the hash check can tell them apart (`check_playable`).
    pub(crate) scoped: bool,
}

impl AssetState {
    pub(crate) fn needs_wav_link(&self, sha256: &str) -> bool {
        self.path.extension().is_none() && self.path.file_name().is_some_and(|name| name == sha256)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClipState {
    pub(crate) track_id: String,
    pub(crate) asset_sha256: String,
    pub(crate) start_sample: u64,
    pub(crate) offset_samples: u64,
    pub(crate) length_samples: u64,
}

/// Facts about the running engine that validation needs.
#[derive(Debug, Clone)]
pub(crate) struct Context<'a> {
    /// Directory that root-relative asset paths resolve against (the project store root).
    pub(crate) asset_root: &'a Path,
    /// The open bundle's folder, which asset paths not marked root-relative are relative to.
    pub(crate) bundle_root: Option<&'a Path>,
    pub(crate) sample_rate: u32,
    /// Hashes and WAV headers of the source files, cached across edits.
    pub(crate) sources: &'a Sources,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mirror {
    pub(crate) tracks: BTreeMap<String, TrackState>,
    pub(crate) assets: BTreeMap<String, AssetState>,
    pub(crate) clips: BTreeMap<String, ClipState>,
    pub(crate) tempo_map: TempoMap,
    /// Pattern clips by clip ID, as the model places them.
    pub(crate) patterns: BTreeMap<String, PlacedPattern>,
    /// The pattern clips the engine plays, derived from `patterns` and `tempo_map`.
    pub(crate) midi_clips: BTreeMap<String, MidiClip>,
    /// The enabled loop region, in ticks (a disabled loop plays straight through).
    pub(crate) loop_ticks: Option<(u32, u32)>,
}

pub(crate) fn error(code: ErrorCode, message: impl Into<String>) -> Error {
    Error {
        code,
        message: message.into(),
        cycle_path: Vec::new(),
    }
}

/// Every refusal names the adapter, so a client can tell an engine gap from a model error.
pub(crate) fn unsupported(what: &str) -> Error {
    error(
        ErrorCode::Unsupported,
        format!("{what} is not supported by the Maolan engine adapter yet"),
    )
}

/// The master track's ID in a new project (`xyn-control`'s default model). A test checks it
/// against the session, so a change there fails here instead of drifting.
pub(crate) const DEFAULT_MASTER_ID: &str = "00000000-0000-0000-0000-000000000000";

impl Mirror {
    /// What a fresh engine holds, matching a new project: only the master, at 0 dB, unmuted.
    pub(crate) fn fresh() -> Self {
        Self {
            tracks: BTreeMap::from([(
                DEFAULT_MASTER_ID.into(),
                TrackState::new(TrackKind::Master),
            )]),
            assets: BTreeMap::new(),
            clips: BTreeMap::new(),
            tempo_map: TempoMap::default(),
            patterns: BTreeMap::new(),
            midi_clips: BTreeMap::new(),
            loop_ticks: None,
        }
    }

    /// Engine name for a Xyn track. Derived from the stable ID, never the display name, so
    /// renames and duplicate names cannot collide in the engine (spike finding F3).
    pub(crate) fn engine_name(&self, track_id: &str) -> String {
        match self.tracks.get(track_id) {
            Some(TrackState {
                kind: TrackKind::Master,
                ..
            }) => MASTER_OUTPUT.into(),
            _ => format!("xyn-{track_id}"),
        }
    }

    pub(crate) fn master(&self) -> Option<(&String, &TrackState)> {
        self.tracks
            .iter()
            .find(|(_, track)| track.kind == TrackKind::Master)
    }

    /// What the engine loads for a clip.
    pub(crate) fn clip_load(&self, clip_id: &str) -> ClipLoad {
        let clip = &self.clips[clip_id];
        ClipLoad {
            clip_id: clip_id.into(),
            kind: ClipKind::Audio,
            path: self.assets[&clip.asset_sha256].path.clone(),
            start: clip.start_sample,
            offset: clip.offset_samples,
            length: clip.length_samples,
        }
    }

    /// What the engine loads for a pattern clip whose MIDI file lives in `midi_dir`.
    pub(crate) fn midi_load(&self, clip_id: &str, midi_dir: &Path) -> ClipLoad {
        let clip = &self.midi_clips[clip_id];
        ClipLoad {
            clip_id: clip_id.into(),
            kind: ClipKind::Midi,
            path: midi_path(midi_dir, &clip.sha256),
            start: clip.start_sample,
            offset: 0,
            length: clip.length_samples,
        }
    }

    /// The loop as engine samples, if one is enabled.
    pub(crate) fn loop_samples(&self, rate: u32) -> Option<(u64, u64)> {
        let (start, end) = self.loop_ticks?;
        Some((
            self.tempo_map.tick_to_sample(start, rate)?,
            self.tempo_map.tick_to_sample(end, rate)?,
        ))
    }

    /// The Xyn Sampler's state document for an instrument track's sound. The model keeps the
    /// plug-in's own zone shape, keyed by hash; the plug-in also wants each file's absolute
    /// path, which it opens and checks against the hash.
    pub(crate) fn instrument_state(&self, sampler: &SamplerDefinition) -> Vec<u8> {
        let zones: Vec<Value> = sampler
            .zones
            .iter()
            .map(|zone| {
                let path = &self.assets[&zone.sha256].path;
                let path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
                let mut value = serde_json::to_value(zone).expect("zone data serializes");
                value
                    .as_object_mut()
                    .expect("zone object")
                    .insert("asset".into(), json!(path));
                value
            })
            .collect();
        serde_json::to_vec(&json!({"version": 1, "zones": zones})).expect("JSON values serialize")
    }

    /// Recompute every pattern clip's MIDI file and position. O(pattern events × tempo points).
    fn derive_midi(&mut self, rate: u32) -> Result<(), Error> {
        self.midi_clips = self
            .patterns
            .values()
            .map(|pattern| {
                Ok((
                    pattern.clip_id.clone(),
                    midi_clip(pattern, &self.tempo_map, rate)?,
                ))
            })
            .collect::<Result<_, Error>>()?;
        Ok(())
    }

    fn track_mut(&mut self, id: &str) -> Result<&mut TrackState, Error> {
        self.tracks
            .get_mut(id)
            .ok_or_else(|| error(ErrorCode::NotFound, "track not found"))
    }

    fn clip(&self, id: &str) -> Result<&ClipState, Error> {
        self.clips
            .get(id)
            .ok_or_else(|| error(ErrorCode::NotFound, "audio clip not found"))
    }

    /// Validate one edit the session already accepted against its model, and apply it to the
    /// mirror. O(log tracks + log clips) apart from asset checks, which stat one file.
    pub(crate) fn apply(&mut self, command: &Command, cx: &Context<'_>) -> Result<(), Error> {
        match command {
            Command::TrackCreate(args) => {
                let kind = match args.kind {
                    SourceTrackKind::Audio => TrackKind::Audio,
                    SourceTrackKind::Instrument => {
                        check_instrument_plugin(args.plugin_id.as_deref())?;
                        TrackKind::Instrument
                    }
                };
                if self.tracks.contains_key(&args.track_id) {
                    return Err(error(ErrorCode::InvalidArgument, "track already exists"));
                }
                self.tracks.insert(args.track_id.clone(), TrackState::new(kind));
            }
            Command::TrackRemove(args) => {
                if self.track_mut(&args.track_id)?.kind == TrackKind::Master {
                    return Err(error(
                        ErrorCode::InvalidArgument,
                        "the master track cannot be removed",
                    ));
                }
                self.tracks.remove(&args.track_id);
                self.clips.retain(|_, clip| clip.track_id != args.track_id);
                self.patterns
                    .retain(|_, pattern| pattern.track_id != args.track_id);
                self.midi_clips
                    .retain(|_, clip| clip.track_id != args.track_id);
            }
            Command::TrackSet(args) => {
                refuse_unplayed_strip_fields(args)?;
                let track = self.track_mut(&args.track_id)?;
                if track.kind == TrackKind::Master {
                    refuse_master_strip(args.pan, args.phase_invert, args.swap_lr, args.stereo_separation, args.fx_off, args.solo)?;
                }
                if let Some(pan) = args.pan {
                    track.pan = Some(strip_range("pan", pan)?);
                }
                if let Some(inverted) = args.phase_invert {
                    track.phase_invert = inverted;
                }
                if let Some(swap) = args.swap_lr {
                    track.swap_lr = swap;
                }
                if let Some(amount) = args.stereo_separation {
                    track.stereo_separation = strip_range("stereoSeparation", amount)?;
                }
                if let Some(off) = args.fx_off {
                    track.fx_off = off;
                }
                if let Some(solo) = args.solo {
                    track.solo = solo;
                }
                if let Some(safe) = args.solo_safe {
                    track.solo_safe = safe;
                }
                if track.kind == TrackKind::Master && args.arm == Some(true) {
                    return Err(error(
                        ErrorCode::InvalidArgument,
                        "the master track cannot be armed",
                    ));
                }
                if track.kind == TrackKind::Master
                    && args.input_monitor.is_some_and(|mode| !mode.is_default())
                {
                    return Err(error(
                        ErrorCode::InvalidArgument,
                        "the master track has no input to monitor",
                    ));
                }
                if let Some(mode) = args.input_monitor {
                    track.input_monitor = mode;
                }
                if let Some(gain) = args.gain_db {
                    if !gain.is_finite() {
                        return Err(error(ErrorCode::InvalidArgument, "gain must be finite"));
                    }
                    track.gain_db = gain;
                }
                if let Some(muted) = args.muted {
                    track.muted = muted;
                }
                if let Some(armed) = args.arm {
                    track.armed = armed;
                }
            }
            Command::AssetRegister(args) => {
                if self.assets.contains_key(&args.sha256) {
                    return Err(error(
                        ErrorCode::InvalidArgument,
                        "asset hash already registered",
                    ));
                }
                // The session verified the file's hash under the same root. Placing a clip checks
                // it again, with the header, because the file can change in between.
                self.assets.insert(
                    args.sha256.clone(),
                    AssetState {
                        path: cx.asset_root.join(&args.path),
                        sample_rate: args.sample_rate,
                        frames: args.frames,
                        scoped: false,
                    },
                );
            }
            Command::AudioClipPlace(args) => {
                if args.fades.is_some() {
                    return Err(unsupported("an audio clip fade"));
                }
                if self.clips.contains_key(&args.clip_id) {
                    return Err(error(ErrorCode::InvalidArgument, "clip ID already exists"));
                }
                self.insert_clip(
                    args.clip_id.clone(),
                    ClipState {
                        track_id: args.track_id.clone(),
                        asset_sha256: args.asset_sha256.clone(),
                        start_sample: args.start_sample,
                        offset_samples: args.offset_samples,
                        length_samples: args.length_samples,
                    },
                    cx,
                )?;
            }
            Command::AudioClipMove(args) => {
                let mut clip = self.clip(&args.clip_id)?.clone();
                clip.start_sample = args.start_sample;
                if let Some(track) = &args.track_id {
                    clip.track_id.clone_from(track);
                }
                self.insert_clip(args.clip_id.clone(), clip, cx)?;
            }
            Command::AudioClipTrim(args) => {
                let mut clip = self.clip(&args.clip_id)?.clone();
                clip.offset_samples = args.offset_samples;
                clip.length_samples = args.length_samples;
                if let Some(start) = args.start_sample {
                    clip.start_sample = start;
                }
                self.insert_clip(args.clip_id.clone(), clip, cx)?;
            }
            Command::AudioClipSplit(args) => {
                // Same partition as the model: both halves cover the source and timeline exactly.
                let clip = self.clip(&args.clip_id)?.clone();
                if args.at_sample == 0 || args.at_sample >= clip.length_samples {
                    return Err(error(
                        ErrorCode::InvalidArgument,
                        "split requires an interior sample",
                    ));
                }
                let right = ClipState {
                    start_sample: clip.start_sample + args.at_sample,
                    offset_samples: clip.offset_samples + args.at_sample,
                    length_samples: clip.length_samples - args.at_sample,
                    ..clip.clone()
                };
                let left = ClipState {
                    length_samples: args.at_sample,
                    ..clip
                };
                // Through `insert_clip`, so a source changed since placement is refused here and
                // not on the undo that would bring the whole clip back.
                self.clips.remove(&args.clip_id);
                self.insert_clip(args.left_clip_id.clone(), left, cx)?;
                self.insert_clip(args.right_clip_id.clone(), right, cx)?;
            }
            Command::TempoMapSet(args) => {
                // Pattern clips sit at ticks, so their samples move with the tempo.
                self.tempo_map = args.points.clone();
                self.derive_midi(cx.sample_rate)?;
            }
            Command::LoopSet(args) => {
                self.loop_ticks = args.enabled.then_some((args.start_tick, args.end_tick));
            }
            Command::LoopClear(_) => self.loop_ticks = None,
            Command::AudioClipRemove(args) => {
                self.clip(&args.clip_id)?;
                self.clips.remove(&args.clip_id);
            }
            // Inaudible here: audio clips sit at sample positions, and a meter change does not
            // move any tick in time.
            Command::TempoMapSetMeter(_) => {}
            // Inaudible metadata, and patterns that nothing can place on the timeline yet.
            Command::MarkerAdd(_)
            | Command::MarkerMove(_)
            | Command::MarkerRename(_)
            | Command::MarkerRemove(_)
            | Command::SceneCreate(_)
            | Command::SceneRemove(_)
            | Command::SceneRename(_)
            | Command::SceneReorder(_)
            | Command::SlotClear(_)
            | Command::AutomationClear(_)
            // A new pattern plays nothing until a clip places it.
            | Command::PatternCreate(_) => {}
            // Edits that change what placed patterns or instruments play: the adapter takes the
            // whole project after them (`Adapter::wants_project`) instead of repeating the
            // model's rules here.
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
            | Command::TrackClone(_) => {
                return Err(unsupported(
                    "this edit without the project after it (`EngineControl::wants_project`)",
                ));
            }
            Command::SlotSet(args) => match args.content {
                SlotContent::Stop | SlotContent::NoChange => {}
                _ => return Err(unsupported("a session slot with a clip or pattern")),
            },
            Command::AudioClipFade(_) => return Err(unsupported("an audio clip fade")),
            Command::BusCreate(_) => return Err(unsupported("a bus")),
            Command::SendAdd(_) | Command::SendSet(_) | Command::SendRemove(_) => {
                return Err(unsupported("a send"));
            }
            Command::RouteConnect(_) | Command::RouteDisconnect(_) => {
                return Err(unsupported("custom routing"));
            }
            Command::FxAdd(_)
            | Command::FxMove(_)
            | Command::FxBypass(_)
            | Command::FxRemove(_)
            | Command::FxSetParam(_)
            | Command::FxSetParamValue(_) => return Err(unsupported("a plug-in insert")),
            Command::AutomationSetPoints(_) => return Err(unsupported("automation")),
            Command::SessionCapture(_) => return Err(unsupported("session capture")),
            // Anything new in the protocol is refused until someone maps it here.
            _ => return Err(unsupported("this command")),
        }
        Ok(())
    }

    /// O(log tracks + log assets) plus one file stat, or one read of a source file the adapter
    /// has not seen in its current state.
    fn insert_clip(&mut self, id: String, clip: ClipState, cx: &Context<'_>) -> Result<(), Error> {
        let track = self
            .tracks
            .get(&clip.track_id)
            .ok_or_else(|| error(ErrorCode::NotFound, "track not found"))?;
        if track.kind != TrackKind::Audio {
            return Err(error(
                ErrorCode::InvalidArgument,
                "audio clips require an audio track",
            ));
        }
        let asset = self
            .assets
            .get(&clip.asset_sha256)
            .ok_or_else(|| error(ErrorCode::NotFound, "asset not registered"))?;
        check_playable(&clip.asset_sha256, asset, cx)?;
        if clip.length_samples == 0
            || clip
                .offset_samples
                .checked_add(clip.length_samples)
                .is_none_or(|end| end > asset.frames)
            || clip.start_sample.checked_add(clip.length_samples).is_none()
        {
            return Err(error(
                ErrorCode::InvalidArgument,
                "audio clip exceeds source or timeline bounds",
            ));
        }
        self.clips.insert(id, clip);
        Ok(())
    }

    /// Parse a project snapshot (the session's serialized model) into the state the engine
    /// should hold. Refuses, with nothing changed, any project that uses something the adapter
    /// cannot make audible. O(snapshot size) plus one file stat per placed asset (a full read
    /// for a source the adapter has not seen in its current state).
    pub(crate) fn from_snapshot(snapshot: &Value, cx: &Context<'_>) -> Result<Self, Error> {
        let model = snapshot.as_object().ok_or_else(|| {
            error(
                ErrorCode::InvalidArgument,
                "project snapshot is not an object",
            )
        })?;
        for (key, value) in model {
            match key.as_str() {
                "tracks" | "assets" | "audioClips" | "tempoMap" | "loop" => {}
                // Played through `clips`, which `placed_patterns` reads with them.
                "patterns" | "clips" => {}
                // Inaudible metadata.
                "markers" | "sceneOrder" => {}
                "scenes" => check_scenes(value)?,
                "routes" => require_empty(value, "custom routing")?,
                "sends" => require_empty(value, "a send")?,
                "automationLanes" => require_empty(value, "automation")?,
                other => require_empty(value, &format!("the project field `{other}`"))?,
            }
        }
        let mut mirror = Self::fresh();
        mirror.tracks.clear();
        if let Some(tempo) = model.get("tempoMap") {
            mirror.tempo_map = TempoMap::deserialize(tempo)
                .map_err(|err| error(ErrorCode::InvalidArgument, err.to_string()))?;
        }
        for (id, track) in object(model.get("tracks"), "tracks")? {
            mirror.tracks.insert(id.clone(), parse_track(track)?);
        }
        if mirror
            .tracks
            .values()
            .filter(|track| track.kind == TrackKind::Master)
            .count()
            != 1
        {
            return Err(error(
                ErrorCode::InvalidArgument,
                "a project has exactly one master track",
            ));
        }
        for (sha256, asset) in object(model.get("assets"), "assets")? {
            mirror
                .assets
                .insert(sha256.clone(), parse_asset(asset, cx)?);
        }
        for (id, clip) in object(model.get("audioClips"), "audioClips")? {
            let clip = parse_clip(clip)?;
            mirror.insert_clip(id.clone(), clip, cx)?;
        }
        for track in mirror.tracks.values() {
            for sha256 in track.sampler.iter().flat_map(SamplerDefinition::assets) {
                let Some(asset) = mirror.assets.get(sha256) else {
                    return Err(error(
                        ErrorCode::NotFound,
                        format!("an instrument zone plays unregistered asset {sha256}"),
                    ));
                };
                check_scoped_sound(sha256, asset, cx)?;
            }
        }
        for pattern in xyn_control::placed_patterns(snapshot)? {
            match mirror.tracks.get(&pattern.track_id).map(|track| track.kind) {
                Some(TrackKind::Instrument) => {}
                Some(_) => {
                    return Err(unsupported(
                        "a pattern clip on a track that is not an instrument track",
                    ));
                }
                None => return Err(error(ErrorCode::NotFound, "pattern clip track not found")),
            }
            mirror.patterns.insert(pattern.clip_id.clone(), pattern);
        }
        mirror.derive_midi(cx.sample_rate)?;
        if let Some(region) = model.get("loop").filter(|value| !value.is_null()) {
            let region = xyn_protocol::LoopRegion::deserialize(region)
                .map_err(|err| error(ErrorCode::InvalidArgument, err.to_string()))?;
            mirror.loop_ticks = region
                .enabled
                .then_some((region.start_tick, region.end_tick));
        }
        Ok(mirror)
    }
}

/// The sampler plug-in reads any format it decodes, so a sound needs none of the WAV rules
/// below. A path that is not root-relative names the sound only when the file (in the open
/// bundle, or under the root for a legacy plain project) has its exact bytes. O(file bytes)
/// once per file version.
fn check_scoped_sound(sha256: &str, asset: &AssetState, cx: &Context<'_>) -> Result<(), Error> {
    if asset.scoped
        && !cx
            .sources
            .inspect(&asset.path)
            .is_ok_and(|inspected| inspected.sha256 == sha256)
    {
        if cx.bundle_root.is_some() {
            return Err(error(
                ErrorCode::LoadFailed,
                format!(
                    "{} is not the instrument sound {sha256} (missing, or other bytes)",
                    asset.path.display()
                ),
            ));
        }
        // No bundle is open, so the path belongs to some bundle the adapter was not told of.
        return Err(unsupported(
            "an instrument sound stored inside a project bundle",
        ));
    }
    Ok(())
}

/// The engine plays at the device rate. Maolan would resample the source, but the model's clip
/// offsets and lengths are source samples while the engine's are timeline samples, so the
/// first slice only places sources recorded at the device rate. The file must also still be
/// the registered bytes, and a WAV that Maolan streams with exact seeks (`crate::source`).
fn check_playable(sha256: &str, asset: &AssetState, cx: &Context<'_>) -> Result<(), Error> {
    let in_bundle = || unsupported("an asset stored inside a project bundle");
    if asset.scoped && cx.bundle_root.is_none() && !asset.path.is_file() {
        return Err(in_bundle());
    }
    let is_wav = asset
        .path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"));
    if !is_wav && !asset.needs_wav_link(sha256) {
        return Err(unsupported(&format!(
            "a source that is not a .wav file ({})",
            asset.path.display()
        )));
    }
    if asset.sample_rate != cx.sample_rate {
        return Err(unsupported(&format!(
            "a {} Hz source on a {} Hz engine (sample-rate conversion)",
            asset.sample_rate, cx.sample_rate
        )));
    }
    let inspected = match cx.sources.inspect(&asset.path) {
        Ok(inspected) => inspected,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(error(
                ErrorCode::NotFound,
                format!("asset file missing: {}", asset.path.display()),
            ));
        }
        Err(err) if err.kind() == std::io::ErrorKind::InvalidInput => {
            return Err(error(ErrorCode::InvalidArgument, err.to_string()));
        }
        Err(err) => {
            return Err(error(
                ErrorCode::IoError,
                format!("cannot read {}: {err}", asset.path.display()),
            ));
        }
    };
    if inspected.sha256 != sha256 {
        if asset.scoped && cx.bundle_root.is_none() {
            return Err(in_bundle());
        }
        return Err(error(
            ErrorCode::LoadFailed,
            format!(
                "{} changed since it was registered (its SHA-256 differs); register it again",
                asset.path.display()
            ),
        ));
    }
    let layout = match inspected.layout {
        Ok(layout) => layout,
        Err(WavProblem::Unreadable(why)) => {
            return Err(error(
                ErrorCode::LoadFailed,
                format!("{} is not a playable WAV file: {why}", asset.path.display()),
            ));
        }
        Err(WavProblem::Encoding(what)) => {
            return Err(unsupported(&format!("a WAV source encoded as {what}")));
        }
    };
    if layout.channels > 2 {
        return Err(unsupported(&format!(
            "a {}-channel source on a stereo track",
            layout.channels
        )));
    }
    if layout.sample_rate != asset.sample_rate || layout.frames != asset.frames {
        return Err(error(
            ErrorCode::InvalidArgument,
            format!(
                "{} holds {} frames at {} Hz, but was registered as {} frames at {} Hz",
                asset.path.display(),
                layout.frames,
                layout.sample_rate,
                asset.frames,
                asset.sample_rate
            ),
        ));
    }
    Ok(())
}

fn object<'a>(value: Option<&'a Value>, what: &str) -> Result<&'a Map<String, Value>, Error> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    match value {
        None => Ok(EMPTY.get_or_init(Map::new)),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(error(
            ErrorCode::InvalidArgument,
            format!("snapshot `{what}` is not an object"),
        )),
    }
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

fn require_empty(value: &Value, what: &str) -> Result<(), Error> {
    if is_empty(value) {
        Ok(())
    } else {
        Err(unsupported(what))
    }
}

/// Scenes are names until a slot holds something to launch.
fn check_scenes(scenes: &Value) -> Result<(), Error> {
    for scene in object(Some(scenes), "scenes")?.values() {
        let slots = scene.get("slots").map_or(Ok(None), |slots| {
            Ok::<_, Error>(Some(object(Some(slots), "scene slots")?))
        })?;
        for content in slots.into_iter().flat_map(Map::values) {
            let content = SlotContent::deserialize(content)
                .map_err(|err| error(ErrorCode::InvalidArgument, err.to_string()))?;
            if !matches!(content, SlotContent::Stop | SlotContent::NoChange) {
                return Err(unsupported("a session slot with a clip or pattern"));
            }
        }
    }
    Ok(())
}

/// Refuse a mixer control the engine cannot play yet before anything changes, so the session never
/// commits (and later fails to restore) a value the listener does not hear. Setting a control to
/// its neutral value is accepted; display-only fields (colour, order, row height, fold,
/// meter tap) change nothing audible and are accepted as they are.
fn refuse_unplayed_strip_fields(args: &xyn_protocol::TrackSet) -> Result<(), Error> {
    let audible = [
        (
            "busKind",
            args.bus_kind.is_some_and(|kind| !kind.is_default()),
        ),
        (
            "mainOutput",
            args.main_output
                .as_deref()
                .is_some_and(|out| out != "master"),
        ),
    ];
    match audible.iter().find(|(_, set)| *set) {
        Some((field, _)) => Err(unsupported(&format!("the track field `{field}`"))),
        None => Ok(()),
    }
}

/// Snapshot track fields that change nothing audible; restore accepts any value.
const DISPLAY_TRACK_FIELDS: &[&str] =
    &["colour", "displayOrder", "rowHeight", "folded", "meterTap"];

/// Snapshot track fields the engine cannot play yet, accepted only at their neutral value.
fn neutral_strip_field(key: &str, value: &Value) -> bool {
    match key {
        "busKind" => value.as_str() == Some("bus"),
        "mainOutput" => value.as_str() == Some("master"),
        _ => false,
    }
}

/// Fields of a snapshot track the adapter knows. Any other field is refused (not ignored), so a
/// new mixer control is mapped on purpose rather than silently dropped.
const TRACK_FIELDS: &[&str] = &[
    "kind",
    "name",
    "armed",
    "muted",
    "gainDb",
    "inputMonitor",
    "pan",
    "phaseInvert",
    "swapLR",
    "stereoSeparation",
    "fxOff",
    "solo",
    "soloSafe",
    "effects",
    "effectChain",
    "pluginId",
    "sampler",
    // The session's note that no host registry listed the descriptor; the adapter loads the
    // Xyn Sampler itself and reports a missing one when the load fails.
    "pluginMissing",
];

fn strip_range(field: &str, value: f32) -> Result<f32, Error> {
    if !(-1.0..=1.0).contains(&value) {
        return Err(error(
            ErrorCode::InvalidArgument,
            format!("{field} must be in [-1, 1]"),
        ));
    }
    Ok(value)
}

fn refuse_master_strip(
    pan: Option<f32>,
    phase: Option<bool>,
    swap: Option<bool>,
    separation: Option<f32>,
    fx_off: Option<bool>,
    solo: Option<bool>,
) -> Result<(), Error> {
    let fields = [
        ("pan", pan.is_some()),
        ("phaseInvert", phase == Some(true)),
        ("swapLR", swap == Some(true)),
        (
            "stereoSeparation",
            separation.is_some_and(|value| value != 0.0),
        ),
        ("fxOff", fx_off == Some(true)),
        ("solo", solo == Some(true)),
    ];
    if let Some((field, _)) = fields.into_iter().find(|(_, set)| *set) {
        return Err(unsupported(&format!(
            "the master field {field} (hardware output has gain and mute only)"
        )));
    }
    Ok(())
}

fn parse_track(track: &Value) -> Result<TrackState, Error> {
    let fields = object(Some(track), "track")?;
    if let Some(field) = fields.iter().find(|(key, value)| {
        !TRACK_FIELDS.contains(&key.as_str())
            && !DISPLAY_TRACK_FIELDS.contains(&key.as_str())
            && !neutral_strip_field(key, value)
            && !is_empty(value)
    }) {
        return Err(unsupported(&format!("the track field `{}`", field.0)));
    }
    require_empty(
        fields.get("effects").unwrap_or(&Value::Null),
        "a plug-in insert",
    )?;
    let kind = match fields.get("kind").and_then(Value::as_str) {
        Some("audio") => TrackKind::Audio,
        Some("master") => TrackKind::Master,
        Some("instrument") => {
            check_instrument_plugin(fields.get("pluginId").and_then(Value::as_str))?;
            TrackKind::Instrument
        }
        Some("bus") => return Err(unsupported("a bus")),
        _ => return Err(error(ErrorCode::InvalidArgument, "unknown track kind")),
    };
    let flag = |name| fields.get(name).and_then(Value::as_bool).unwrap_or(false);
    let strip_number = |name| {
        fields
            .get(name)
            .filter(|value| !value.is_null())
            .map(|value| {
                let number = value
                    .as_f64()
                    .filter(|number| (-1.0..=1.0).contains(number))
                    .ok_or_else(|| {
                        error(
                            ErrorCode::InvalidArgument,
                            format!("{name} must be in [-1, 1]"),
                        )
                    })?;
                Ok(number as f32)
            })
            .transpose()
    };
    let pan = strip_number("pan")?;
    let separation = strip_number("stereoSeparation")?;
    if kind == TrackKind::Master {
        refuse_master_strip(
            pan,
            Some(flag("phaseInvert")),
            Some(flag("swapLR")),
            separation,
            Some(flag("fxOff")),
            Some(flag("solo")),
        )?;
    }
    let gain_db = fields
        .get("gainDb")
        .and_then(Value::as_f64)
        .ok_or_else(|| error(ErrorCode::InvalidArgument, "track gain missing"))?
        as f32;
    if kind != TrackKind::Instrument
        && let Some(field) = ["pluginId", "sampler"]
            .iter()
            .find(|field| fields.get(**field).is_some_and(|value| !value.is_null()))
    {
        return Err(error(
            ErrorCode::InvalidArgument,
            format!("only an instrument track has `{field}`"),
        ));
    }
    let sampler = match fields.get("sampler") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let sampler = SamplerDefinition::deserialize(value)
                .map_err(|err| error(ErrorCode::InvalidArgument, err.to_string()))?;
            sampler
                .validate()
                .map_err(|why| error(ErrorCode::InvalidArgument, why))?;
            // The sampler plug-in reads every zone field (start offset, declick, effects,
            // modulation, filter, envelope delay and tension) and validates them when it loads.
            Some(sampler)
        }
    };
    let input_monitor = match fields.get("inputMonitor") {
        None | Some(Value::Null) => InputMonitor::Off,
        Some(mode) => InputMonitor::deserialize(mode)
            .map_err(|err| error(ErrorCode::InvalidArgument, format!("inputMonitor: {err}")))?,
    };
    if kind == TrackKind::Master && input_monitor != InputMonitor::Off {
        return Err(error(
            ErrorCode::InvalidArgument,
            "the master track has no input to monitor",
        ));
    }
    Ok(TrackState {
        kind,
        gain_db,
        pan,
        phase_invert: flag("phaseInvert"),
        swap_lr: flag("swapLR"),
        stereo_separation: separation.unwrap_or_default(),
        fx_off: flag("fxOff"),
        solo: flag("solo"),
        solo_safe: flag("soloSafe"),
        muted: flag("muted"),
        armed: flag("armed"),
        input_monitor,
        sampler,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SnapshotAsset {
    path: String,
    #[serde(default)]
    root_relative: bool,
    #[serde(default)]
    #[allow(dead_code)] // Provenance only; the engine reads `path`.
    original_path: Option<String>,
    sample_rate: u32,
    frames: u64,
}

fn parse_asset(asset: &Value, cx: &Context<'_>) -> Result<AssetState, Error> {
    let asset = SnapshotAsset::deserialize(asset)
        .map_err(|err| error(ErrorCode::InvalidArgument, err.to_string()))?;
    // Registered assets are root-relative. A path that is not lies inside the open bundle, or,
    // in a legacy plain project, under the root; `check_playable` and `check_scoped_sound` play
    // it only if the file there has the asset's exact bytes.
    let base = match cx.bundle_root {
        Some(bundle) if !asset.root_relative => bundle,
        _ => cx.asset_root,
    };
    Ok(AssetState {
        path: base.join(asset.path),
        sample_rate: asset.sample_rate,
        frames: asset.frames,
        scoped: !asset.root_relative,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SnapshotClip {
    track_id: String,
    asset_sha256: String,
    start_sample: u64,
    offset_samples: u64,
    length_samples: u64,
    fades: Option<AudioFades>,
}

fn parse_clip(clip: &Value) -> Result<ClipState, Error> {
    let clip = SnapshotClip::deserialize(clip)
        .map_err(|err| error(ErrorCode::InvalidArgument, err.to_string()))?;
    if clip.fades.is_some() {
        return Err(unsupported("an audio clip fade"));
    }
    Ok(ClipState {
        track_id: clip.track_id,
        asset_sha256: clip.asset_sha256,
        start_sample: clip.start_sample,
        offset_samples: clip.offset_samples,
        length_samples: clip.length_samples,
    })
}

/// An instrument track plays the Xyn Sampler, or nothing when it has no plug-in.
fn check_instrument_plugin(plugin_id: Option<&str>) -> Result<(), Error> {
    match plugin_id {
        None | Some(XYN_SAMPLER_PLUGIN_ID) => Ok(()),
        Some(other) => Err(unsupported(&format!(
            "the instrument plug-in `{other}` (only the Xyn Sampler)"
        ))),
    }
}

pub(crate) fn midi_path(dir: &Path, sha256: &str) -> PathBuf {
    dir.join(format!("{sha256}.mid"))
}

/// One placed pattern as a MIDI file and a sample range. The file carries the tempo map from
/// the clip's start, so Maolan times its notes as the timeline does (it rounds each event to
/// the nearest sample; `TempoMap::tick_to_sample` rounds down, so they agree to one sample).
/// O(events log events + tempo points).
pub(crate) fn midi_clip(
    pattern: &PlacedPattern,
    tempo: &TempoMap,
    rate: u32,
) -> Result<MidiClip, Error> {
    let beyond = || {
        error(
            ErrorCode::InvalidArgument,
            "pattern clip beyond the timeline",
        )
    };
    let end_tick = pattern
        .start_tick
        .checked_add(pattern.length_ticks)
        .ok_or_else(beyond)?;
    let start = tempo
        .tick_to_sample(pattern.start_tick, rate)
        .ok_or_else(beyond)?;
    let end = tempo.tick_to_sample(end_tick, rate).ok_or_else(beyond)?;
    if end <= start {
        return Err(error(ErrorCode::InvalidArgument, "pattern clip is empty"));
    }

    // Pair each note-off with the oldest open note of its key and channel, as a synth does.
    let mut open: BTreeMap<(u8, u8), VecDeque<(u32, u8)>> = BTreeMap::new();
    let mut notes = Vec::new();
    for event in &pattern.events {
        let key = (event.channel, event.key);
        if event.velocity > 0 {
            open.entry(key)
                .or_default()
                .push_back((event.tick, event.velocity));
        } else if let Some((on, velocity)) = open.get_mut(&key).and_then(VecDeque::pop_front) {
            notes.push(xyn_midi_file::Note {
                start: u64::from(on),
                length: u64::from(event.tick - on),
                channel: event.channel,
                pitch: event.key,
                velocity,
            });
        }
    }
    // A note still open at the end sounds to the end of the clip.
    for ((channel, pitch), ons) in open {
        for (on, velocity) in ons {
            notes.push(xyn_midi_file::Note {
                start: u64::from(on),
                length: u64::from(pattern.length_ticks - on),
                channel,
                pitch,
                velocity,
            });
        }
    }
    notes.retain(|note| note.length > 0);
    notes.sort_by_key(|note| (note.start, note.channel, note.pitch));

    let points: Vec<TempoPoint> = tempo.clone().into();
    let at_start = points
        .iter()
        .rev()
        .find(|point| point.tick <= pattern.start_tick)
        .unwrap_or(&points[0]);
    let tempos = std::iter::once(xyn_midi_file::Tempo {
        tick: 0,
        micros_per_quarter: at_start.micros_per_quarter,
    })
    .chain(
        points
            .iter()
            .filter(|point| point.tick > pattern.start_tick && point.tick < end_tick)
            .map(|point| xyn_midi_file::Tempo {
                tick: u64::from(point.tick - pattern.start_tick),
                micros_per_quarter: point.micros_per_quarter,
            }),
    )
    .collect();
    let bytes = xyn_midi_file::write(&[xyn_midi_file::Track {
        notes,
        tempos,
        meters: Vec::new(),
        end_tick: Some(u64::from(pattern.length_ticks)),
    }])
    .map_err(|err| {
        error(
            ErrorCode::InvalidArgument,
            format!("pattern clip MIDI: {err}"),
        )
    })?;
    Ok(MidiClip {
        track_id: pattern.track_id.clone(),
        start_sample: start,
        length_samples: end - start,
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        bytes: bytes.into(),
    })
}
