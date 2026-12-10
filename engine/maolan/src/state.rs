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
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use serde_json::{Map, Value};
use xyn_protocol::{AudioFades, Command, Error, ErrorCode, SlotContent, SourceTrackKind, TempoMap};

use crate::{
    backend::{ClipLoad, MASTER_OUTPUT},
    source::{Sources, WavProblem},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrackKind {
    Audio,
    /// The one master track; it maps onto the engine's hardware output.
    Master,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TrackState {
    pub(crate) kind: TrackKind,
    pub(crate) gain_db: f32,
    pub(crate) muted: bool,
    pub(crate) armed: bool,
}

impl TrackState {
    pub(crate) fn new(kind: TrackKind) -> Self {
        Self {
            kind,
            gain_db: 0.0,
            muted: false,
            armed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AssetState {
    /// Absolute path the engine reads.
    pub(crate) path: PathBuf,
    pub(crate) sample_rate: u32,
    pub(crate) frames: u64,
    /// The snapshot did not mark the path root-relative: it is inside a project bundle, or it
    /// comes from a plain project saved before assets were scoped (schema 10 and older), whose
    /// paths are root-relative too. Only the hash check can tell them apart (`check_playable`).
    pub(crate) scoped: bool,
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
            path: self.assets[&clip.asset_sha256].path.clone(),
            start: clip.start_sample,
            offset: clip.offset_samples,
            length: clip.length_samples,
        }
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
                if args.kind != SourceTrackKind::Audio {
                    return Err(unsupported(
                        "an instrument track (it needs the instrument plug-in boundary)",
                    ));
                }
                if self.tracks.contains_key(&args.track_id) {
                    return Err(error(ErrorCode::InvalidArgument, "track already exists"));
                }
                self.tracks
                    .insert(args.track_id.clone(), TrackState::new(TrackKind::Audio));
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
            }
            Command::TrackSet(args) => {
                let track = self.track_mut(&args.track_id)?;
                if track.kind == TrackKind::Master && args.arm == Some(true) {
                    return Err(error(
                        ErrorCode::InvalidArgument,
                        "the master track cannot be armed",
                    ));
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
            Command::TempoMapSet(args) => self.tempo_map = args.points.clone(),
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
            | Command::LoopClear(_)
            | Command::AutomationClear(_)
            | Command::PatternCreate(_)
            | Command::PatternSetSteps(_)
            | Command::PatternSetNotes(_)
            | Command::PatternDuplicate(_)
            | Command::NoteAdd(_)
            | Command::NoteRemove(_)
            | Command::NoteMove(_)
            | Command::NoteResize(_)
            | Command::NoteSetVelocity(_)
            | Command::NoteQuantize(_)
            | Command::NoteTranspose(_)
            | Command::NoteDuplicate(_) => {}
            Command::SlotSet(args) => match args.content {
                SlotContent::Stop | SlotContent::NoChange => {}
                _ => return Err(unsupported("a session slot with a clip or pattern")),
            },
            Command::AudioClipFade(_) => return Err(unsupported("an audio clip fade")),
            Command::ClipPlace(_) => return Err(unsupported("placing a pattern on the timeline")),
            Command::TrackClone(_) => return Err(unsupported("track cloning")),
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
            Command::LoopSet(_) => return Err(unsupported("loop playback")),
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
                "tracks" | "assets" | "audioClips" | "tempoMap" => {}
                // Inaudible metadata.
                "markers" | "sceneOrder" | "patterns" => {}
                "scenes" => check_scenes(value)?,
                "clips" => require_empty(value, "placing a pattern on the timeline")?,
                "routes" => require_empty(value, "custom routing")?,
                "sends" => require_empty(value, "a send")?,
                "automationLanes" => require_empty(value, "automation")?,
                "loop" => require_empty(value, "loop playback")?,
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
        Ok(mirror)
    }
}

/// The engine plays at the device rate. Maolan would resample the source, but the model's clip
/// offsets and lengths are source samples while the engine's are timeline samples, so the
/// first slice only places sources recorded at the device rate. The file must also still be
/// the registered bytes, and a WAV that Maolan streams with exact seeks (`crate::source`).
fn check_playable(sha256: &str, asset: &AssetState, cx: &Context<'_>) -> Result<(), Error> {
    let in_bundle = || unsupported("an asset stored inside a project bundle");
    if asset.scoped && !asset.path.is_file() {
        return Err(in_bundle());
    }
    let is_wav = asset
        .path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"));
    if !is_wav {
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
        if asset.scoped {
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

/// Fields of a snapshot track the adapter knows. Any other field is refused (not ignored), so a
/// new mixer control is mapped on purpose rather than silently dropped.
const TRACK_FIELDS: &[&str] = &[
    "kind",
    "name",
    "armed",
    "muted",
    "gainDb",
    "effects",
    "effectChain",
];

fn parse_track(track: &Value) -> Result<TrackState, Error> {
    let fields = object(Some(track), "track")?;
    if let Some(field) = fields
        .iter()
        .find(|(key, value)| !TRACK_FIELDS.contains(&key.as_str()) && !is_empty(value))
    {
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
            return Err(unsupported(
                "an instrument track (it needs the instrument plug-in boundary)",
            ));
        }
        Some("bus") => return Err(unsupported("a bus")),
        _ => return Err(error(ErrorCode::InvalidArgument, "unknown track kind")),
    };
    let gain_db = fields
        .get("gainDb")
        .and_then(Value::as_f64)
        .ok_or_else(|| error(ErrorCode::InvalidArgument, "track gain missing"))?
        as f32;
    let flag = |name| fields.get(name).and_then(Value::as_bool).unwrap_or(false);
    Ok(TrackState {
        kind,
        gain_db,
        muted: flag("muted"),
        armed: flag("armed"),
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
    // Registered assets are root-relative. A path that is not may live inside a project
    // bundle, whose location the engine interface does not carry yet; `check_playable` plays it
    // only if the file under the root has the asset's exact bytes (a legacy plain project).
    Ok(AssetState {
        path: cx.asset_root.join(asset.path),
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
