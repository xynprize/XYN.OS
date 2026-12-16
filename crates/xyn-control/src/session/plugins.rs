use serde_json::Value;
use xyn_protocol::{Command, Error, ErrorCode};

use super::{EngineControl, ProjectContext, Session, error};
use crate::{PluginLocation, project::Project};

impl<E: EngineControl> Session<E> {
    /// Look up all load requests before handing any of them to the engine.
    pub(super) fn plugin_location_for(
        &self,
        command: &Command,
    ) -> Result<Option<PluginLocation>, Error> {
        let id = match command {
            Command::FxAdd(args) => Some(args.plugin_id.as_str()),
            Command::TrackCreate(args) => args.plugin_id.as_deref(),
            _ => None,
        };
        let Some(id) = id else {
            return Ok(None);
        };
        match self.libraries.plugin_location(id) {
            Some(location) if location.quarantined => {
                Err(error(ErrorCode::PermissionDenied, "plug-in is quarantined"))
            }
            None if self.libraries.has_installed_registry() => Err(error(
                ErrorCode::NotFound,
                "plug-in is not in the installed registry",
            )),
            location => Ok(location),
        }
    }

    pub(super) fn restore_plugin_locations(&self, project: &Project) -> Vec<PluginLocation> {
        project
            .descriptors()
            .into_iter()
            .filter_map(|id| self.libraries.plugin_location(id))
            .filter(|location| !location.quarantined)
            .collect()
    }
}

pub(super) fn restore_with_plugins(
    engine: &mut impl EngineControl,
    snapshot: &Value,
    context: &ProjectContext,
    locations: &[PluginLocation],
    opening: bool,
) -> Result<(), Error> {
    for location in locations {
        engine.resolve_plugin(location);
    }
    engine.restore_project_with_context(snapshot, context, opening)
}
