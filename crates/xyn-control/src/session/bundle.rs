use serde_json::{Value, json};
use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};
use xyn_protocol::{Error, ErrorCode};

use super::{
    ActiveFile, EngineControl, EventKind, ProjectContext, Session, checkpoint, error, file_error,
    project_payload,
};
use crate::{
    history::History,
    project::{Project, rooted_asset_path, validate_label},
    storage::{AssetStatus, SnapshotInfo, validate_path},
};

impl<E: EngineControl> Session<E> {
    pub(super) fn project_context(&self, bundle: Option<&str>) -> ProjectContext {
        let project_root = self
            .store
            .as_deref()
            .and_then(|store| store.asset_root())
            .map(ToOwned::to_owned);
        let asset_root = project_root.as_ref().map(|root| match bundle {
            Some(path) => root.join(path),
            None => root.clone(),
        });
        ProjectContext {
            asset_root,
            bundle: bundle.is_some(),
            project_root,
            project_generation: self.project_generation,
        }
    }

    /// O(instances log descriptors + assets). Unavailable build details remain null.
    pub(super) fn environment(&self, project: &Project) -> Result<Vec<u8>, Error> {
        let plugins: Vec<_> = project
            .descriptors()
            .into_iter()
            .map(|id| {
                let (manifest, hash) = self.manifests.build_info(id);
                json!({"pluginId":id,"buildHash":hash,"manifestVersion":manifest})
            })
            .collect();
        let hashes: Vec<_> = project.asset_paths().map(|(hash, _, _)| hash).collect();
        serde_json::to_vec(&json!({
            "schemaVersion": checkpoint::SCHEMA_VERSION,
            "sampleRate": self.engine.session_sample_rate(),
            "revision": self.revision,
            "plugins":plugins,
            "assets":hashes
        }))
        .map_err(|err| error(ErrorCode::IoError, err.to_string()))
    }

    /// O(model + source bytes). Create a portable copy at a new bundle path.
    pub(super) fn save_as_bundle(&mut self, path: &str) -> Result<Option<Value>, Error> {
        validate_path(path).map_err(bundle_error)?;
        let mut project = self.project.clone();
        let assets = project.portable_assets(self.bundle_origin.as_deref());
        checkpoint::check_history_size(&project)?;
        let checkpoint = checkpoint::encode(&project, self.revision, None)?;
        let environment = self.environment(&project)?;
        self.store
            .as_deref()
            .ok_or_else(|| error(ErrorCode::Unsupported, "project storage is not configured"))?
            .create_bundle(path, &checkpoint, &environment, &assets)
            .map_err(bundle_error)?;
        self.events.publish(
            self.revision,
            EventKind::Project,
            json!({"command":"project.saveAs"}),
            None,
        );
        Ok(Some(json!({"path":path})))
    }

    pub(super) fn snapshot_create(&self, name: &str) -> Result<Option<Value>, Error> {
        validate_snapshot_name(name)?;
        let bundle = self.active_bundle()?;
        let created_unix_seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| error(ErrorCode::IoError, err.to_string()))?
            .as_secs();
        let info = SnapshotInfo {
            name: name.into(),
            revision: self.revision,
            created_unix_seconds,
        };
        let bytes = checkpoint::encode(&self.project, self.revision, None)?;
        bundle
            .files
            .snapshot_create(&info, &bytes)
            .map_err(bundle_error)?;
        Ok(Some(json!(info)))
    }

    pub(super) fn snapshot_list(&self) -> Result<Option<Value>, Error> {
        let infos = self
            .active_bundle()?
            .files
            .snapshot_list()
            .map_err(bundle_error)?;
        Ok(Some(json!({"snapshots":infos})))
    }

    /// O(snapshot bytes + validation). Detach only after the engine accepts the copy.
    pub(super) fn snapshot_restore(
        &mut self,
        name: &str,
        next: u64,
    ) -> Result<Option<Value>, Error> {
        validate_snapshot_name(name)?;
        let bytes = self
            .active_bundle()?
            .files
            .snapshot_read(name)
            .map_err(bundle_error)?;
        let mut saved = checkpoint::decode(&bytes)?;
        checkpoint::check_open_model_size(&saved.project)?;
        self.mark_missing(&mut saved.project);
        let origin = self.bundle_origin.as_deref();
        let payload = engine_payload(&saved.project)?;
        let locations = self.restore_plugin_locations(&saved.project);
        let context = ProjectContext {
            project_generation: next,
            ..self.project_context(origin)
        };
        self.call_engine(|engine| {
            super::plugins::restore_with_plugins(engine, &payload, &context, &locations, true)
        })?;
        self.project = saved.project;
        self.project_generation = next;
        self.active_file = None;
        self.startup_warning = None;
        self.history = History::default();
        self.launches = super::launch::LaunchSchedule::default();
        self.revision = next;
        self.reset_meters();
        self.events
            .opened(next, json!({"command":"project.snapshot.restore"}));
        Ok(Some(
            json!({"unsaved":true, "snapshotRevision":saved.revision}),
        ))
    }

    fn active_bundle(&self) -> Result<&ActiveFile, Error> {
        self.active_file
            .as_ref()
            .filter(|file| file.files.is_bundle())
            .ok_or_else(|| error(ErrorCode::Unsupported, "open a .xyn bundle first"))
    }

    /// O(asset lookups, sibling scans for moved files, and bytes hashed), off the audio thread.
    pub(super) fn audit_project(&self, cursor: usize) -> Result<Option<Value>, Error> {
        enum Entry<'a> {
            Asset(&'a str, &'a str, bool),
            Plugin(Value),
        }
        const PAGE_SIZE: usize = 16;
        let mut remaining = 16 * 1024 * 1024;
        let mut assets = Vec::new();
        let mut plugins = Vec::new();
        let mut entries = self
            .project
            .asset_paths()
            .map(|(sha, path, root_relative)| Entry::Asset(sha, path, root_relative))
            .chain(self.project.missing_plugins().map(Entry::Plugin))
            .skip(cursor);
        let mut read = 0;
        for entry in entries.by_ref().take(PAGE_SIZE) {
            read += 1;
            let (sha, relative, root_relative) = match entry {
                Entry::Asset(sha, relative, root_relative) => (sha, relative, root_relative),
                Entry::Plugin(plugin) => {
                    plugins.push(plugin);
                    continue;
                }
            };
            let store = self.store.as_deref().ok_or_else(|| {
                error(ErrorCode::Unsupported, "project storage is not configured")
            })?;
            let path = rooted_asset_path(self.bundle_origin.as_deref(), relative, root_relative);
            let status = store
                .audit_asset(&path, sha, &mut remaining)
                .map_err(bundle_error)?;
            let entry = match status {
                AssetStatus::Present => continue,
                AssetStatus::Missing => json!({"sha256":sha,"path":relative,"status":"missing"}),
                AssetStatus::Unverified => {
                    json!({"sha256":sha,"path":relative,"status":"unverified"})
                }
                AssetStatus::Changed => json!({"sha256":sha,"path":relative,"status":"changed"}),
                AssetStatus::Moved(found) => {
                    json!({"sha256":sha,"path":relative,"status":"moved","foundPath":found})
                }
            };
            assets.push(entry);
        }
        let next = entries.next().map(|_| cursor + read);
        Ok(Some(
            json!({"assets":assets,"missingPlugins":plugins,"nextCursor":next}),
        ))
    }

    pub(super) fn mark_missing(&self, project: &mut Project) {
        project.mark_missing_plugins(|id| {
            if self.libraries.has_installed_registry() {
                return self
                    .libraries
                    .plugin_location(id)
                    .is_some_and(|location| !location.quarantined);
            }
            self.manifests.has_descriptor(id)
                || self.libraries.has_descriptor(id)
                || self.engine.has_plugin_descriptor(id)
        });
    }
}

pub(super) fn engine_payload(project: &Project) -> Result<Value, Error> {
    let mut model = project_payload(project)?;
    project.decorate_missing_plugins(&mut model, true);
    project.omit_hardware_inputs(&mut model);
    Ok(model)
}

fn validate_snapshot_name(name: &str) -> Result<(), Error> {
    validate_label(name)?;
    if name.contains(['/', '\\']) || matches!(name, "." | "..") {
        return Err(error(
            ErrorCode::InvalidArgument,
            "snapshot names must be plain labels",
        ));
    }
    Ok(())
}

fn bundle_error(err: io::Error) -> Error {
    match err.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::FileTooLarge => {
            error(ErrorCode::ResourceLimit, err.to_string())
        }
        io::ErrorKind::AlreadyExists | io::ErrorKind::InvalidInput => {
            error(ErrorCode::InvalidArgument, err.to_string())
        }
        _ => file_error(err, ErrorCode::IoError),
    }
}
