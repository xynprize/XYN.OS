use crate::{
    AssetRegister, AudioClipFade, AudioClipPlace, AudioClipRemove, AudioClipSplit, AudioClipTrim,
    AutomationClear, AutomationSetPoints, Capability, Error, ErrorCode, PlayMode, RenderCancel,
    RenderRequest, Request, Restrict, Subscribe, TempoMapSet, TransportCommand, TransportSeek,
    TransportSetTempo,
};
use crate::{
    BackToArrangement, LaunchScene, LaunchSlot, SceneCreate, SceneRemove, SceneRename,
    SceneReorder, SessionCapture, SessionGet, SlotClear, SlotSet, StopAll, StopTrack,
};
use crate::{InstrumentSet, InstrumentSetSample};
use crate::{LibraryPage, PatchDestinations, PluginScan, RecallQuery, RecallSave};
use crate::{LoopRegion, Marker, MarkerMove, MarkerRemove, MarkerRename, MeterEdit};
use crate::{
    NoteAdd, NoteDuplicate, NoteMove, NoteQuantize, NoteRemove, NoteResize, NoteSetVelocity,
    NoteTranspose, NotesInRange, PatternDuplicate,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Total non-master tracks in one project, including buses and returns.
pub const MAX_TRACKS: usize = 128;

macro_rules! routes {
    ($($variant:ident($args:ty) =>  $name:literal : $capability:ident),+ $(,)?) => {
        /// The currently implemented version 1 routes.
        #[derive(Debug, Clone, PartialEq)]
        pub enum Command {
            $($variant($args)),+
        }

        /// Native route names in registration order.
        pub const ROUTES: &[&str] = &[$($name),+];

        /// O(1) capability lookup for a registered native route.
        pub fn required_capability(route: &str) -> Option<Capability> {
            match route {
                $($name => Some(Capability::$capability)),+,
                _ => None,
            }
        }

        impl Command {
            /// Serialize a typed command into the named route and its arguments.
            pub fn to_route(&self) -> Result<TransactionCommand, serde_json::Error> {
                let (command, args) = match self {
                    $(Self::$variant(args) => ($name, serde_json::to_value(args)?)),+
                };
                Ok(TransactionCommand { command: command.into(), args })
            }

            /// Decode strict route arguments after validating the wire envelope.
            pub fn decode(request: &Request) -> Result<Self, Error> {
                let args = if request.args.is_null() {
                    json!({})
                } else {
                    request.args.clone()
                };
                match request.command.as_str() {
                    $($name => serde_json::from_value(args).map(Self::$variant)),+,
                    _ => return Err(Error {
                        code: ErrorCode::Unsupported,
                        message: "unknown command".into(),
                        cycle_path: Vec::new(),
                    }),
                }
                .map_err(|error| Error {
                    code: ErrorCode::InvalidArgument,
                    message: error.to_string(),
                    cycle_path: Vec::new(),
                })
            }
        }
    };
}

routes! {
    RecallStatus(Empty) => "recall.status": Read,
    RecallTimeline(RecallQuery) => "recall.timeline": Read,
    TraceGraph(LibraryPage) => "trace.graph": Read,
    PatchDestinations(PatchDestinations) => "patch.destinations": Read,
    PluginList(LibraryPage) => "plugin.list": Read,
    RecallExport(RecallSave) => "recall.export": Project,
    RecallSendToSampler(RecallSave) => "recall.send_to_sampler": Project,
    PluginScan(PluginScan) => "plugin.scan": Project,
    ServicePaths(Empty) => "service.paths": Read,
    EngineStatus(Empty) => "engine.status": Read,
    EngineRestart(Empty) => "engine.restart": Project,
    RenderExport(RenderRequest) => "render.export": Project,
    RenderStems(RenderRequest) => "render.stems": Project,
    RenderCancel(RenderCancel) => "render.cancel": Project,
    ProjectGet(ProjectGet) => "project.get": Read,
    SessionRestrict(Restrict) => "session.restrict": Read,
    ProjectPreview(Transaction) => "project.preview": Read,
    ProjectNew(Empty) => "project.new": Project,
    EventsSubscribe(Subscribe) => "events.subscribe": Read,
    MixerLatency(Empty) => "mixer.latency": Read,
    ProjectSaveAs(ProjectFile) => "project.saveAs": Project,
    ProjectSnapshotCreate(SnapshotName) => "project.snapshot.create": Project,
    ProjectSnapshotList(Empty) => "project.snapshot.list": Read,
    ProjectSnapshotRestore(SnapshotName) => "project.snapshot.restore": Project,
    ProjectAudit(AuditQuery) => "project.audit": Read,
    ProjectSave(ProjectFile) => "project.save": Project,
    ProjectOpen(ProjectOpen) => "project.open": Project,
    ProjectUndo(Empty) => "project.undo": Edit,
    ProjectRedo(Empty) => "project.redo": Edit,
    ProjectTransaction(Transaction) => "project.transaction": Edit,
    BusCreate(BusCreate) => "bus.create": Edit,
    SendAdd(SendAdd) => "send.add": Edit,
    SendSet(SendSet) => "send.set": Edit,
    SendRemove(SendRemove) => "send.remove": Edit,
    TrackCreate(TrackCreate) => "track.create": Edit,
    TrackClone(TrackClone) => "track.clone": Edit,
    TrackSet(TrackSet) => "track.set": Edit,
    TrackReorder(TrackReorder) => "track.reorder": Edit,
    TrackSetInput(TrackSetInput) => "track.setInput": Edit,
    TrackRemove(TrackRemove) => "track.remove": Edit,
    FxAdd(FxAdd) => "fx.add": Edit,
    FxMove(FxMove) => "fx.move": Edit,
    FxSetMix(FxSetMix) => "fx.setMix": Edit,
    FxBypass(FxBypass) => "fx.bypass": Edit,
    FxRemove(PluginInstance) => "fx.remove": Edit,
    FxSetParam(FxSetParam) => "fx.setParam": Edit,
    FxSetParamValue(FxSetParamValue) => "fx.setParamValue": Edit,
    FxParameters(PluginInstance) => "fx.parameters": Read,
    RouteConnect(RouteConnect) => "route.connect": Edit,
    RouteDisconnect(RouteDisconnect) => "route.disconnect": Edit,
    PatternCreate(PatternCreate) => "pattern.create": Edit,
    PatternSetSteps(PatternSetSteps) => "pattern.setSteps": Edit,
    PatternSetNotes(PatternSetNotes) => "pattern.setNotes": Edit,
    NoteAdd(NoteAdd) => "note.add": Edit,
    NoteRemove(NoteRemove) => "note.remove": Edit,
    NoteMove(NoteMove) => "note.move": Edit,
    NoteResize(NoteResize) => "note.resize": Edit,
    NoteSetVelocity(NoteSetVelocity) => "note.setVelocity": Edit,
    NoteQuantize(NoteQuantize) => "note.quantize": Edit,
    NoteTranspose(NoteTranspose) => "note.transpose": Edit,
    NoteDuplicate(NoteDuplicate) => "note.duplicate": Edit,
    PatternDuplicate(PatternDuplicate) => "pattern.duplicate": Edit,
    NotesInRange(NotesInRange) => "pattern.notesInRange": Read,
    ClipPlace(ClipPlace) => "clip.place": Edit,
    InstrumentSet(InstrumentSet) => "instrument.set": Edit,
    InstrumentSetSample(InstrumentSetSample) => "instrument.setSample": Edit,
    ClipMove(ClipMove) => "clip.move": Edit,
    ClipResize(ClipResize) => "clip.resize": Edit,
    ClipRemove(ClipRemove) => "clip.remove": Edit,
    AssetRegister(AssetRegister) => "asset.register": Edit,
    SceneCreate(SceneCreate) => "scene.create": Edit,
    SceneRemove(SceneRemove) => "scene.remove": Edit,
    SceneRename(SceneRename) => "scene.rename": Edit,
    SceneReorder(SceneReorder) => "scene.reorder": Edit,
    SlotSet(SlotSet) => "slot.set": Edit,
    SlotClear(SlotClear) => "slot.clear": Edit,
    LaunchSlot(LaunchSlot) => "session.launchSlot": Transport,
    LaunchScene(LaunchScene) => "session.launchScene": Transport,
    StopTrack(StopTrack) => "session.stopTrack": Transport,
    StopAll(StopAll) => "session.stopAll": Transport,
    BackToArrangement(BackToArrangement) => "session.backToArrangement": Transport,
    SessionGet(SessionGet) => "session.get": Read,
    SessionCapture(SessionCapture) => "session.capture": Edit,
    AudioClipPlace(AudioClipPlace) => "audioClip.place": Edit,
    AudioClipMove(crate::AudioClipMove) => "audioClip.move": Edit,
    AudioClipRemove(AudioClipRemove) => "audioClip.remove": Edit,
    AudioClipTrim(AudioClipTrim) => "audioClip.trim": Edit,
    AudioClipSplit(AudioClipSplit) => "audioClip.split": Edit,
    AudioClipFade(AudioClipFade) => "audioClip.fade": Edit,
    LoopSet(LoopRegion) => "loop.set": Edit,
    LoopClear(Empty) => "loop.clear": Edit,
    MarkerAdd(Marker) => "marker.add": Edit,
    MarkerMove(MarkerMove) => "marker.move": Edit,
    MarkerRename(MarkerRename) => "marker.rename": Edit,
    MarkerRemove(MarkerRemove) => "marker.remove": Edit,
    TempoMapSetMeter(MeterEdit) => "tempoMap.setMeter": Edit,
    TempoMapSet(TempoMapSet) => "tempoMap.set": Edit,
    AutomationSetPoints(AutomationSetPoints) => "automation.setPoints": Edit,
    AutomationClear(AutomationClear) => "automation.clear": Edit,
    TransportPlay(Empty) => "transport.play": Transport,
    TransportStop(Empty) => "transport.stop": Transport,
    TransportRecord(Empty) => "transport.record": Transport,
    TransportSeek(TransportSeek) => "transport.seek": Transport,
    TransportSetTempo(TransportSetTempo) => "transport.setTempo": Transport,
    TransportSetPlayMode(PlayMode) => "transport.setPlayMode": Transport,
}

impl Command {
    /// O(1) classification of durable edits after display parameters are normalized.
    pub fn is_reversible(&self) -> bool {
        matches!(
            self,
            Self::TrackCreate(_)
                | Self::TrackClone(_)
                | Self::TrackRemove(_)
                | Self::TrackSet(_)
                | Self::TrackReorder(_)
                | Self::TrackSetInput(_)
                | Self::BusCreate(_)
                | Self::SendAdd(_)
                | Self::SendSet(_)
                | Self::SendRemove(_)
                | Self::FxAdd(_)
                | Self::FxMove(_)
                | Self::FxBypass(_)
                | Self::FxSetMix(_)
                | Self::FxRemove(_)
                | Self::FxSetParam(_)
                | Self::RouteConnect(_)
                | Self::RouteDisconnect(_)
                | Self::PatternCreate(_)
                | Self::PatternSetSteps(_)
                | Self::PatternSetNotes(_)
                | Self::NoteAdd(_)
                | Self::NoteRemove(_)
                | Self::NoteMove(_)
                | Self::NoteResize(_)
                | Self::NoteSetVelocity(_)
                | Self::NoteQuantize(_)
                | Self::NoteTranspose(_)
                | Self::NoteDuplicate(_)
                | Self::PatternDuplicate(_)
                | Self::ClipPlace(_)
                | Self::InstrumentSet(_)
                | Self::InstrumentSetSample(_)
                | Self::ClipMove(_)
                | Self::ClipResize(_)
                | Self::ClipRemove(_)
                | Self::SceneCreate(_)
                | Self::SceneRemove(_)
                | Self::SceneRename(_)
                | Self::SceneReorder(_)
                | Self::SlotSet(_)
                | Self::SlotClear(_)
                | Self::AssetRegister(_)
                | Self::AudioClipPlace(_)
                | Self::AudioClipMove(_)
                | Self::AudioClipRemove(_)
                | Self::AudioClipTrim(_)
                | Self::AudioClipSplit(_)
                | Self::AudioClipFade(_)
                | Self::LoopSet(_)
                | Self::LoopClear(_)
                | Self::MarkerAdd(_)
                | Self::MarkerMove(_)
                | Self::MarkerRename(_)
                | Self::MarkerRemove(_)
                | Self::TempoMapSetMeter(_)
                | Self::TempoMapSet(_)
                | Self::AutomationSetPoints(_)
                | Self::AutomationClear(_)
        )
    }

    pub fn is_session_launch(&self) -> bool {
        matches!(
            self,
            Self::LaunchSlot(_)
                | Self::LaunchScene(_)
                | Self::StopTrack(_)
                | Self::StopAll(_)
                | Self::BackToArrangement(_)
        )
    }

    /// O(1) conversion to an adapter action for the transport routes.
    pub fn transport(&self) -> Option<TransportCommand> {
        Some(match self {
            Self::TransportPlay(_) => TransportCommand::Play,
            Self::TransportStop(_) => TransportCommand::Stop,
            Self::TransportRecord(_) => TransportCommand::Record,
            Self::TransportSeek(args) => TransportCommand::Seek(args.tick?),
            Self::TransportSetTempo(args) => TransportCommand::SetTempo(args.bpm),
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrackCreate {
    pub track_id: String,
    pub name: String,
    #[serde(default)]
    pub kind: SourceTrackKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_order: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrackReorder {
    pub track_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrackSetInput {
    pub track_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub input: Option<crate::TrackInput>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceTrackKind {
    #[default]
    Audio,
    Instrument,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BusCreate {
    pub track_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "crate::BusKind::is_default")]
    pub kind: crate::BusKind,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solo_safe: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SendTap {
    PreFader,
    PostFader,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendAdd {
    pub send_id: String,
    pub source_track_id: String,
    pub target_bus_id: String,
    pub tap: SendTap,
    pub gain_db: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendSet {
    pub send_id: String,
    pub target_bus_id: Option<String>,
    pub tap: Option<SendTap>,
    pub gain_db: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendRemove {
    pub send_id: String,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrackSet {
    pub track_id: String,
    pub arm: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    pub gain_db: Option<f32>,
    pub gesture_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solo: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solo_safe: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pan: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_monitor: Option<crate::InputMonitor>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::mixer::nullable_field"
    )]
    pub colour: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_order: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_height: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folded: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bus_kind: Option<crate::BusKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase_invert: Option<bool>,
    #[serde(rename = "swapLR", skip_serializing_if = "Option::is_none")]
    pub swap_lr: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stereo_separation: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fx_off: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meter_tap: Option<crate::MeterTap>,
}

impl TrackSet {
    pub fn has_mixer_fields(&self) -> bool {
        self.solo.is_some()
            || self.solo_safe.is_some()
            || self.pan.is_some()
            || self.input_monitor.is_some()
            || self.colour.is_some()
            || self.display_order.is_some()
            || self.row_height.is_some()
            || self.folded.is_some()
            || self.bus_kind.is_some()
            || self.main_output.is_some()
            || self.phase_invert.is_some()
            || self.swap_lr.is_some()
            || self.stereo_separation.is_some()
            || self.fx_off.is_some()
            || self.meter_tap.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FxAdd {
    pub track_id: String,
    pub instance_id: String,
    pub plugin_id: String,
    /// Zero-based insertion slot. Omit to append.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mix: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FxSetMix {
    pub track_id: String,
    pub instance_id: String,
    pub mix: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FxMove {
    pub track_id: String,
    pub instance_id: String,
    /// Zero-based position in the final chain.
    pub slot: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FxBypass {
    pub track_id: String,
    pub instance_id: String,
    pub bypass: bool,
}

/// Select one independent instance on its owning track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginInstance {
    pub track_id: String,
    pub instance_id: String,
}

/// A parameter advertised by an engine or plugin adapter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginParameter {
    pub parameter_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FxSetParam {
    pub track_id: String,
    pub instance_id: String,
    pub parameter_id: String,
    /// Normalized parameter value in the inclusive range 0–1.
    pub value: f32,
    pub gesture_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum OutputPort {
    Device { device_id: String, channel: u16 },
    Track { track_id: String, channel: u16 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum InputPort {
    Track {
        track_id: String,
        channel: u16,
    },
    Plugin {
        track_id: String,
        instance_id: String,
        bus: u16,
        channel: u16,
    },
    Sidechain {
        track_id: String,
        instance_id: String,
        bus: u16,
        channel: u16,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteConnect {
    pub route_id: String,
    pub source: OutputPort,
    pub destination: InputPort,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteDisconnect {
    pub route_id: String,
}

/// Make a native request from an already parsed local tool invocation.
pub fn tool_request(
    request_id: String,
    command: String,
    args: Value,
    expected_revision: Option<u64>,
) -> Request {
    Request {
        api_version: crate::API_VERSION,
        request_id,
        expected_revision,
        command,
        args,
        transaction_id: None,
    }
}

/// Maximum edits in a single transaction.
pub const MAX_TRANSACTION_COMMANDS: usize = 32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transaction {
    /// Decode entries after checking the batch limit so errors can include their index.
    #[serde(default)]
    pub commands: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransactionCommand {
    pub command: String,
    #[serde(default)]
    pub args: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrackRemove {
    pub track_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrackClone {
    pub source_track_id: String,
    pub new_track_id: String,
    pub name: Option<String>,
    #[serde(default)]
    pub instance_ids: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub route_ids: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub except_instance_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectGet {
    pub cursor: Option<usize>,
}

/// A file path relative to the project root selected by the server host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectFile {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotName {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditQuery {
    pub cursor: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectOpen {
    pub path: String,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub take_over_stale_lock: bool,
}

/// Fixed pulses per quarter note for the timeline.
pub const TICKS_PER_BEAT: u32 = 960;
pub const DEFAULT_PATTERN_STEPS: u16 = 16;
pub const MAX_PATTERN_STEPS: u16 = 256;
pub const MAX_PATTERN_NOTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatternCreate {
    pub pattern_id: String,
    pub name: String,
    pub length_steps: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatternSetSteps {
    pub pattern_id: String,
    /// Velocity 0 is a rest. Array length sets the pattern length.
    pub steps: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatternNote {
    pub start_tick: u32,
    pub length_ticks: u32,
    pub pitch: u8,
    pub velocity: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PatternSetNotes {
    pub pattern_id: String,
    pub notes: Vec<PatternNote>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClipPlace {
    pub clip_id: String,
    pub track_id: String,
    pub pattern_id: String,
    pub start_tick: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset_ticks: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_ticks: Option<u32>,
    /// Zero-based bar number in 4/4.
    pub bar: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar_in_meter: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClipMove {
    pub clip_id: String,
    pub start_tick: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClipResize {
    pub clip_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_ticks: Option<u32>,
    /// Omitted leaves the current length policy. Explicit null follows the pattern.
    #[serde(
        default,
        deserialize_with = "resize_length",
        skip_serializing_if = "Option::is_none"
    )]
    pub length_ticks: Option<Option<u32>>,
}

fn resize_length<'de, D: serde::Deserializer<'de>>(
    value: D,
) -> Result<Option<Option<u32>>, D::Error> {
    Option::<u32>::deserialize(value).map(Some)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClipRemove {
    pub clip_id: String,
}

/// Set a parameter from a display value such as `-24 dB` or `5:1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FxSetParamValue {
    pub track_id: String,
    pub instance_id: String,
    pub parameter_id: String,
    pub value: String,
    pub gesture_id: Option<String>,
}
