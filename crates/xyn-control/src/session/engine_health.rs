use std::time::{Duration, Instant};

use serde_json::Value;
use xyn_protocol::{Command, EngineHealth, EngineStatus, Error, ErrorCode, EventKind};

use super::{EngineControl, MAX_ERROR_MESSAGE_BYTES, Session, bundle, error, indexed_error};
use crate::project::Project;

const POLL_INTERVAL: Duration = Duration::from_millis(100);

pub(super) fn bounded_status(mut status: EngineStatus) -> EngineStatus {
    if let EngineHealth::Degraded { reason } | EngineHealth::Failed { reason } = &mut status.health
    {
        reason.truncate(reason.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES));
    }
    if let Some(name) = &mut status.device_name {
        name.truncate(name.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES));
    }
    status
}

fn is_stored_track_edit(command: &Command) -> bool {
    matches!(
        command,
        Command::TrackReorder(_) | Command::TrackSetInput(_)
    )
}

impl<E: EngineControl> Session<E> {
    /// O(adapter status cost + subscribers on change). Called on the session
    /// owner even when no client is making requests.
    pub fn poll_engine(&mut self) {
        if self.last_engine_poll.elapsed() >= POLL_INTERVAL {
            self.refresh_engine();
        }
    }

    fn refresh_engine(&mut self) {
        let mut status = self.engine.status();
        self.last_engine_poll = Instant::now();
        if let Some(reason) = &self.restart_restore_error {
            status.health = EngineHealth::Failed {
                reason: reason.clone(),
            };
        }
        let status = bounded_status(status);
        if self.engine_status != status {
            self.engine_status = status;
            self.events.publish(
                self.revision,
                EventKind::Engine,
                self.engine_status_payload(),
                None,
            );
        }
    }

    pub(super) fn warn_startup(&mut self, err: &Error, engine_failed: bool) {
        let mut reason = format!("project startup recovery: {}", err.message);
        reason.truncate(reason.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES / 2));
        self.startup_warning = Some(reason.clone());
        if engine_failed {
            self.restart_restore_error = Some(reason);
            self.refresh_engine();
        }
    }

    pub(super) fn engine_status_payload(&self) -> Value {
        serde_json::json!(self.engine_status)
    }

    pub(super) fn require_engine(&self) -> Result<(), Error> {
        match &self.engine_status.health {
            EngineHealth::Failed { reason } => {
                Err(error(ErrorCode::EngineUnavailable, reason.clone()))
            }
            _ => Ok(()),
        }
    }

    pub(super) fn call_engine<T>(
        &mut self,
        call: impl FnOnce(&mut E) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.require_engine()?;
        call(&mut self.engine).map_err(|err| {
            self.refresh_engine();
            self.require_engine().err().unwrap_or(err)
        })
    }

    pub(super) fn apply_engine_edit(
        &mut self,
        command: &Command,
        staged: &Project,
    ) -> Result<(), Error> {
        if is_stored_track_edit(command) {
            return Ok(());
        }
        let location = self.plugin_location_for(command)?;
        let after = if self.engine.wants_project(std::slice::from_ref(command)) {
            Some(bundle::engine_payload(staged)?)
        } else {
            None
        };
        self.call_engine(|engine| {
            if let Some(location) = &location {
                engine.resolve_plugin(location);
            }
            match &after {
                Some(project) => engine.apply_with_project(command, project),
                None => engine.apply(command),
            }
        })
    }

    pub(super) fn apply_engine_transaction(
        &mut self,
        commands: &[Command],
        staged: &Project,
    ) -> Result<(), Error> {
        let mut indices = Vec::new();
        let mut forwarded = Vec::new();
        let commands = if commands.iter().any(is_stored_track_edit) {
            for (index, command) in commands.iter().enumerate() {
                if !is_stored_track_edit(command) {
                    indices.push(index);
                    forwarded.push(command.clone());
                }
            }
            if forwarded.is_empty() {
                return Ok(());
            }
            forwarded.as_slice()
        } else {
            commands
        };
        let after = if self.engine.wants_project(commands) {
            Some(bundle::engine_payload(staged)?)
        } else {
            None
        };
        let locations = commands
            .iter()
            .enumerate()
            .map(|(index, command)| {
                self.plugin_location_for(command)
                    .map_err(|err| indexed_error(indices.get(index).copied().unwrap_or(index), err))
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.call_engine(|engine| {
            for location in locations.iter().flatten() {
                engine.resolve_plugin(location);
            }
            match &after {
                Some(project) => engine.apply_transaction_with_project(commands, project),
                None => engine.apply_transaction(commands),
            }
            .map_err(|(index, err)| match index {
                Some(index) => indexed_error(indices.get(index).copied().unwrap_or(index), err),
                None => err,
            })
        })
    }

    /// O(project snapshot + adapter restart and restore + subscribers on change).
    pub(super) fn restart_engine(&mut self) -> Result<Value, Error> {
        let snapshot = bundle::engine_payload(&self.project)?;
        let context = self.project_context(self.bundle_origin.as_deref());
        if let Err(err) = self.engine.restart() {
            self.refresh_engine();
            return Err(err);
        }
        self.launches = Default::default();
        self.transport = None;
        self.events.publish(
            self.revision,
            EventKind::Transport,
            serde_json::json!({"reset":true,"loop":self.project.loop_region(),
                "nextMarker":self.project.next_marker(self.session_tick())}),
            None,
        );
        self.refresh_meter_bus();
        let locations = self.restore_plugin_locations(&self.project);
        let restored = super::plugins::restore_with_plugins(
            &mut self.engine,
            &snapshot,
            &context,
            &locations,
            true,
        );
        self.restart_restore_error = restored.as_ref().err().map(|err| {
            let reason = &err.message;
            format!(
                "project restore after restart failed: {}",
                &reason[..reason.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES)]
            )
        });
        self.refresh_engine();
        restored?;
        self.require_engine()?;
        self.recording_pending = self.engine.has_pending_takes();
        Ok(self.engine_status_payload())
    }
}
