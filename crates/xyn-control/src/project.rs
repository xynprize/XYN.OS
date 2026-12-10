mod audio;
mod bundle;
pub(crate) use bundle::rooted_asset_path;
mod automation;
mod markers;
mod mixer;
mod mixer_fields;
use mixer_fields::*;
use xyn_protocol::MeterTap;
pub(crate) mod render;
mod scenes;
mod timeline;
pub(crate) use scenes::LaunchedSource;
pub(crate) use timeline::generated_note_id;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use xyn_model::GainDb;
use xyn_protocol::{
    BusKind, Command, Error, ErrorCode, FxAdd, FxSetParam, InputMonitor, InputPort, MAX_TRACKS,
    OutputPort, PluginInstance, RouteConnect, SendAdd, SourceTrackKind, TrackClone, TrackInput,
    TrackSet,
};

pub(crate) use xyn_protocol::MAX_LABEL_CHARS;

const MAX_EFFECTS_PER_TRACK: usize = 32;
const MAX_ROUTES: usize = 512;
pub(crate) const MAX_PARAMETERS_PER_EFFECT: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Project {
    tracks: BTreeMap<String, Track>,
    scenes: BTreeMap<String, scenes::Scene>,
    scene_order: Vec<String>,
    patterns: BTreeMap<String, timeline::Pattern>,
    clips: BTreeMap<String, timeline::Clip>,
    routes: BTreeMap<String, RouteConnect>,
    sends: BTreeMap<String, SendAdd>,
    assets: BTreeMap<String, audio::Asset>,
    audio_clips: BTreeMap<String, audio::AudioClip>,
    tempo_map: xyn_protocol::TempoMap,
    #[serde(default, rename = "loop", skip_serializing_if = "Option::is_none")]
    loop_region: Option<xyn_protocol::LoopRegion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    markers: Vec<xyn_protocol::Marker>,
    automation_lanes: BTreeMap<String, automation::Lane>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Track {
    kind: TrackKind,
    name: String,
    armed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    muted: bool,
    gain_db: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    solo: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    solo_safe: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pan: Option<f32>,
    #[serde(default, skip_serializing_if = "InputMonitor::is_default")]
    input_monitor: InputMonitor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input: Option<TrackInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    colour: Option<String>,
    #[serde(default, skip_serializing_if = "automatic_order")]
    display_order: i32,
    #[serde(default = "default_row_height", skip_serializing_if = "default_height")]
    row_height: u16,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    folded: bool,
    #[serde(default, skip_serializing_if = "BusKind::is_default")]
    bus_kind: BusKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    main_output: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    phase_invert: bool,
    #[serde(default, rename = "swapLR", skip_serializing_if = "std::ops::Not::not")]
    swap_lr: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    stereo_separation: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    fx_off: bool,
    #[serde(default, skip_serializing_if = "MeterTap::is_default")]
    meter_tap: MeterTap,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plugin_id: Option<String>,
    #[serde(skip)]
    plugin_missing: bool,
    /// What an instrument track sounds like (Xyn Sampler zones). Absent: silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sampler: Option<xyn_protocol::SamplerDefinition>,
    effects: BTreeMap<String, Effect>,
    effect_chain: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum TrackKind {
    Audio,
    Instrument,
    Bus,
    Master,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            tracks: BTreeMap::from([(
                mixer::DEFAULT_MASTER_ID.into(),
                Track::new("Master", TrackKind::Master),
            )]),
            scenes: BTreeMap::new(),
            scene_order: Vec::new(),
            patterns: BTreeMap::new(),
            clips: BTreeMap::new(),
            routes: BTreeMap::new(),
            sends: BTreeMap::new(),
            assets: BTreeMap::new(),
            audio_clips: BTreeMap::new(),
            tempo_map: xyn_protocol::TempoMap::default(),
            loop_region: None,
            markers: Vec::new(),
            automation_lanes: BTreeMap::new(),
        }
    }
}

impl From<SourceTrackKind> for TrackKind {
    fn from(kind: SourceTrackKind) -> Self {
        match kind {
            SourceTrackKind::Audio => Self::Audio,
            SourceTrackKind::Instrument => Self::Instrument,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Effect {
    plugin_id: String,
    bypass: bool,
    #[serde(default = "unity_mix", skip_serializing_if = "is_unity_mix")]
    mix: f32,
    #[serde(skip)]
    missing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state_ref: Option<serde_json::Value>,
    parameters: BTreeMap<String, f32>,
}

pub(crate) fn error(code: ErrorCode, message: impl Into<String>) -> Error {
    Error {
        code,
        message: message.into(),
        cycle_path: Vec::new(),
    }
}

fn invalid(message: &str) -> Error {
    error(ErrorCode::InvalidArgument, message)
}

pub(crate) fn validate_label(label: &str) -> Result<(), Error> {
    if label.trim().is_empty()
        || label.chars().count() > MAX_LABEL_CHARS
        || label.chars().any(char::is_control)
    {
        return Err(invalid(
            "expected a nonempty label of at most 128 characters without control characters",
        ));
    }
    Ok(())
}

fn validate_id(id: &str) -> Result<(), Error> {
    if id.len() != 36
        || !id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            }
        })
    {
        return Err(invalid("expected a canonical lowercase UUID"));
    }
    Ok(())
}

fn require_space(count: usize, limit: usize) -> Result<(), Error> {
    if count >= limit {
        return Err(error(ErrorCode::ResourceLimit, "project capacity reached"));
    }
    Ok(())
}

impl Project {
    /// O(log tracks). Absent IDs cannot receive meter readings.
    pub(crate) fn track_meter_tap(&self, id: &str) -> Option<MeterTap> {
        self.tracks.get(id).map(|track| track.meter_tap)
    }

    /// O(tracks) to find the validated project's single master.
    pub(crate) fn master_track_id(&self) -> &str {
        self.tracks
            .iter()
            .find(|(_, track)| track.kind == TrackKind::Master)
            .expect("validated project has a master")
            .0
    }

    /// O(tracks) in the worst case, on the control thread.
    pub(crate) fn tempo_map(&self) -> &xyn_protocol::TempoMap {
        &self.tempo_map
    }

    pub(crate) fn track_name(&self, id: &str) -> Option<&str> {
        self.tracks.get(id).map(|track| track.name.as_str())
    }

    pub(crate) fn has_armed_track(&self) -> bool {
        self.tracks.values().any(|track| track.armed)
    }

    /// Stage a validated mutation on the control thread. Effect chain edits take
    /// O(effects) time, plus O(routes) to check removal or O(tracks log effects)
    /// to check instance uniqueness on insertion. Route cycle detection takes
    /// O((tracks + routes) log tracks) time and O(tracks + routes) temporary space.
    pub(crate) fn apply(&mut self, command: &Command) -> Result<(), Error> {
        match command {
            Command::RecallStatus(_)
            | Command::RecallTimeline(_)
            | Command::TraceGraph(_)
            | Command::PatchDestinations(_)
            | Command::PluginList(_)
            | Command::RecallExport(_)
            | Command::RecallSendToSampler(_)
            | Command::PluginScan(_)
            | Command::EngineStatus(_)
            | Command::EngineRestart(_)
            | Command::RenderExport(_)
            | Command::RenderStems(_)
            | Command::RenderCancel(_)
            | Command::ProjectGet(_)
            | Command::EventsSubscribe(_)
            | Command::SessionRestrict(_)
            | Command::LaunchSlot(_)
            | Command::LaunchScene(_)
            | Command::StopTrack(_)
            | Command::StopAll(_)
            | Command::BackToArrangement(_)
            | Command::SessionGet(_)
            | Command::SessionCapture(_)
            | Command::NotesInRange(_)
            | Command::ProjectSaveAs(_)
            | Command::ProjectSnapshotCreate(_)
            | Command::ProjectSnapshotList(_)
            | Command::ProjectSnapshotRestore(_)
            | Command::ProjectAudit(_)
            | Command::ProjectPreview(_)
            | Command::ProjectNew(_)
            | Command::MixerLatency(_)
            | Command::ProjectSave(_)
            | Command::ProjectOpen(_)
            | Command::ProjectUndo(_)
            | Command::ProjectRedo(_)
            | Command::ProjectTransaction(_)
            | Command::FxParameters(_)
            | Command::TransportPlay(_)
            | Command::TransportStop(_)
            | Command::TransportRecord(_)
            | Command::TransportSeek(_)
            | Command::TransportSetTempo(_)
            | Command::TransportSetPlayMode(_) => {}
            Command::TrackCreate(args) => {
                let kind = args.kind.into();
                validate_instrument_plugin(kind, args.plugin_id.as_deref())?;
                self.add_track(&args.track_id, &args.name, kind)?;
                let track = self.track_mut(&args.track_id)?;
                track.set_colour(&args.colour)?;
                track.display_order = args.display_order.unwrap_or_default();
                track.plugin_id.clone_from(&args.plugin_id);
            }
            Command::BusCreate(args) => {
                self.add_track(&args.track_id, &args.name, TrackKind::Bus)?;
                let bus = self.track_mut(&args.track_id)?;
                bus.bus_kind = args.kind;
                bus.solo_safe = args.solo_safe;
            }
            Command::SendAdd(args) => self.add_send(args)?,
            Command::SendSet(args) => self.set_send(args)?,
            Command::SendRemove(args) => {
                if self.sends.remove(&args.send_id).is_none() {
                    return Err(error(ErrorCode::NotFound, "send not found"));
                }
            }
            Command::TrackClone(args) => self.clone_track(args)?,
            Command::TrackReorder(args) => self.reorder_tracks(&args.track_ids)?,
            Command::TrackSetInput(args) => {
                self.track_mut(&args.track_id)?.set_input(args.input)?
            }
            Command::TrackRemove(args) => {
                if self.track_mut(&args.track_id)?.kind == TrackKind::Master {
                    return Err(invalid("the master track cannot be removed"));
                }
                if self.sends.values().any(|send| {
                    send.source_track_id == args.track_id || send.target_bus_id == args.track_id
                }) {
                    return Err(invalid(
                        "remove incoming and outgoing sends before removing the track",
                    ));
                }
                if self.routes.values().any(|route| destination_track(&route.destination) == args.track_id
                    || matches!(&route.source, OutputPort::Track { track_id, .. } if track_id == &args.track_id))
                {
                    return Err(invalid("disconnect incoming and outgoing routes before removing the track"));
                }
                if self
                    .tracks
                    .values()
                    .any(|track| track.main_output.as_deref() == Some(&args.track_id))
                {
                    return Err(invalid(
                        "route tracks away from this main output before removal",
                    ));
                }
                self.remove_session_track(&args.track_id)?;
                self.tracks.remove(&args.track_id);
                self.remove_track_lanes(&args.track_id);
                self.clips.retain(|_, clip| clip.track_id != args.track_id);
                self.audio_clips
                    .retain(|_, clip| clip.track_id != args.track_id);
            }
            Command::TrackSet(args) => {
                if let Some(gesture) = &args.gesture_id {
                    validate_label(gesture)?;
                    if args.arm.is_some() || args.muted.is_some() || args.has_mixer_fields() {
                        return Err(invalid("gain gestures can only change gainDb"));
                    }
                }
                if args.arm.is_none()
                    && args.gain_db.is_none()
                    && args.muted.is_none()
                    && !args.has_mixer_fields()
                {
                    return Err(invalid("supply at least one track field"));
                }
                if let Some(output) = &args.main_output {
                    self.set_main_output(&args.track_id, output)?;
                }
                let track = self.track_mut(&args.track_id)?;
                track.apply_mixer_fields(args)?;
                if let Some(gain) = args.gain_db {
                    track.gain_db = GainDb::new(gain)
                        .map_err(|err| invalid(&err.to_string()))?
                        .db();
                }
                if let Some(muted) = args.muted {
                    track.muted = muted;
                }
                if let Some(armed) = args.arm {
                    if armed && matches!(track.kind, TrackKind::Bus | TrackKind::Master) {
                        return Err(invalid("only audio and instrument tracks can be armed"));
                    }
                    track.armed = armed;
                }
            }
            Command::FxAdd(args) => {
                validate_id(&args.instance_id)?;
                validate_label(&args.plugin_id)?;
                if self
                    .tracks
                    .values()
                    .any(|track| track.effects.contains_key(&args.instance_id))
                {
                    return Err(invalid("plugin instance ID already exists"));
                }
                let mix = check_mix(args.mix.unwrap_or_else(unity_mix))?;
                let track = self.track_mut(&args.track_id)?;
                require_space(track.effects.len(), MAX_EFFECTS_PER_TRACK)?;
                let slot = args.slot.map_or(track.effect_chain.len(), usize::from);
                if slot > track.effect_chain.len() {
                    return Err(invalid("effect insertion slot is out of range"));
                }
                track.effect_chain.insert(slot, args.instance_id.clone());
                track.effects.insert(
                    args.instance_id.clone(),
                    Effect {
                        plugin_id: args.plugin_id.clone(),
                        missing: false,
                        state_ref: None,
                        bypass: false,
                        mix,
                        parameters: BTreeMap::new(),
                    },
                );
            }
            Command::FxMove(args) => {
                let chain = &mut self.track_mut(&args.track_id)?.effect_chain;
                let previous = chain
                    .iter()
                    .position(|id| id == &args.instance_id)
                    .ok_or_else(|| {
                        error(ErrorCode::NotFound, "plugin instance not found on track")
                    })?;
                let slot = usize::from(args.slot);
                if slot >= chain.len() {
                    return Err(invalid("effect destination slot is out of range"));
                }
                let instance = chain.remove(previous);
                chain.insert(slot, instance);
            }
            Command::FxSetMix(args) => {
                self.require_available_plugin(&args.track_id, &args.instance_id)?;
                let mix = check_mix(args.mix)?;
                self.track_mut(&args.track_id)?
                    .effect_mut(&args.instance_id)?
                    .mix = mix;
            }
            Command::FxBypass(args) => {
                if !args.bypass {
                    self.require_available_plugin(&args.track_id, &args.instance_id)?;
                }
                self.track_mut(&args.track_id)?
                    .effect_mut(&args.instance_id)?
                    .bypass = args.bypass;
            }
            Command::FxRemove(args) => {
                self.require_instance(args)?;
                if self.routes.values().any(|route| match &route.destination {
                    InputPort::Plugin { instance_id, .. }
                    | InputPort::Sidechain { instance_id, .. } => instance_id == &args.instance_id,
                    InputPort::Track { .. } => false,
                }) {
                    return Err(invalid(
                        "disconnect the plugin input routes before removing the instance",
                    ));
                }
                let track = self.track_mut(&args.track_id)?;
                track.effects.remove(&args.instance_id);
                track.effect_chain.retain(|id| id != &args.instance_id);
                self.remove_instance_lanes(&args.instance_id);
            }
            Command::FxSetParamValue(_) => {
                return Err(error(
                    ErrorCode::Unsupported,
                    "display parameter values must be normalized before applying",
                ));
            }
            Command::FxSetParam(args) => {
                self.require_available_plugin(&args.track_id, &args.instance_id)?;
                validate_label(&args.parameter_id)?;
                if let Some(gesture) = &args.gesture_id {
                    validate_label(gesture)?;
                }
                if !(0.0..=1.0).contains(&args.value) {
                    return Err(invalid("parameter value must be in 0–1"));
                }
                let effect = self
                    .track_mut(&args.track_id)?
                    .effect_mut(&args.instance_id)?;
                if !effect.parameters.contains_key(&args.parameter_id) {
                    require_space(effect.parameters.len(), MAX_PARAMETERS_PER_EFFECT)?;
                }
                effect
                    .parameters
                    .insert(args.parameter_id.clone(), args.value);
            }
            Command::RouteConnect(route) => {
                self.validate_route(route)?;
                self.routes.insert(route.route_id.clone(), route.clone());
            }
            Command::PatternCreate(args) => self.create_pattern(args)?,
            Command::PatternSetSteps(args) => self.set_pattern_steps(args)?,
            Command::PatternSetNotes(args) => self.set_pattern_notes(args)?,
            Command::NoteAdd(_)
            | Command::NoteRemove(_)
            | Command::NoteMove(_)
            | Command::NoteResize(_)
            | Command::NoteSetVelocity(_)
            | Command::NoteQuantize(_)
            | Command::NoteTranspose(_)
            | Command::NoteDuplicate(_) => self.edit_notes(command)?,
            Command::SceneCreate(_)
            | Command::SceneRemove(_)
            | Command::SceneRename(_)
            | Command::SceneReorder(_)
            | Command::SlotSet(_)
            | Command::SlotClear(_) => self.edit_scene(command)?,
            Command::PatternDuplicate(args) => self.duplicate_pattern(args)?,
            Command::ClipPlace(args) => self.place_clip(args)?,
            Command::InstrumentSet(args) => {
                self.set_instrument(&args.track_id, args.sampler.clone())?;
            }
            Command::InstrumentSetSample(args) => self.set_instrument(
                &args.track_id,
                Some(xyn_protocol::SamplerDefinition {
                    zones: vec![xyn_protocol::InstrumentZone::whole(args.asset.clone())],
                }),
            )?,
            Command::ClipMove(args) => self.move_pattern_clip(args)?,
            Command::ClipResize(args) => self.resize_pattern_clip(args)?,
            Command::ClipRemove(args) => self.remove_pattern_clip(&args.clip_id)?,
            Command::AssetRegister(args) => self.register_asset(args)?,
            Command::AudioClipPlace(args) => self.place_audio(args)?,
            Command::AudioClipMove(args) => self.move_audio_clip(args)?,
            Command::AudioClipRemove(args) => self.remove_audio(&args.clip_id)?,
            Command::AudioClipTrim(args) => self.trim_audio(args)?,
            Command::AudioClipSplit(args) => self.split_audio(args)?,
            Command::AudioClipFade(args) => self.fade_audio(args)?,
            Command::AutomationSetPoints(args) => {
                if let xyn_protocol::AutomationTarget::PluginParameter {
                    track_id,
                    instance_id,
                    ..
                } = &args.target
                {
                    self.require_available_plugin(track_id, instance_id)?;
                }
                self.set_automation(args)?;
            }
            Command::AutomationClear(args) => self.clear_automation(&args.target)?,
            Command::LoopSet(args) => self.set_loop(args.clone())?,
            Command::LoopClear(_) => self.loop_region = None,
            Command::MarkerAdd(_)
            | Command::MarkerMove(_)
            | Command::MarkerRename(_)
            | Command::MarkerRemove(_) => self.edit_marker(command)?,
            Command::TempoMapSetMeter(args) => {
                self.tempo_map = self.tempo_map.with_meter(args).map_err(invalid)?;
            }
            Command::TempoMapSet(args) => {
                self.tempo_map.clone_from(&args.points);
                self.validate_clip_ranges(None)?;
            }
            Command::RouteDisconnect(args) => {
                if self.routes.remove(&args.route_id).is_none() {
                    return Err(error(ErrorCode::NotFound, "route not found"));
                }
            }
        }
        Ok(())
    }

    /// Register a validated track in O(log tracks).
    fn add_track(&mut self, id: &str, name: &str, kind: TrackKind) -> Result<(), Error> {
        validate_id(id)?;
        validate_label(name)?;
        if self.tracks.contains_key(id) {
            return Err(invalid("track ID already exists"));
        }
        require_space(self.tracks.len(), MAX_TRACKS + 1)?;
        self.tracks.insert(id.into(), Track::new(name, kind));
        Ok(())
    }

    /// O(effects + routes) to select source data, plus the cost of adding each
    /// copied effect and validating each outgoing route on the staged project.
    fn clone_track(&mut self, args: &TrackClone) -> Result<(), Error> {
        let source = self
            .tracks
            .get(&args.source_track_id)
            .ok_or_else(|| error(ErrorCode::NotFound, "source track not found"))?;
        if source.kind == TrackKind::Master {
            return Err(invalid("the master track cannot be cloned"));
        }
        let kind = source.kind;
        let exclusions: BTreeSet<_> = args.except_instance_ids.iter().collect();
        if exclusions.len() != args.except_instance_ids.len()
            || exclusions
                .iter()
                .any(|id| !source.effects.contains_key(*id))
        {
            return Err(invalid("exclusions must identify distinct source effects"));
        }
        let retained = source
            .effect_chain
            .iter()
            .filter(|id| !exclusions.contains(id));
        if args.instance_ids.len() != source.effects.len() - exclusions.len() {
            return Err(invalid("supply one new instance ID per retained effect"));
        }
        let mut effects = Vec::new();
        for id in retained {
            let new_id = args
                .instance_ids
                .get(id)
                .ok_or_else(|| invalid("retained effect has no new instance ID"))?;
            validate_id(new_id)?;
            effects.push((new_id.clone(), source.effects[id].clone()));
        }

        let mut outgoing = Vec::new();
        for route in self.routes.values() {
            if let OutputPort::Track { track_id, channel } = &route.source
                && track_id == &args.source_track_id
            {
                let route_id = args
                    .route_ids
                    .get(&route.route_id)
                    .ok_or_else(|| invalid("outgoing route has no new route ID"))?;
                outgoing.push(RouteConnect {
                    route_id: route_id.clone(),
                    source: OutputPort::Track {
                        track_id: args.new_track_id.clone(),
                        channel: *channel,
                    },
                    destination: route.destination.clone(),
                });
            }
        }
        if outgoing.len() != args.route_ids.len() {
            return Err(invalid("supply new route IDs only for outgoing routes"));
        }

        let settings = TrackSet {
            arm: None,
            ..source.mixer_edit(args.new_track_id.clone())
        };
        let main = source.main_output.clone();
        let name = args.name.as_ref().unwrap_or(&source.name).clone();
        let plugin_id = source.plugin_id.clone();
        let plugin_missing = source.plugin_missing;
        let sampler = source.sampler.clone();
        let input = source.input;
        self.add_track(&args.new_track_id, &name, kind)?;
        let clone = self.track_mut(&args.new_track_id)?;
        clone.plugin_id = plugin_id;
        clone.plugin_missing = plugin_missing;
        clone.sampler = sampler;
        clone.input = input;
        for (id, effect) in effects {
            self.apply(&Command::FxAdd(xyn_protocol::FxAdd {
                track_id: args.new_track_id.clone(),
                instance_id: id.clone(),
                plugin_id: effect.plugin_id.clone(),
                slot: None,
                mix: Some(effect.mix),
            }))?;
            *self.track_mut(&args.new_track_id)?.effect_mut(&id)? = effect;
        }
        self.apply(&Command::TrackSet(settings))?;
        if let Some(target) = main {
            self.set_main_output(&args.new_track_id, &target)?;
        }
        self.copy_automation(
            &args.source_track_id,
            &args.new_track_id,
            &args.instance_ids,
        )?;
        for route in outgoing {
            self.apply(&Command::RouteConnect(route))?;
        }
        Ok(())
    }

    /// Validate a checkpoint through the live edit rules, in O(model size + the
    /// sum of edit validation costs). Routes are checked after tracks and effects.
    pub(crate) fn validate_checkpoint(self) -> Result<Self, Error> {
        if self
            .tracks
            .values()
            .filter(|track| track.kind == TrackKind::Master)
            .count()
            != 1
        {
            return Err(invalid("project must contain exactly one master track"));
        }
        let mut checked = Self::default();
        checked.tracks.clear();
        let mut main_outputs = Vec::new();
        let mut samplers = Vec::new();
        for (track_id, track) in self.tracks {
            if let Some(sampler) = track.sampler.clone() {
                samplers.push((track_id.clone(), sampler));
            }
            validate_instrument_plugin(track.kind, track.plugin_id.as_deref())?;
            checked.add_track(&track_id, &track.name, track.kind)?;
            checked.apply(&Command::TrackSet(track.mixer_edit(track_id.clone())))?;
            let restored = checked.track_mut(&track_id)?;
            restored.plugin_id = track.plugin_id;
            if track.input.is_some() {
                restored.set_input(track.input)?;
            }
            if let Some(target) = track.main_output {
                main_outputs.push((track_id.clone(), target));
            }
            let mut effects = track.effects;
            for instance_id in track.effect_chain {
                let effect = effects.remove(&instance_id).ok_or_else(|| {
                    invalid("effect chain contains a duplicate or unknown instance")
                })?;
                checked.apply(&Command::FxAdd(FxAdd {
                    track_id: track_id.clone(),
                    instance_id: instance_id.clone(),
                    plugin_id: effect.plugin_id,
                    slot: None,
                    mix: Some(effect.mix),
                }))?;
                for (parameter_id, value) in effect.parameters {
                    checked.apply(&Command::FxSetParam(FxSetParam {
                        track_id: track_id.clone(),
                        instance_id: instance_id.clone(),
                        parameter_id,
                        value,
                        gesture_id: None,
                    }))?;
                }
                let restored = checked.track_mut(&track_id)?.effect_mut(&instance_id)?;
                restored.bypass = effect.bypass;
                restored.state_ref = effect.state_ref;
            }
            if !effects.is_empty() {
                return Err(invalid("effect is missing from the checkpoint chain"));
            }
        }
        for (track, target) in main_outputs {
            checked.set_main_output(&track, &target)?;
        }
        for (key, route) in self.routes {
            if key != route.route_id {
                return Err(invalid("route key does not match its ID"));
            }
            checked.apply(&Command::RouteConnect(route))?;
        }
        for (key, send) in self.sends {
            if key != send.send_id {
                return Err(invalid("send key does not match its ID"));
            }
            checked.add_send(&send)?;
        }
        checked.tempo_map = self.tempo_map;
        if let Some(region) = self.loop_region {
            checked.set_loop(region)?;
        }
        for marker in self.markers {
            checked.add_marker(marker)?;
        }
        checked.restore_timeline(self.patterns, self.clips)?;
        checked.restore_audio(self.assets, self.audio_clips)?;
        // After the assets, which the zones name.
        for (track_id, sampler) in samplers {
            checked.set_instrument(&track_id, Some(sampler))?;
        }
        checked.restore_automation(self.automation_lanes)?;
        checked.restore_scenes(self.scenes, self.scene_order)?;
        Ok(checked)
    }

    pub(crate) fn require_instance(&self, instance: &PluginInstance) -> Result<(), Error> {
        self.plugin_id(&instance.track_id, &instance.instance_id)
            .map(|_| ())
    }

    /// Resolve the owning track and instance in O(log tracks + log effects).
    pub(crate) fn plugin_id(&self, track_id: &str, instance_id: &str) -> Result<&str, Error> {
        self.tracks
            .get(track_id)
            .and_then(|track| track.effects.get(instance_id))
            .map(|effect| effect.plugin_id.as_str())
            .ok_or_else(|| error(ErrorCode::NotFound, "plugin instance not found on track"))
    }

    fn track_mut(&mut self, id: &str) -> Result<&mut Track, Error> {
        self.tracks
            .get_mut(id)
            .ok_or_else(|| error(ErrorCode::NotFound, "track not found"))
    }

    fn validate_route(&self, route: &RouteConnect) -> Result<(), Error> {
        validate_id(&route.route_id)?;
        require_space(self.routes.len(), MAX_ROUTES)?;
        if self.routes.contains_key(&route.route_id)
            || self.routes.values().any(|existing| {
                existing.source == route.source && existing.destination == route.destination
            })
        {
            return Err(invalid("route already exists"));
        }
        let destination = destination_track(&route.destination);
        let track = self
            .tracks
            .get(destination)
            .ok_or_else(|| error(ErrorCode::NotFound, "destination track not found"))?;
        if let InputPort::Plugin { instance_id, .. } | InputPort::Sidechain { instance_id, .. } =
            &route.destination
            && !track.effects.contains_key(instance_id)
        {
            return Err(error(
                ErrorCode::NotFound,
                "destination plugin instance not found on track",
            ));
        }
        match &route.source {
            OutputPort::Device { device_id, .. } => validate_label(device_id),
            OutputPort::Track { track_id, .. } => {
                self.validate_source(track_id)?;
                self.reject_cycle(track_id, destination, None)
            }
        }
    }
}

impl Track {
    fn new(name: &str, kind: TrackKind) -> Self {
        Self {
            kind,
            name: name.into(),
            armed: false,
            muted: false,
            gain_db: GainDb::UNITY.db(),
            solo: false,
            solo_safe: false,
            pan: None,
            input_monitor: InputMonitor::Off,
            input: None,
            colour: None,
            display_order: 0,
            row_height: DEFAULT_ROW_HEIGHT,
            folded: false,
            bus_kind: BusKind::Bus,
            main_output: None,
            phase_invert: false,
            swap_lr: false,
            stereo_separation: 0.0,
            fx_off: false,
            meter_tap: MeterTap::PostFader,
            plugin_id: None,
            plugin_missing: false,
            sampler: None,
            effects: BTreeMap::new(),
            effect_chain: Vec::new(),
        }
    }

    fn effect_mut(&mut self, id: &str) -> Result<&mut Effect, Error> {
        self.effects
            .get_mut(id)
            .ok_or_else(|| error(ErrorCode::NotFound, "plugin instance not found on track"))
    }
}

/// The instrument plug-in the sampler definition is for (Xyn Sampler's CLAP ID).
pub(crate) const XYN_SAMPLER_PLUGIN_ID: &str = "org.xynos.sampler";

impl Project {
    /// O(zones × log assets). Set, replace (`Some`) or clear (`None`) an instrument track's
    /// sampler. Refused on other track kinds and on an instrument that names another plug-in.
    fn set_instrument(
        &mut self,
        track_id: &str,
        sampler: Option<xyn_protocol::SamplerDefinition>,
    ) -> Result<(), Error> {
        let track = self
            .tracks
            .get(track_id)
            .ok_or_else(|| error(ErrorCode::NotFound, "track not found"))?;
        if track.kind != TrackKind::Instrument {
            return Err(error(
                ErrorCode::Unsupported,
                "only instrument tracks have a sampler",
            ));
        }
        if let Some(plugin) = track.plugin_id.as_deref()
            && plugin != XYN_SAMPLER_PLUGIN_ID
        {
            return Err(error(
                ErrorCode::Unsupported,
                format!("this instrument track plays {plugin}, not the Xyn Sampler"),
            ));
        }
        if let Some(definition) = &sampler {
            definition.validate().map_err(invalid)?;
            for hash in definition.assets() {
                if !self.assets.contains_key(hash) {
                    return Err(error(
                        ErrorCode::NotFound,
                        format!("sampler asset {hash} is not registered"),
                    ));
                }
            }
        }
        self.track_mut(track_id)?.sampler = sampler;
        Ok(())
    }

    /// O(log patterns + log tracks). Pattern mode plays a pattern on an instrument track.
    pub(crate) fn check_pattern_preview(
        &self,
        pattern_id: &str,
        track_id: &str,
    ) -> Result<(), Error> {
        if !self.patterns.contains_key(pattern_id) {
            return Err(error(ErrorCode::NotFound, "pattern not found"));
        }
        match self.tracks.get(track_id) {
            None => Err(error(ErrorCode::NotFound, "track not found")),
            Some(track) if track.kind != TrackKind::Instrument => Err(invalid(
                "pattern mode plays a pattern on an instrument track",
            )),
            Some(_) => Ok(()),
        }
    }

    /// O(log tracks). The saved sampler of an instrument track, if it has one.
    pub(crate) fn instrument(&self, track_id: &str) -> Option<&xyn_protocol::SamplerDefinition> {
        self.tracks.get(track_id)?.sampler.as_ref()
    }
}

fn validate_instrument_plugin(kind: TrackKind, plugin_id: Option<&str>) -> Result<(), Error> {
    if let Some(plugin_id) = plugin_id {
        if kind != TrackKind::Instrument {
            return Err(invalid("pluginId requires an instrument track"));
        }
        validate_label(plugin_id)?;
    }
    Ok(())
}

fn destination_track(port: &InputPort) -> &str {
    match port {
        InputPort::Track { track_id, .. }
        | InputPort::Plugin { track_id, .. }
        | InputPort::Sidechain { track_id, .. } => track_id,
    }
}
