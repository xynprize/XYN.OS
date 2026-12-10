mod bundle;
mod engine_health;
mod launch;
mod meters;
pub use meters::MeterTrack;
mod plugins;
mod recording;
pub use recording::{FinishedTake, WaveEncoding};
mod render;

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::Value;
use xyn_protocol::{
    API_VERSION, Capabilities, Command, EngineStatus, Error, ErrorCode, EventKind,
    MAX_MESSAGE_BYTES, MAX_TRANSACTION_COMMANDS, PluginInstance, PluginManifest, PluginParameter,
    ProjectOpen, Request, Response, Status, Transaction, TransactionCommand, TransportCommand,
    TransportMode, TransportState, tool_request,
};

use crate::events::{Events, Subscription, gain_gesture};
use crate::history::{Gesture, History};
use crate::journal::{Edit, Journal};
use crate::manifests::Manifests;
use crate::project::{MAX_LABEL_CHARS, Project, error};
use crate::storage::{ProjectFileAccess, ProjectStore, validate_path};
use crate::{PluginLocation, checkpoint, libraries::LibraryServices};

pub(crate) const MAX_ERROR_MESSAGE_BYTES: usize = 512;
const MAX_PREVIEW_ASSET_BYTES: u64 = 16 * 1024 * 1024;
const RECEIPTS: usize = 128;
const MAX_RECEIPT_BYTES: usize = 8192;
const MAX_POINT_RECEIPT_BYTES: usize = 16 * 1024;
const MAX_NOTE_RECEIPT_BYTES: usize = 384 * 1024;
const SNAPSHOT_ENVELOPE_RESERVE: usize = 1024;
const PAGE_BYTES: usize = 128 * 1024;
const PAGE_STRING_BYTES: usize = 4096;

/// Host-selected location for the asset paths in a restored model.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectContext {
    /// Base for asset paths that are relative to the attached project.
    pub asset_root: Option<PathBuf>,
    pub bundle: bool,
    /// Base for assets marked rootRelative in the snapshot.
    pub project_root: Option<PathBuf>,
    /// Runtime project identity. Saving or restarting keeps it; replacing the model changes it.
    pub project_generation: u64,
}

/// Engine adapter called exclusively on the control thread.
pub trait EngineControl {
    /// Supply host-configured library instances to the session owner.
    fn take_library_services(&mut self) -> LibraryServices {
        LibraryServices::default()
    }

    /// Update host snapshots without blocking the control thread.
    fn update_library_services(&mut self, _services: &mut LibraryServices) {}

    /// Read runtime health. The daemon calls this on the control thread at
    /// up to 10 Hz and after failed engine calls. Keep this call bounded.
    fn status(&mut self) -> EngineStatus {
        EngineStatus::default()
    }

    /// Start a clean engine so the session can restore the current project.
    fn restart(&mut self) -> Result<(), Error> {
        Err(error(ErrorCode::Unsupported, "engine restart unavailable"))
    }

    /// Supply the single consumer prepared with the adapter's meter bus.
    /// The session takes it on startup and asks for a replacement after
    /// restart. Returning None preserves an existing consumer at restart.
    fn meter_bus(&mut self) -> Option<xyn_meter::MeterConsumer> {
        None
    }

    /// Resolve an audio-side slot to the current stable track or bus ID.
    /// Clear before reassigning a slot or changing its tap, and report the
    /// clear sequence so in-flight old samples cannot be relabelled.
    fn meter_track(&self, _slot: usize) -> Option<MeterTrack<'_>> {
        None
    }

    /// Validate engine-specific capabilities (including plugin parameters and bus/channel counts)
    /// and apply the prepared command atomically. Return success only after actual application.
    /// An error guarantees that the command had no effect and cannot apply later. Use the
    /// bounded SPSC handoff in `crate::rt` for work that needs the audio callback.
    fn apply(&mut self, command: &Command) -> Result<(), Error>;

    /// Whether this adapter needs the whole project as it will be after `commands` to apply
    /// them (for example to derive a pattern clip's notes from the model, rather than
    /// re-implementing note edits). Then the session calls `apply_with_project` or
    /// `apply_transaction_with_project` instead, at the cost of one project snapshot.
    fn wants_project(&self, _commands: &[Command]) -> bool {
        false
    }

    /// `apply`, with `project` the engine snapshot (as for `restore_project`) of the project
    /// after the edit. Same contract as `apply`.
    fn apply_with_project(&mut self, command: &Command, _project: &Value) -> Result<(), Error> {
        self.apply(command)
    }

    /// `apply_transaction`, with the snapshot of the project after all the edits.
    fn apply_transaction_with_project(
        &mut self,
        commands: &[Command],
        _project: &Value,
    ) -> Result<(), (Option<usize>, Error)> {
        self.apply_transaction(commands)
    }

    /// FL Studio's pattern/song switch. Song plays the playlist; pattern loops one pattern from
    /// tick 0 on one instrument track, ignoring the playlist and the loop region, until the
    /// mode changes back. `project` is the engine snapshot of the current project; later edits
    /// keep arriving as usual, and the engine keeps the mode across them and across restores.
    /// Returns the transport state after the switch (the engine starts from the top, as FL
    /// Studio does, when it can move the playhead). The default refuses, so an engine that
    /// cannot play a pattern says so.
    fn set_play_mode(
        &mut self,
        _mode: &xyn_protocol::PlayMode,
        _project: &Value,
    ) -> Result<TransportState, Error> {
        Err(error(
            ErrorCode::Unsupported,
            "this engine has no pattern mode",
        ))
    }

    /// Apply all staged edits atomically. On failure the engine is unchanged.
    /// A failed edit is reported with its zero-based command index.
    fn apply_transaction(&mut self, _commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        Err((
            None,
            error(
                ErrorCode::Unsupported,
                "engine transaction support unavailable",
            ),
        ))
    }

    /// Apply a transport action once and return the acknowledged state. On error
    /// no transport change occurred or can occur later from this request.
    fn transport(&mut self, _command: TransportCommand) -> Result<TransportState, Error> {
        Err(error(
            ErrorCode::Unsupported,
            "engine transport unavailable",
        ))
    }

    /// Whether a completed take still belongs to the attached project after an engine restart.
    fn has_pending_takes(&self) -> bool {
        false
    }

    /// Return closed files from the recording that just stopped. Hand off
    /// trusted frame counts and capture geometry from the recording operation.
    fn recording_finished(&mut self) -> Vec<FinishedTake> {
        Vec::new()
    }

    /// Atomically replace the project graph with a validated snapshot and keep
    /// the independent transport state intact.
    /// On failure the engine is unchanged. Used for history and project restore.
    fn restore_project(&mut self, _snapshot: &Value) -> Result<(), Error> {
        Err(error(
            ErrorCode::Unsupported,
            "engine project restore unavailable",
        ))
    }

    /// Atomically acknowledge or refuse a session plan. Each listed track
    /// replaces its existing transition at this boundary. Stop and arrangement
    /// targets cancel later transitions on that track.
    fn launch_session(&mut self, _plan: &xyn_protocol::LaunchPlan) -> Result<(), Error> {
        Err(error(
            ErrorCode::Unsupported,
            "engine session launch unavailable",
        ))
    }

    /// Project sample rate used for launch planning, off the audio thread.
    fn session_sample_rate(&self) -> u32 {
        48_000
    }

    /// Replace the graph with the context for its asset paths. A project switch
    /// clears old runtime launch state. Legacy adapters keep their restore hooks.
    fn restore_project_with_context(
        &mut self,
        snapshot: &Value,
        _context: &ProjectContext,
        opening: bool,
    ) -> Result<(), Error> {
        if opening {
            self.restore_open_project(snapshot)
        } else {
            self.restore_project(snapshot)
        }
    }

    /// A save attached an existing graph to a different checkpoint.
    fn project_context_changed(&mut self, _context: &ProjectContext) {}

    /// A project switch clears old runtime launch state in the engine.
    fn restore_open_project(&mut self, snapshot: &Value) -> Result<(), Error> {
        self.restore_project(snapshot)
    }

    /// Provide a registry lookup ahead of the validated edit or graph restore.
    /// Recheck the content identity before loading code from this path.
    fn resolve_plugin(&mut self, _location: &PluginLocation) {}

    /// Whether the host registry can instantiate this descriptor at restore.
    fn has_plugin_descriptor(&self, _plugin_id: &str) -> bool {
        false
    }

    /// Return the currently applied instance latency in samples, off the audio thread.
    /// Adapters with latency-producing plugins must report updated values after application.
    fn plugin_latency_samples(&mut self, _instance: &PluginInstance) -> u32 {
        0
    }

    /// Discover the IDs that `fx.setParam` accepts for this instance, off the audio thread.
    fn plugin_parameters(
        &mut self,
        _instance: &PluginInstance,
    ) -> Result<Vec<PluginParameter>, Error> {
        Err(error(
            ErrorCode::Unsupported,
            "plugin parameter discovery unavailable",
        ))
    }
}

#[derive(Debug)]
struct ActiveFile {
    path: String,
    read_only: bool,
    files: Box<dyn ProjectFileAccess>,
    journal: Option<Journal>,
    checkpoint_cleanup_pending: bool,
}

/// The single writer for one active project and its versioned Control API.
#[derive(Debug)]
pub struct Session<E> {
    engine: E,
    libraries: LibraryServices,
    engine_status: EngineStatus,
    last_engine_poll: Instant,
    restart_restore_error: Option<String>,
    startup_warning: Option<String>,
    project: Project,
    store: Option<Box<dyn ProjectStore>>,
    active_file: Option<ActiveFile>,
    manifests: Manifests,
    revision: u64,
    history: History,
    transport: Option<TransportState>,
    recording_pending: bool,
    project_generation: u64,
    /// FL Studio's pattern/song switch; outside undo and the saved project.
    play_mode: xyn_protocol::PlayMode,
    receipts: VecDeque<(Request, Response)>,
    events: Events,
    launches: launch::LaunchSchedule,
    render_jobs: render::RenderJobs,
    meters: meters::Meters,
    bundle_origin: Option<String>,
}

impl<E: EngineControl> Session<E> {
    pub fn new(mut engine: E) -> Self {
        let engine_status = engine_health::bounded_status(engine.status());
        let meters = meters::Meters::new(engine.meter_bus());
        let libraries = engine.take_library_services();
        Self {
            engine,
            libraries,
            engine_status,
            last_engine_poll: Instant::now(),
            restart_restore_error: None,
            startup_warning: None,
            project: Project::default(),
            store: None,
            active_file: None,
            manifests: Manifests::default(),
            revision: 0,
            history: History::default(),
            transport: None,
            recording_pending: false,
            project_generation: 0,
            play_mode: xyn_protocol::PlayMode::Song,
            receipts: VecDeque::new(),
            events: Events::default(),
            launches: launch::LaunchSchedule::default(),
            render_jobs: Default::default(),
            meters,
            bundle_origin: None,
        }
    }

    pub fn libraries_mut(&mut self) -> &mut LibraryServices {
        &mut self.libraries
    }

    pub fn poll_libraries(&mut self) {
        self.engine.update_library_services(&mut self.libraries);
        self.libraries.poll();
    }

    /// Enable save and open with a storage provider chosen by the host.
    pub fn with_project_store(mut self, store: impl ProjectStore + 'static) -> Self {
        self.store = Some(Box::new(store));
        self
    }

    /// Register metadata for the installed descriptor version reported by the host.
    pub fn register_plugin_manifest(
        &mut self,
        manifest: PluginManifest,
        installed_version: &str,
    ) -> Result<(), Error> {
        self.manifests.register(manifest, installed_version)
    }

    /// Register a manifest with the installed binary's build digest.
    pub fn register_plugin_build(
        &mut self,
        manifest: PluginManifest,
        installed_version: &str,
        sha256: &str,
    ) -> Result<(), Error> {
        self.manifests
            .register_build(manifest, installed_version, sha256)
    }

    /// The current revision, including engine-acknowledged transport changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The attached checkpoint and its access mode, if the project has a file.
    pub fn attached_project(&self) -> Option<(&str, bool)> {
        self.active_file
            .as_ref()
            .map(|active| (active.path.as_str(), active.read_only))
    }

    /// O(checkpoint and journal bytes + validation and replay). Recover into a
    /// fresh daemon session without advancing the durable project revision.
    /// The daemon holds its journal lock. A live project writer still wins.
    pub fn recover_attached_project(
        &mut self,
        path: &str,
        read_only: bool,
    ) -> Result<Option<Value>, Error> {
        if self.revision != 0 || self.active_file.is_some() {
            return Err(error(
                ErrorCode::InvalidArgument,
                "daemon recovery requires a fresh session",
            ));
        }
        let result = self.open_project(
            &ProjectOpen {
                path: path.into(),
                read_only,
                take_over_stale_lock: !read_only,
            },
            0,
            true,
        );
        match result {
            Err(err) if err.code == ErrorCode::NotFound => {
                self.warn_startup(&err, false);
                Ok(self
                    .startup_warning
                    .as_ref()
                    .map(|reason| journal_warning(reason.clone())))
            }
            result => result,
        }
    }

    /// Preserve startup health even when there is no remembered checkpoint.
    pub fn record_initial_engine_health(&mut self) -> Option<&str> {
        if self.restart_restore_error.is_none()
            && let Err(err) = self.require_engine()
        {
            self.warn_startup(&err, true);
            return self.startup_warning.as_deref();
        }
        None
    }

    /// Number of stored edits since the last checkpoint for a writable attachment.
    pub fn attached_journal_records(&self) -> usize {
        self.active_file
            .as_ref()
            .filter(|active| !active.read_only)
            .and_then(|active| active.journal.as_ref())
            .map_or(0, Journal::record_count)
    }

    /// A published checkpoint still needs its old journal cleared.
    pub fn attached_checkpoint_cleanup_pending(&self) -> bool {
        self.active_file
            .as_ref()
            .is_some_and(|active| active.checkpoint_cleanup_pending)
    }

    /// Notify the existing project event feed without advancing the revision.
    pub fn report_checkpoint_warning(&mut self, warning: &str) {
        let warning = &warning[..warning.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES)];
        self.events.publish(
            self.revision,
            EventKind::Project,
            serde_json::json!({"command":"project.checkpoint", "status":"failed", "journalWarning":warning}),
            None,
        );
    }

    /// O(model and checkpoint bytes + storage sync). Keep the current revision.
    pub fn save_attached_project(&mut self) -> Result<Option<Value>, Error> {
        let Some((path, false)) = self.attached_project() else {
            return Ok(None);
        };
        let path = path.to_owned();
        self.with_project_file(&path, false, false, ErrorCode::IoError, Self::save_project)
    }

    /// O(subscribers). Deliver a terminal event and close the feeds.
    pub fn shutdown_events(&mut self) {
        self.events.shutdown(self.revision);
    }

    pub fn dispatch(&mut self, request: Request) -> Response {
        self.poll_engine();
        if request.api_version != API_VERSION {
            return self.failed(
                request.request_id,
                error(ErrorCode::Unsupported, "unsupported API version"),
            );
        }
        if request.request_id.trim().is_empty() || request.request_id.len() > 128 {
            return self.failed(
                String::new(),
                error(ErrorCode::InvalidArgument, "invalid request ID"),
            );
        }
        if request.command != "project.preview"
            && let Some((previous, receipt)) = self
                .receipts
                .iter()
                .find(|(previous, _)| previous.request_id == request.request_id)
        {
            if previous == &request {
                return receipt.clone();
            }
            return self.failed(
                request.request_id,
                error(
                    ErrorCode::InvalidArgument,
                    "request ID already used for another command",
                ),
            );
        }
        let command = match Command::decode(&request) {
            Ok(command) => command,
            Err(err) => return self.failed(request.request_id, err),
        };
        if let Command::ProjectPreview(transaction) = &command {
            return self.preview(request, transaction);
        }
        let is_query = matches!(
            command,
            Command::RecallStatus(_)
                | Command::RecallTimeline(_)
                | Command::TraceGraph(_)
                | Command::PatchDestinations(_)
                | Command::PluginList(_)
                | Command::ServicePaths(_)
                | Command::EngineStatus(_)
                | Command::ProjectGet(_)
                | Command::MixerLatency(_)
                | Command::FxParameters(_)
                | Command::ProjectSnapshotList(_)
                | Command::ProjectAudit(_)
                | Command::SessionGet(_)
                | Command::NotesInRange(_)
                | Command::EventsSubscribe(_)
                | Command::SessionRestrict(_)
        );
        if !is_query && let Err(err) = check_mutation_size(&request, mutation_limit(&request)) {
            return self.failed(request.request_id, err);
        }
        let response = match self.execute(&request, &command) {
            Ok(result) => {
                if !is_query {
                    self.settle_play_mode();
                }
                Response {
                    request_id: request.request_id.clone(),
                    revision: self.revision,
                    status: Status::Applied,
                    result,
                    error: None,
                }
            }
            Err(err) => self.failed(request.request_id.clone(), err),
        };
        if !is_query {
            if self.receipts.len() == RECEIPTS {
                self.receipts.pop_front();
            }
            self.receipts.push_back((request, response.clone()));
        }
        response
    }

    pub(crate) fn restrict(
        &self,
        request: &Request,
        current: &Capabilities,
    ) -> Result<(Response, Capabilities), Error> {
        if request.request_id.trim().is_empty() || request.request_id.len() > 128 {
            return Err(error(ErrorCode::InvalidArgument, "invalid request ID"));
        }
        self.check_context(request, false)?;
        let Command::SessionRestrict(args) = Command::decode(request)? else {
            return Err(error(ErrorCode::Unsupported, "expected session.restrict"));
        };
        if let Some(capability) = args.capabilities.first_addition(current) {
            return Err(error(
                ErrorCode::PermissionDenied,
                format!("missing capability: {capability}"),
            ));
        }
        Ok((
            Response {
                request_id: request.request_id.clone(),
                status: Status::Applied,
                revision: self.revision,
                result: Some(serde_json::json!({"capabilities":args.capabilities})),
                error: None,
            },
            args.capabilities,
        ))
    }

    /// Use the transaction's copy, normalization and size checks. Diffing
    /// additionally traverses the bounded old and staged models.
    fn preview(&self, mut request: Request, transaction: &Transaction) -> Response {
        request.command = "project.transaction".into();
        let staged = (|| {
            check_mutation_size(&request, mutation_limit(&request))?;
            self.check_context(&request, true)?;
            let next = self.next_revision()?;
            self.require_engine()?;
            self.require_writer()?;
            let (staged, commands) =
                self.stage_transaction(&request, transaction, Some(MAX_PREVIEW_ASSET_BYTES))?;
            self.prepare_commands(next, &commands)?;
            let diff =
                crate::preview::diff(&project_payload(&self.project)?, &project_payload(&staged)?);
            Ok::<_, Error>(serde_json::json!({"wouldApply":true, "revision":next, "diff":diff}))
        })();
        let result = match staged {
            Ok(result) => result,
            Err(err) => serde_json::json!({
                "wouldApply":false,
                "revision":self.revision,
                "diff":crate::preview::diff(&Value::Null, &Value::Null),
                "error":self.failed(request.request_id.clone(), err).error
            }),
        };
        Response {
            request_id: request.request_id,
            status: Status::Applied,
            revision: self.revision,
            result: Some(result),
            error: None,
        }
    }

    fn next_revision(&self) -> Result<u64, Error> {
        self.revision
            .checked_add(1)
            .ok_or_else(|| error(ErrorCode::ResourceLimit, "project revision exhausted"))
    }

    pub(crate) fn subscribe(
        &mut self,
        request: &Request,
    ) -> Result<(Response, Subscription), Error> {
        if request.request_id.trim().is_empty() || request.request_id.len() > 128 {
            return Err(error(ErrorCode::InvalidArgument, "invalid request ID"));
        }
        self.check_context(request, false)?;
        let Command::EventsSubscribe(args) = Command::decode(request)? else {
            return Err(error(ErrorCode::Unsupported, "expected events.subscribe"));
        };
        let subscription = self.events.subscribe(args, self.revision)?;
        let response = Response {
            request_id: request.request_id.clone(),
            status: Status::Applied,
            revision: self.revision,
            result: Some(serde_json::json!({"sequence":self.events.sequence()})),
            error: None,
        };
        Ok((response, subscription))
    }

    fn check_context(&self, request: &Request, transaction: bool) -> Result<(), Error> {
        if request.transaction_id.is_some() && !transaction {
            return Err(error(
                ErrorCode::InvalidArgument,
                "transactionId requires project.transaction",
            ));
        }
        if request
            .expected_revision
            .is_some_and(|revision| revision != self.revision)
        {
            return Err(error(
                ErrorCode::RevisionConflict,
                "refresh the project snapshot",
            ));
        }
        Ok(())
    }

    fn execute(&mut self, request: &Request, command: &Command) -> Result<Option<Value>, Error> {
        self.check_context(request, matches!(command, Command::ProjectTransaction(_)))?;
        if matches!(command, Command::EventsSubscribe(_)) {
            return Err(error(
                ErrorCode::Unsupported,
                "subscribe through the native socket",
            ));
        }
        if matches!(command, Command::SessionRestrict(_)) {
            return Err(error(
                ErrorCode::Unsupported,
                "restrict through the native socket",
            ));
        }
        match command {
            Command::RecallStatus(_) => return Ok(Some(self.libraries.recall_status())),
            Command::RecallTimeline(args) => return self.libraries.recall_timeline(args).map(Some),
            Command::TraceGraph(args) => {
                return self
                    .libraries
                    .trace_graph(args.cursor.unwrap_or_default())
                    .map(Some);
            }
            Command::PatchDestinations(args) => {
                return self.libraries.patch_destinations(args).map(Some);
            }
            Command::PluginList(args) => {
                return Ok(Some(
                    self.libraries.plugin_list(args.cursor.unwrap_or_default()),
                ));
            }
            Command::PluginScan(args) => {
                return self.libraries.plugin_scan(&args.candidate_id).map(Some);
            }
            Command::ServicePaths(_) => return self.service_paths().map(Some),
            Command::RecallExport(args) | Command::RecallSendToSampler(args) => {
                validate_path(&args.path)
                    .map_err(|err| file_error(err, ErrorCode::PermissionDenied))?;
                if args.path.contains('/')
                    || !args.path.ends_with(".wav")
                    || self.project.has_asset_path(&args.path)
                {
                    return Err(error(
                        ErrorCode::PermissionDenied,
                        "Recall needs a new WAV filename in the project root",
                    ));
                }
                let store = self
                    .project_store()?
                    .render_store()
                    .map_err(|err| file_error(err, ErrorCode::IoError))?;
                let root = store
                    .checked_root_path()
                    .map_err(|err| file_error(err, ErrorCode::IoError))?;
                return self
                    .libraries
                    .recall_save(
                        args,
                        root,
                        matches!(command, Command::RecallSendToSampler(_)),
                    )
                    .map(Some);
            }
            Command::EngineStatus(_) => return Ok(Some(self.engine_status_payload())),
            Command::EngineRestart(_) => return self.restart_engine().map(Some),
            Command::RenderExport(args) => return self.start_render(args, false).map(Some),
            Command::RenderStems(args) => return self.start_render(args, true).map(Some),
            Command::RenderCancel(args) => return self.cancel_render(args.job_id).map(Some),
            Command::ProjectAudit(args) => {
                if args.cursor.is_some() && request.expected_revision.is_none() {
                    return Err(error(
                        ErrorCode::InvalidArgument,
                        "expectedRevision is required when fetching a page",
                    ));
                }
                return self.audit_project(args.cursor.unwrap_or(0));
            }
            Command::ProjectSnapshotList(_) => return self.snapshot_list(),
            Command::ProjectSaveAs(args) => return self.save_as_bundle(&args.path),
            Command::ProjectSnapshotCreate(args) => return self.snapshot_create(&args.name),
            _ => {}
        }
        if let Command::SessionGet(args) = command {
            return Ok(Some(self.session_snapshot(args.at_tick)));
        }
        if let Command::NotesInRange(args) = command {
            if args.cursor.is_some() && request.expected_revision.is_none() {
                return Err(error(
                    ErrorCode::InvalidArgument,
                    "expectedRevision is required when fetching a page",
                ));
            }
            return self.project.notes_in_range(args).map(Some);
        }
        if let Command::ProjectGet(args) = command {
            if args.cursor.is_some() && request.expected_revision.is_none() {
                return Err(error(
                    ErrorCode::InvalidArgument,
                    "expectedRevision is required when fetching a page",
                ));
            }
            let mut snapshot = project_payload(&self.project)?;
            self.project.decorate_missing_plugins(&mut snapshot, false);
            self.project.decorate_track_view(&mut snapshot, |id| {
                self.manifests
                    .display_name(id)
                    .or_else(|| self.libraries.display_name(id))
            });
            let (undo, redo) = self.history.depth();
            snapshot["undoDepth"] = undo.into();
            snapshot["redoDepth"] = redo.into();
            snapshot["masterTrackId"] = self.project.master_track_id().into();
            snapshot["projectPath"] =
                serde_json::json!(self.attached_project().map(|(path, _)| path));
            snapshot["transport"] = serde_json::json!(self.transport);
            snapshot["playMode"] = serde_json::json!(self.play_mode);
            snapshot["engineStatus"] = self.engine_status_payload();
            let encoded = serde_json::to_string(&snapshot)
                .map_err(|err| error(ErrorCode::IoError, err.to_string()))?;
            let mut payload = if args.cursor.is_none()
                && encoded.len() <= MAX_MESSAGE_BYTES - SNAPSHOT_ENVELOPE_RESERVE
            {
                snapshot
            } else {
                snapshot_page(&encoded, args.cursor.unwrap_or_default())?
            };
            if args.cursor.is_none()
                && let Some(warning) = self.startup_warning.as_deref()
            {
                payload["journalWarning"] = warning.into();
            }
            return Ok(Some(payload));
        }

        if matches!(command, Command::MixerLatency(_)) {
            let available = self.require_engine().is_ok();
            let mut latency = self.project.mixer_latency(|instance| {
                if available {
                    self.engine.plugin_latency_samples(instance)
                } else {
                    0
                }
            });
            if !available {
                latency["engineUnavailable"] = Value::Bool(true);
            }
            return Ok(Some(latency));
        }

        if let Command::FxParameters(instance) = command {
            self.project.require_instance(instance)?;
            self.project
                .require_available_plugin(&instance.track_id, &instance.instance_id)?;
            let parameters = self.call_engine(|engine| engine.plugin_parameters(instance))?;
            let payload = serde_json::to_value(parameters)
                .map_err(|err| error(ErrorCode::IoError, err.to_string()))?;
            if serde_json::to_vec(&payload)
                .map_or(true, |bytes| bytes.len() > MAX_MESSAGE_BYTES - 4096)
            {
                return Err(error(
                    ErrorCode::ResourceLimit,
                    "parameter list exceeds response limit",
                ));
            }
            return Ok(Some(payload));
        }

        if let Command::ProjectSave(file) = command {
            self.require_writer()?;
            if self.bundle_origin.as_ref().is_some_and(|origin| {
                origin != &file.path
                    || self
                        .active_file
                        .as_ref()
                        .is_none_or(|active| active.path != file.path)
            }) {
                return Err(error(
                    ErrorCode::InvalidArgument,
                    "use project.saveAs to save a portable copy",
                ));
            }
            if self.project.has_asset_path(&file.path) {
                return Err(error(
                    ErrorCode::PermissionDenied,
                    "cannot save over a registered audio asset",
                ));
            }
            let changes_attachment = self.attached_project() != Some((file.path.as_str(), false));
            let outcome = self.with_project_file(
                &file.path,
                false,
                false,
                ErrorCode::IoError,
                Self::save_project,
            )?;
            if changes_attachment {
                let context = self.project_context(self.bundle_origin.as_deref());
                self.engine.project_context_changed(&context);
            }
            self.events.publish(
                self.revision,
                EventKind::Project,
                serde_json::json!({"command":"project.save"}),
                None,
            );
            return Ok(outcome);
        }

        if (self.recording_pending || self.engine.has_pending_takes())
            && matches!(
                command,
                Command::ProjectOpen(_)
                    | Command::ProjectNew(_)
                    | Command::ProjectSnapshotRestore(_)
            )
        {
            return Err(error(
                ErrorCode::Busy,
                "stop recording before replacing the project",
            ));
        }
        self.require_engine()?;
        let next = self.next_revision()?;
        if let Command::ProjectSnapshotRestore(args) = command {
            return self.snapshot_restore(&args.name, next);
        }
        if let Command::ProjectOpen(file) = command {
            return self.open_project(file, next, false);
        }
        if matches!(command, Command::ProjectNew(_)) {
            let project = Project::default();
            let payload = project_payload(&project)?;
            let context = ProjectContext {
                project_generation: next,
                ..self.project_context(None)
            };
            self.call_engine(|engine| {
                engine.restore_project_with_context(&payload, &context, true)
            })?;
            self.launches = launch::LaunchSchedule::default();
            self.project = project;
            self.project_generation = next;
            self.active_file = None;
            self.startup_warning = None;
            self.bundle_origin = None;
            self.history = History::default();
            self.revision = next;
            self.reset_meters();
            self.events
                .opened(next, serde_json::json!({"command":"project.new"}));
            return Ok(None);
        }
        if command.is_session_launch() {
            return self.launch(command, next);
        }
        if let Command::SessionCapture(args) = command {
            return self.capture(args, next);
        }
        if let Command::TransportSetPlayMode(mode) = command {
            if let xyn_protocol::PlayMode::Pattern {
                pattern_id,
                track_id,
            } = mode
            {
                self.project.check_pattern_preview(pattern_id, track_id)?;
            }
            let payload = bundle::engine_payload(&self.project)?;
            let acknowledged = self.call_engine(|engine| engine.set_play_mode(mode, &payload))?;
            self.transport = Some(acknowledged);
            self.play_mode = mode.clone();
            self.revision = next;
            self.publish_transport(next);
            return Ok(Some(serde_json::json!(mode)));
        }
        let transport = match command {
            Command::TransportSeek(args) => match (args.tick, &args.marker_id) {
                (None, Some(id)) => Some(TransportCommand::Seek(self.project.marker_tick(id)?)),
                (Some(tick), None) => Some(TransportCommand::Seek(tick)),
                _ => {
                    return Err(error(
                        ErrorCode::InvalidArgument,
                        "supply exactly one of tick or markerId",
                    ));
                }
            },
            _ => command.transport(),
        };
        if let Some(action) = transport {
            if action == TransportCommand::Record {
                self.require_writer()?;
                if !self.project.has_armed_track() {
                    return Err(error(
                        ErrorCode::InvalidArgument,
                        "arm a track before recording",
                    ));
                }
            }
            let acknowledged = self.call_engine(|engine| engine.transport(action))?;
            if acknowledged.mode == TransportMode::Recording {
                self.recording_pending = true;
            }
            self.transport = Some(acknowledged);
            self.revision = next;
            let mut state = serde_json::json!(acknowledged);
            self.publish_transport(next);
            if action == TransportCommand::Stop {
                self.finish_recording(&mut state);
                if acknowledged.mode == TransportMode::Stopped {
                    self.recording_pending = false;
                }
            }
            return Ok(Some(state));
        }
        self.require_writer()?;
        if matches!(command, Command::ProjectUndo(_) | Command::ProjectRedo(_)) {
            let undo = matches!(command, Command::ProjectUndo(_));
            let target = self
                .history
                .target(undo)
                .ok_or_else(|| error(ErrorCode::NotFound, "history is empty"))?;
            checkpoint::check_history_size(target)?;
            let payload = bundle::engine_payload(target)?;
            let locations = self.restore_plugin_locations(target);
            let context = self.project_context(self.bundle_origin.as_deref());
            let edit = if undo {
                Edit::Undo {
                    project: target,
                    schema_version: checkpoint::SCHEMA_VERSION,
                }
            } else {
                Edit::Redo {
                    project: target,
                    schema_version: checkpoint::SCHEMA_VERSION,
                }
            };
            let record = self.prepare_journal(next, edit)?;
            let changed = target.transport_metadata_changed(&self.project);
            self.call_engine(|engine| {
                plugins::restore_with_plugins(engine, &payload, &context, &locations, false)
            })?;
            self.history.apply(undo, &mut self.project);
            self.launches.retain_tracks(&self.project);
            let outcome = self.finish_journal(next, record);
            let (undo_depth, redo_depth) = self.history.depth();
            self.events.publish(
                next,
                EventKind::History,
                serde_json::json!({
                    "command":request.command, "undoDepth":undo_depth, "redoDepth":redo_depth
                }),
                None,
            );
            if changed {
                self.publish_transport(next);
            }
            return Ok(outcome);
        }
        if let Command::ProjectTransaction(transaction) = command {
            return self.apply_transaction(request, transaction, next);
        }
        let command = &self
            .manifests
            .normalize_edit(&self.project, command.clone())?;
        let mut staged = self.project.clone();
        staged.apply(command)?;
        self.check_asset(command, None)?;
        checkpoint::check_history_size(&staged)?;
        let (record, delta) = self.prepare_commands(next, std::slice::from_ref(command))?;
        self.apply_engine_edit(command, &staged)?;
        let changed = staged.transport_metadata_changed(&self.project);
        self.commit_edit(
            staged,
            Gesture::from_command(command),
            std::slice::from_ref(command),
        );
        let outcome = self.finish_journal(next, record);
        self.events
            .publish(next, EventKind::Model, delta, gain_gesture(command));
        if changed {
            self.publish_transport(next);
        }
        Ok(outcome)
    }

    fn apply_transaction(
        &mut self,
        request: &Request,
        transaction: &Transaction,
        next: u64,
    ) -> Result<Option<Value>, Error> {
        let (staged, commands) = self.stage_transaction(request, transaction, None)?;
        let (record, delta) = self.prepare_commands(next, &commands)?;
        self.apply_engine_transaction(&commands, &staged)?;
        let changed = staged.transport_metadata_changed(&self.project);
        self.commit_edit(staged, None, &commands);
        let outcome = self.finish_journal(next, record);
        self.events.publish(next, EventKind::Model, delta, None);
        if changed {
            self.publish_transport(next);
        }
        Ok(outcome)
    }

    /// Pattern mode plays its pattern on its instrument track. When an edit, undo, restore or
    /// open takes either away, fall back to song mode (the engine does the same as it applies
    /// the change) and say so. O(log patterns + log tracks).
    fn settle_play_mode(&mut self) {
        if let xyn_protocol::PlayMode::Pattern {
            pattern_id,
            track_id,
        } = &self.play_mode
            && self
                .project
                .check_pattern_preview(pattern_id, track_id)
                .is_err()
        {
            self.play_mode = xyn_protocol::PlayMode::Song;
            self.publish_transport(self.revision);
        }
    }

    /// Publish the latest acknowledged mode and the committed timeline metadata.
    /// Next-marker lookup is O(log markers).
    fn publish_transport(&mut self, revision: u64) {
        self.publish_transport_with(revision, None);
    }

    /// Every transport notification carries the committed loop and next
    /// marker. A session launch adds its plan; mode, position and tempo
    /// appear only once the engine has acknowledged a transport state.
    fn publish_transport_with(&mut self, revision: u64, session: Option<Value>) {
        let mut payload = self
            .transport
            .map_or_else(|| serde_json::json!({}), |state| serde_json::json!(state));
        payload["loop"] = serde_json::json!(self.project.loop_region());
        payload["playMode"] = serde_json::json!(self.play_mode);
        payload["nextMarker"] = serde_json::json!(self.project.next_marker(self.session_tick()));
        if let Some(session) = session {
            payload["session"] = session;
        }
        self.events
            .publish(revision, EventKind::Transport, payload, None);
    }

    /// O(checkpoint bytes + journal bytes), plus model validation and replay costs.
    /// Check the migrated model budget before recovery and restore the engine once.
    fn open_project(
        &mut self,
        options: &ProjectOpen,
        next: u64,
        startup: bool,
    ) -> Result<Option<Value>, Error> {
        if options.read_only && options.take_over_stale_lock {
            return Err(error(
                ErrorCode::InvalidArgument,
                "readOnly cannot take over a writer lock",
            ));
        }
        self.with_project_file(
            &options.path,
            options.read_only,
            options.take_over_stale_lock,
            ErrorCode::LoadFailed,
            |session, active| {
                if active.checkpoint_cleanup_pending
                    && let Some(warning) = active.clear_checkpoint_journal()
                {
                    return Err(error(
                        ErrorCode::IoError,
                        warning["journalWarning"].as_str().expect("journal warning"),
                    ));
                }
                let (checkpoint, bytes) = active.read_recovery_input()?;
                let saved = checkpoint::decode(&checkpoint)?;
                checkpoint::check_open_model_size(&saved.project)?;
                let mut recovered = Journal::for_checkpoint(&checkpoint, saved.revision).recover(
                    saved.project,
                    &bytes,
                    saved.journal_coverage,
                );
                session.mark_missing(&mut recovered.project);
                let origin = active.files.is_bundle().then_some(active.path.as_str());
                let payload = bundle::engine_payload(&recovered.project)?;
                let locations = session.restore_plugin_locations(&recovered.project);
                let context = ProjectContext {
                    project_generation: next,
                    ..session.project_context(origin)
                };
                let offline = match session.call_engine(|engine| {
                    plugins::restore_with_plugins(engine, &payload, &context, &locations, true)
                }) {
                    Ok(()) => None,
                    Err(err) if startup => Some(err),
                    Err(err) => return Err(err),
                };
                session.bundle_origin = active.files.is_bundle().then(|| active.path.clone());
                session.launches = launch::LaunchSchedule::default();
                let mut journal = recovered.journal;
                let mut warning = recovered.warning;
                if recovered.trim_tail
                    && !active.read_only
                    && let Err(err) = active.files.truncate_journal(journal.valid_bytes())
                {
                    journal.mark_write_failed();
                    warning =
                        warning.map(|warning| format!("{warning}; could not trim journal: {err}"));
                }
                let count = journal.record_count();
                session.project = recovered.project;
                session.project_generation = next;
                session.history = History::default();
                session.revision = next.max(journal.revision());
                active.journal = Some(journal);
                session.reset_meters();
                session.events.opened(session.revision, serde_json::json!({
                    "command":"project.open", "readOnly":active.read_only, "recoveredEdits":count
                }));

                if let Some(err) = offline {
                    session.warn_startup(&err, true);
                }
                if startup {
                    if let Some(reason) = &session.startup_warning {
                        warning = Some(warning.map_or_else(
                            || reason.clone(),
                            |previous| format!("{previous}; {reason}"),
                        ));
                    }
                    session.startup_warning = warning.as_deref().map(|warning| {
                        warning[..warning.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES / 2)]
                            .to_owned()
                    });
                } else {
                    session.startup_warning = None;
                }

                if count == 0 && warning.is_none() && !active.read_only {
                    return Ok(None);
                }
                Ok(Some(serde_json::json!({
                    "readOnly": active.read_only,
                    "recoveredEdits": count,
                    "journalWarning": warning,
                })))
            },
        )
    }

    /// O(model bytes) serialization plus atomic replacement and journal I/O.
    /// An existing destination also requires bounded checkpoint parsing and model validation.
    fn save_project(&mut self, active: &mut ActiveFile) -> Result<Option<Value>, Error> {
        if active.checkpoint_cleanup_pending {
            return Ok(active.clear_checkpoint_journal());
        }
        if active.files.is_bundle() && active.journal.is_none() {
            return Err(error(
                ErrorCode::PermissionDenied,
                "open the bundle for writing before saving it",
            ));
        }
        if let Some(journal) = &active.journal {
            journal.check_recovery_complete()?;
        }
        match active.files.read_checkpoint() {
            Ok(bytes) if checkpoint::decode(&bytes).is_ok() => {}
            Ok(_) => {
                return Err(error(
                    ErrorCode::PermissionDenied,
                    "destination is not a valid XynOS checkpoint",
                ));
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) if err.kind() == io::ErrorKind::InvalidData => {
                return Err(error(
                    ErrorCode::PermissionDenied,
                    "destination is not a valid XynOS checkpoint",
                ));
            }
            Err(err) => return Err(file_error(err, ErrorCode::IoError)),
        }
        if active.journal.is_none()
            && !active
                .files
                .read_journal()
                .map_err(|err| file_error(err, ErrorCode::IoError))?
                .is_empty()
        {
            return Err(error(
                ErrorCode::InvalidArgument,
                "destination has a journal; recover it or save to another path",
            ));
        }
        let coverage = active.journal.as_ref().and_then(Journal::coverage);
        let bytes = checkpoint::encode(&self.project, self.revision, coverage)?;
        if active.files.is_bundle() {
            let environment = self.environment(&self.project)?;
            active
                .files
                .replace_environment(&environment)
                .map_err(|err| file_error(err, ErrorCode::IoError))?;
        }
        if let Err(err) = active.files.replace_checkpoint(&bytes) {
            // A directory sync failure may follow a successful rename. Do not
            // append against a checkpoint whose committed identity is uncertain.
            if let Some(journal) = &mut active.journal {
                journal.mark_write_failed();
            }
            return Err(file_error(err, ErrorCode::IoError));
        }

        active.journal = Some(Journal::for_checkpoint(&bytes, self.revision));
        Ok(active.clear_checkpoint_journal())
    }

    /// Verify newly supplied assets on the control thread, before engine application.
    fn check_asset(&self, command: &Command, remaining: Option<&mut u64>) -> Result<(), Error> {
        if let Command::AssetRegister(asset) = command {
            let store = self.store.as_deref().ok_or_else(|| {
                error(ErrorCode::Unsupported, "project storage is not configured")
            })?;
            let result = match remaining {
                Some(budget) => store.verify_asset_bounded(&asset.path, &asset.sha256, budget),
                None => store.verify_asset(&asset.path, &asset.sha256),
            };
            result.map_err(|err| {
                if err.kind() == io::ErrorKind::FileTooLarge {
                    error(ErrorCode::ResourceLimit, err.to_string())
                } else {
                    file_error(err, ErrorCode::InvalidArgument)
                }
            })?;
        }
        Ok(())
    }

    /// O(path length) to acquire a new handle. Keep the old handle until success.
    fn with_project_file(
        &mut self,
        path: &str,
        read_only: bool,
        takeover: bool,
        fallback: ErrorCode,
        operation: impl FnOnce(&mut Self, &mut ActiveFile) -> Result<Option<Value>, Error>,
    ) -> Result<Option<Value>, Error> {
        validate_path(path).map_err(|err| file_error(err, fallback))?;
        let reuse = self
            .active_file
            .as_ref()
            .is_some_and(|file| file.path == path && file.read_only == read_only);
        let mut file = if reuse {
            self.active_file.take().expect("matching project handle")
        } else {
            let files = self
                .project_store()?
                .attach(path, read_only, takeover)
                .map_err(|err| match err.kind() {
                    io::ErrorKind::WouldBlock => error(ErrorCode::ProjectLocked, err.to_string()),
                    io::ErrorKind::AlreadyExists => {
                        error(ErrorCode::StaleProjectLock, err.to_string())
                    }
                    _ => file_error(err, fallback),
                })?;
            ActiveFile {
                path: path.into(),
                read_only,
                files,
                journal: None,
                checkpoint_cleanup_pending: false,
            }
        };
        let result = operation(self, &mut file);
        if result.is_ok() || reuse {
            self.active_file = Some(file);
        }
        result
    }

    fn require_writer(&self) -> Result<(), Error> {
        if self
            .active_file
            .as_ref()
            .is_some_and(|active| active.read_only)
        {
            return Err(error(
                ErrorCode::PermissionDenied,
                "project is open read-only",
            ));
        }
        Ok(())
    }

    /// O(command bytes), after route validation and parameter normalization.
    fn prepare_commands(
        &self,
        next: u64,
        commands: &[Command],
    ) -> Result<(Option<Vec<u8>>, Value), Error> {
        let commands = commands
            .iter()
            .map(Command::to_route)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| error(ErrorCode::IoError, err.to_string()))?;
        let delta = serde_json::json!({"commands":commands});
        let record = self.prepare_journal(next, Edit::Commands { commands })?;
        Ok((record, delta))
    }

    fn prepare_journal(&self, next: u64, edit: Edit<&Project>) -> Result<Option<Vec<u8>>, Error> {
        self.active_file
            .as_ref()
            .and_then(|active| active.journal.as_ref())
            .map(|journal| journal.prepare(next, edit))
            .transpose()
    }

    /// O(record bytes) plus fsync. If storage fails after application, the live
    /// project still advances and the caller receives a durability warning.
    fn finish_journal(&mut self, next: u64, record: Option<Vec<u8>>) -> Option<Value> {
        self.revision = next;
        if let Some((active, bytes)) = self.active_file.as_mut().zip(record)
            && let Some(journal) = &mut active.journal
            && let Err(err) = journal.append(active.files.as_ref(), next, &bytes)
        {
            return Some(journal_warning(format!(
                "edit applied but journal sync failed; save to keep the edit: {err}"
            )));
        }
        None
    }

    /// O(commands + removed tracks × log active tracks) after engine application.
    fn commit_edit(&mut self, staged: Project, gesture: Option<Gesture>, commands: &[Command]) {
        for command in commands {
            if let Command::TrackRemove(args) = command {
                self.launches.remove_track(&args.track_id);
            }
        }
        self.history
            .record(std::mem::replace(&mut self.project, staged), gesture);
    }

    /// O(project size + input size + sum of edit costs), with one staged project.
    fn stage_transaction(
        &self,
        request: &Request,
        transaction: &Transaction,
        mut asset_budget: Option<u64>,
    ) -> Result<(Project, Vec<Command>), Error> {
        if !request
            .transaction_id
            .as_ref()
            .is_some_and(|id| !id.trim().is_empty() && id.chars().count() <= MAX_LABEL_CHARS)
        {
            return Err(error(
                ErrorCode::InvalidArgument,
                format!(
                    "expected a nonblank transactionId of at most {MAX_LABEL_CHARS} characters"
                ),
            ));
        }
        if transaction.commands.is_empty() {
            return Err(error(
                ErrorCode::InvalidArgument,
                "transaction requires at least one command",
            ));
        }
        if transaction.commands.len() > MAX_TRANSACTION_COMMANDS {
            return Err(error(
                ErrorCode::ResourceLimit,
                "transaction exceeds command limit",
            ));
        }
        let mut staged = self.project.clone();
        let mut commands = Vec::with_capacity(transaction.commands.len());
        for (index, entry) in transaction.commands.iter().enumerate() {
            let entry: TransactionCommand =
                serde_json::from_value(entry.clone()).map_err(|err| {
                    indexed_error(index, error(ErrorCode::InvalidArgument, err.to_string()))
                })?;
            let request = tool_request(String::new(), entry.command, entry.args, None);
            let command = Command::decode(&request).map_err(|err| indexed_error(index, err))?;
            let command = self
                .manifests
                .normalize_edit(&staged, command)
                .map_err(|err| indexed_error(index, err))?;
            if !command.is_reversible() {
                return Err(indexed_error(
                    index,
                    error(
                        ErrorCode::InvalidArgument,
                        "only reversible edits are allowed",
                    ),
                ));
            }
            staged
                .apply(&command)
                .map_err(|err| indexed_error(index, err))?;
            self.plugin_location_for(&command)
                .map_err(|err| indexed_error(index, err))?;
            self.check_asset(&command, asset_budget.as_mut())
                .map_err(|err| indexed_error(index, err))?;
            commands.push(command);
        }
        checkpoint::check_history_size(&staged)?;
        Ok((staged, commands))
    }

    /// O(path bytes) to report the configured project and sample directories.
    fn service_paths(&mut self) -> Result<Value, Error> {
        let root = self
            .project_store()?
            .asset_root()
            .filter(|root| root.is_absolute())
            .ok_or_else(|| error(ErrorCode::Unsupported, "project root is not available"))?;
        let root = root
            .to_str()
            .ok_or_else(|| error(ErrorCode::Unsupported, "project root is not valid UTF-8"))?;
        Ok(serde_json::json!({
            "projectsRoot": root,
            "sampleImportDir": Path::new(root).join("Samples"),
        }))
    }

    fn project_store(&mut self) -> Result<&mut (dyn ProjectStore + 'static), Error> {
        self.store
            .as_deref_mut()
            .ok_or_else(|| error(ErrorCode::Unsupported, "project storage is not configured"))
    }

    pub(crate) fn failed(&self, request_id: String, mut error: Error) -> Response {
        error
            .message
            .truncate(error.message.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES));
        Response {
            request_id,
            status: Status::Failed,
            revision: self.revision,
            result: None,
            error: Some(error),
        }
    }
}

impl ActiveFile {
    /// Retry against the published checkpoint without replacing it.
    fn clear_checkpoint_journal(&mut self) -> Option<Value> {
        let journal = self.journal.as_mut().expect("published checkpoint journal");
        match self.files.truncate_journal(0) {
            Ok(()) => {
                self.checkpoint_cleanup_pending = false;
                journal.resume_after_checkpoint_cleanup();
                None
            }
            Err(err) => {
                self.checkpoint_cleanup_pending = true;
                journal.mark_write_failed();
                Some(journal_warning(format!(
                    "checkpoint saved; could not clear journal: {err}"
                )))
            }
        }
    }

    /// Read a coherent checkpoint and journal pair. A read-only client may
    /// race a cooperating writer's save, so verify the checkpoint again.
    fn read_recovery_input(&self) -> Result<(Vec<u8>, Vec<u8>), Error> {
        let map = |err| file_error(err, ErrorCode::LoadFailed);
        for _ in 0..3 {
            let checkpoint = self.files.read_checkpoint().map_err(map)?;
            let journal = self.files.read_journal().map_err(map)?;
            if !self.read_only || self.files.read_checkpoint().map_err(map)? == checkpoint {
                return Ok((checkpoint, journal));
            }
        }
        Err(error(
            ErrorCode::LoadFailed,
            "checkpoint changed during open; try again",
        ))
    }
}

fn mutation_limit(request: &Request) -> usize {
    if matches!(request.command.as_str(), "render.export" | "render.stems") {
        // 128 UUIDs and SHA-256 strings, 16 stem IDs and a rooted path.
        return 32 * 1024;
    }
    let note_route = |route: &str| route.starts_with("note.") || route == "pattern.setNotes";
    if note_route(&request.command)
        || (request.command == "project.transaction"
            && request.args["commands"].as_array().is_some_and(|commands| {
                commands
                    .iter()
                    .any(|entry| entry["command"].as_str().is_some_and(note_route))
            }))
    {
        MAX_NOTE_RECEIPT_BYTES
    } else if matches!(
        request.command.as_str(),
        "tempoMap.set" | "automation.setPoints"
    ) {
        MAX_POINT_RECEIPT_BYTES
    } else {
        MAX_RECEIPT_BYTES
    }
}

fn check_mutation_size(request: &Request, limit: usize) -> Result<(), Error> {
    if serde_json::to_vec(request).map_or(true, |bytes| bytes.len() > limit) {
        return Err(error(
            ErrorCode::ResourceLimit,
            "command exceeds mutation size limit",
        ));
    }
    Ok(())
}

fn journal_warning(message: String) -> Value {
    serde_json::json!({"journalWarning": message})
}

fn file_error(err: io::Error, fallback: ErrorCode) -> Error {
    let code = match err.kind() {
        io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
        io::ErrorKind::NotFound => ErrorCode::NotFound,
        io::ErrorKind::Unsupported => ErrorCode::Unsupported,
        _ => fallback,
    };
    error(code, err.to_string())
}

fn indexed_error(index: usize, err: Error) -> Error {
    Error {
        message: format!("command[{index}]: {}", err.message),
        ..err
    }
}

/// O(page bytes), after serialization. Each string is cut at a UTF-8 boundary.
fn snapshot_page(encoded: &str, cursor: usize) -> Result<Value, Error> {
    if cursor >= encoded.len() || !encoded.is_char_boundary(cursor) {
        return Err(error(
            ErrorCode::InvalidArgument,
            "invalid project page cursor",
        ));
    }
    let end = encoded.floor_char_boundary((cursor + PAGE_BYTES).min(encoded.len()));
    let mut chunks = Vec::new();
    let mut start = cursor;
    while start < end {
        let next = encoded.floor_char_boundary((start + PAGE_STRING_BYTES).min(end));
        chunks.push(&encoded[start..next]);
        start = next;
    }
    Ok(serde_json::json!({
        "projectChunks": chunks,
        "nextCursor": (end < encoded.len()).then_some(end)
    }))
}

// The frame writer serializes the Value in Response. Measure that same
// representation, including the precision used for f32 values converted to Value.
fn project_payload(project: &Project) -> Result<Value, Error> {
    serde_json::to_value(project).map_err(|err| error(ErrorCode::IoError, err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unix;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use xyn_protocol::tool_request;

    const TRACK: &str = "00000000-0000-4000-8000-000000000100";

    struct MockEngine;

    impl EngineControl for MockEngine {
        fn has_plugin_descriptor(&self, _: &str) -> bool {
            true
        }

        fn apply(&mut self, _: &Command) -> Result<(), Error> {
            Ok(())
        }

        fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
            Ok(())
        }
    }

    fn request(id: &str, command: &str, args: Value) -> Request {
        tool_request(id.into(), command.into(), args, None)
    }

    fn parameter(instance: &str, index: usize) -> Request {
        let parameter_id = format!("{}{index:04}", "🎛".repeat(124));
        request(
            &format!("parameter-{index}"),
            "fx.setParam",
            json!({
                "trackId": TRACK, "instanceId": instance, "parameterId": parameter_id, "value": 0.1,
            }),
        )
    }

    fn native_snapshot(session: &mut Session<MockEngine>) -> (Response, usize) {
        let (mut client, server) = UnixStream::pair().unwrap();
        std::thread::scope(|scope| {
            let server = scope.spawn(|| unix::serve_client(server, session));
            let frame = serde_json::to_vec(&request("snapshot", "project.get", json!({}))).unwrap();
            client
                .write_all(&(frame.len() as u32).to_be_bytes())
                .unwrap();
            client.write_all(&frame).unwrap();
            let mut header = [0; 4];
            client.read_exact(&mut header).unwrap();
            let size = u32::from_be_bytes(header) as usize;
            assert!(size <= MAX_MESSAGE_BYTES);
            let mut payload = vec![0; size];
            client.read_exact(&mut payload).unwrap();
            server.join().unwrap().unwrap();
            (serde_json::from_slice(&payload).unwrap(), size)
        })
    }

    struct LaunchEngine;

    impl EngineControl for LaunchEngine {
        fn apply(&mut self, _: &Command) -> Result<(), Error> {
            Ok(())
        }

        fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
            Ok(())
        }

        fn launch_session(&mut self, _: &xyn_protocol::LaunchPlan) -> Result<(), Error> {
            Ok(())
        }
    }

    #[test]
    fn a_scene_launch_notification_keeps_the_loop_and_next_marker() {
        const PATTERN: &str = "00000000-0000-4000-8000-000000000101";
        const SCENE: &str = "00000000-0000-4000-8000-000000000102";
        const MARKER: &str = "00000000-0000-4000-8000-000000000103";
        let mut session = Session::new(LaunchEngine);
        for (id, command, args) in [
            (
                "track",
                "track.create",
                json!({"trackId":TRACK,"name":"Kick"}),
            ),
            (
                "pattern",
                "pattern.create",
                json!({"patternId":PATTERN,"name":"Verse"}),
            ),
            (
                "scene",
                "scene.create",
                json!({"sceneId":SCENE,"name":"One"}),
            ),
            (
                "slot",
                "slot.set",
                json!({"sceneId":SCENE,"trackId":TRACK,"content":{"kind":"pattern","patternId":PATTERN}}),
            ),
            (
                "loop",
                "loop.set",
                json!({"startTick":0,"endTick":3840,"enabled":true}),
            ),
            (
                "marker",
                "marker.add",
                json!({"markerId":MARKER,"tick":960,"name":"Turn"}),
            ),
        ] {
            let reply = session.dispatch(request(id, command, args));
            assert_eq!(reply.status, Status::Applied, "{reply:?}");
        }
        let (_, mut events) = session
            .subscribe(&request(
                "events",
                "events.subscribe",
                json!({"kinds":["transport"]}),
            ))
            .unwrap();
        let reply = session.dispatch(request(
            "launch",
            "session.launchScene",
            json!({"sceneId":SCENE,"atTick":0,"quantum":"none"}),
        ));
        assert_eq!(reply.status, Status::Applied, "{reply:?}");
        let crate::events::Delivery::Event(event) = events.next() else {
            panic!("no transport notification for the launch");
        };
        assert_eq!(event.payload["session"]["tick"], 0);
        assert_eq!(event.payload["loop"]["endTick"], 3840);
        assert_eq!(event.payload["nextMarker"]["name"], "Turn");
        // No transport acknowledgment yet, so no mode, position or tempo.
        assert!(event.payload.get("mode").is_none());
    }

    #[test]
    fn mutation_payload_caps_accept_the_boundary_and_refuse_one_byte_more() {
        let mut session = Session::new(MockEngine);
        for (command, max_bytes) in [
            ("track.create", MAX_RECEIPT_BYTES),
            ("automation.setPoints", MAX_POINT_RECEIPT_BYTES),
        ] {
            let sized = |id: &str, total| {
                let mut req = if command == "track.create" {
                    request(id, command, json!({"trackId":TRACK,"name":""}))
                } else {
                    request(
                        id,
                        command,
                        json!({
                            "target":{"kind":"trackGain","trackId":TRACK},
                            "curve":"step","points":[{"tick":0,"value":""}]
                        }),
                    )
                };
                let pad = "x".repeat(total - serde_json::to_vec(&req).unwrap().len());
                if command == "track.create" {
                    req.args["name"] = pad.into();
                } else {
                    req.args["points"][0]["value"] = pad.into();
                }
                assert_eq!(serde_json::to_vec(&req).unwrap().len(), total);
                req
            };
            let accepted_size = session.dispatch(sized(&format!("{command}-at"), max_bytes));
            assert_eq!(
                accepted_size.error.unwrap().code,
                ErrorCode::InvalidArgument
            );
            let over = session.dispatch(sized(&format!("{command}-over"), max_bytes + 1));
            assert_eq!(over.error.unwrap().code, ErrorCode::ResourceLimit);
        }
    }

    #[test]
    fn snapshot_reserve_covers_maximum_native_envelope() {
        let payload = json!({
            "undoDepth": 16,
            "redoDepth": 16,
            "transport": {"mode": "recording", "positionTicks": u32::MAX, "bpm": 100.00000000000001},
        });
        let envelope = Response {
            request_id: "\0".repeat(128), // Six JSON bytes per request ID byte.
            status: Status::Applied,
            revision: u64::MAX,
            result: Some(payload),
            error: None,
        };
        // Subtract the two braces and add the comma that joins the model fields.
        let overhead = serde_json::to_vec(&envelope).unwrap().len() - 1;
        assert_eq!(overhead, 960);
        assert!(overhead <= SNAPSHOT_ENVELOPE_RESERVE);
    }

    #[test]
    fn v1_snapshot_at_old_limit_round_trips_over_native_framing() {
        // Generate a valid v1 payload at the exact old payload limit.
        let mut effects = serde_json::Map::new();
        for effect in 0..17 {
            let instance = format!("00000000-0000-4000-8000-{effect:012}");
            effects.insert(
                instance,
                json!({"pluginId":"fixture","bypass":false,"parameters":{}}),
            );
        }
        let chain: Vec<_> = effects.keys().cloned().collect();
        let mut project = json!({"tracks":{(TRACK):{
            "name":"Mixer","armed":false,"gainDb":0.0,"effects":effects,"effectChain":chain
        }},"routes":{}});
        let limit = MAX_MESSAGE_BYTES - 4096;
        let mut remaining = limit - serde_json::to_vec(&project).unwrap().len();
        let effects = project["tracks"][TRACK]["effects"].as_object_mut().unwrap();
        for effect in effects.values_mut() {
            let parameters = effect["parameters"].as_object_mut().unwrap();
            for index in 0..128 {
                if remaining == 0 {
                    break;
                }
                let overhead = if index == 0 { 6 } else { 7 }; // quotes, colon, 0.5, comma
                let mut width = (remaining - overhead).min(500);
                // Leave room for a unique nonempty key in the final entry.
                if (1..11).contains(&(remaining - overhead - width)) {
                    width -= 11;
                }
                let mut name = format!("{index:04}");
                name.push_str(&"🎛".repeat((width - 4) / 4));
                name.push_str(&"x".repeat((width - 4) % 4));
                parameters.insert(name, json!(0.5));
                remaining -= width + overhead;
            }
        }
        assert_eq!(serde_json::to_vec(&project).unwrap().len(), limit);

        let root = std::env::temp_dir().join(format!("xyn-v1-limit-{}", std::process::id()));
        let dir = TestDirectory(root);
        std::fs::create_dir(&dir.0).unwrap();
        std::fs::write(
            dir.0.join("legacy.json"),
            serde_json::to_vec(&json!({"schemaVersion":1,"project":project})).unwrap(),
        )
        .unwrap();
        let mut session = Session::new(MockEngine)
            .with_project_store(crate::storage::RootedProjectStore::new(&dir.0).unwrap());
        let open = session.dispatch(request(
            "load",
            "project.open",
            json!({"path":"legacy.json"}),
        ));
        assert_eq!(open.status, Status::Applied, "{open:?}");

        let arm = session.dispatch(request(
            "arm",
            "track.set",
            json!({"trackId":TRACK,"arm":true}),
        ));
        assert_eq!(arm.status, Status::Applied, "{arm:?}");

        project["patterns"] = json!({});
        project["clips"] = json!({});
        let (snapshot, _) = native_snapshot(&mut session);
        assert_eq!(snapshot.revision, 2);
        let migrated = snapshot.result.unwrap();
        project["tracks"][TRACK]["kind"] = "audio".into();
        project["tracks"][TRACK]["armed"] = true.into();
        let mut expected_view = project["tracks"][TRACK].clone();
        expected_view.as_object_mut().unwrap().extend(
            json!({
                "pan":0.0,"stereoSeparation":0.0,"phaseInvert":false,"swapLR":false,
                "fxOff":false,"solo":false,"soloSafe":false,"colour":null,"displayOrder":0,
                "meterTap":"postFader","input":null
            })
            .as_object()
            .unwrap()
            .clone(),
        );
        for effect in expected_view["effects"]
            .as_object_mut()
            .unwrap()
            .values_mut()
        {
            effect["displayName"] = json!("fixture");
        }
        assert_eq!(migrated["tracks"][TRACK], expected_view);
        assert_eq!(migrated["tracks"].as_object().unwrap().len(), 2);
        let save = session.dispatch(request(
            "save",
            "project.save",
            json!({"path":"saved.json"}),
        ));
        assert_eq!(save.status, Status::Applied, "{save:?}");
        let saved: Value =
            serde_json::from_slice(&std::fs::read(dir.0.join("saved.json")).unwrap()).unwrap();
        assert_eq!(saved["schemaVersion"], checkpoint::SCHEMA_VERSION);
        assert_eq!(saved["project"]["tracks"][TRACK], project["tracks"][TRACK]);
        assert_eq!(saved["project"]["tracks"].as_object().unwrap().len(), 2);
        for key in ["patterns", "clips", "routes"] {
            assert_eq!(saved["project"][key], project[key]);
        }
    }

    struct TestDirectory(std::path::PathBuf);

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn unsupported_transport_has_no_initial_state() {
        let mut session = Session::new(MockEngine);
        assert_eq!(
            session
                .dispatch(request("play", "transport.play", json!({})))
                .error
                .unwrap()
                .code,
            ErrorCode::Unsupported,
        );
        let (snapshot, _) = native_snapshot(&mut session);
        assert_eq!(snapshot.revision, 0);
        assert_eq!(
            snapshot.result.unwrap().get("transport"),
            Some(&Value::Null)
        );
    }

    #[test]
    fn native_snapshot_pages_when_the_wire_value_outgrows_a_frame() {
        let mut session = Session::new(MockEngine);
        // Seed through the real project validators. The final batch goes through
        // Session and checks every accepted revision over the native transport.
        let mut seed = |request| {
            session
                .project
                .apply(&Command::decode(&request).unwrap())
                .unwrap()
        };
        seed(request(
            "track",
            "track.create",
            json!({"trackId": TRACK, "name": "Mixer"}),
        ));
        for effect in 0..16 {
            let instance = format!("00000000-0000-4000-8000-{effect:012}");
            seed(request(
                "fx",
                "fx.add",
                json!({"trackId": TRACK, "instanceId": instance, "pluginId": "fixture"}),
            ));
            if effect < 15 {
                for index in 0..128 {
                    seed(parameter(&instance, index));
                }
            }
        }

        let instance = "00000000-0000-4000-8000-000000000015";
        let mut largest_full_frame = 0;
        for index in 0..128 {
            let response = session.dispatch(parameter(instance, index));
            assert_eq!(response.status, Status::Applied, "{response:?}");
            let (snapshot, size) = native_snapshot(&mut session);
            assert_eq!(snapshot.status, Status::Applied);
            assert_eq!(snapshot.revision, response.revision);
            let result = snapshot.result.unwrap();
            if result["projectChunks"].is_array() {
                assert!(
                    largest_full_frame > MAX_MESSAGE_BYTES - 8192,
                    "largest full frame: {largest_full_frame}"
                );
                assert!(result["nextCursor"].is_number());
                // Converting f32 values to the response's JSON Value takes more bytes.
                assert!(serde_json::to_vec(&session.project).unwrap().len() < MAX_MESSAGE_BYTES);
                return;
            }
            largest_full_frame = size;
        }
        panic!("test data did not trigger native snapshot paging");
    }
}

#[cfg(test)]
mod render_request_limits {
    use super::*;
    #[test]
    fn both_render_routes_fit_all_sampler_entries_with_a_bounded_receipt() {
        let assets: serde_json::Map<_, _> = (0..128)
            .map(|index| {
                (
                    format!("00000000-0000-4000-8000-{index:012}"),
                    Value::String("a".repeat(64)),
                )
            })
            .collect();
        for route in ["render.export", "render.stems"] {
            let mut request = tool_request(
                "fixture".into(),
                route.into(),
                serde_json::json!({"path":"Mix","samplerAssets":assets}),
                None,
            );
            assert!(check_mutation_size(&request, MAX_RECEIPT_BYTES).is_err());
            assert!(check_mutation_size(&request, mutation_limit(&request)).is_ok());
            request.args["path"] = Value::String("x".repeat(32 * 1024));
            assert!(check_mutation_size(&request, mutation_limit(&request)).is_err());
        }
    }
}
