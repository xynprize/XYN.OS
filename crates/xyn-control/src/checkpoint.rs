use serde::{Deserialize, Serialize};
use serde_json::Value;
use xyn_protocol::{Error, ErrorCode};

mod strict_json;

use crate::{
    journal::JournalCoverage,
    project::{Project, error},
    storage::{MAX_CHECKPOINT_BYTES, MAX_CHECKPOINT_FILE_BYTES},
};

pub(crate) const SCHEMA_VERSION: u32 = 16;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckpointRef<'a> {
    schema_version: u32,
    project: &'a Project,
    revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    journal_coverage: Option<JournalCoverage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Checkpoint {
    schema_version: u32,
    project: Value,
    revision: Option<u64>,
    journal_coverage: Option<JournalCoverage>,
}

pub(crate) struct DecodedCheckpoint {
    pub project: Project,
    pub revision: u64,
    pub journal_coverage: Option<JournalCoverage>,
}

/// O(model bytes) serialization, with space for the checkpoint envelope.
pub(crate) fn encode(
    project: &Project,
    revision: u64,
    journal_coverage: Option<JournalCoverage>,
) -> Result<Vec<u8>, Error> {
    let bytes = serde_json::to_vec(&CheckpointRef {
        schema_version: SCHEMA_VERSION,
        project,
        revision,
        journal_coverage,
    })
    .map_err(|err| error(ErrorCode::IoError, err.to_string()))?;
    check_file_size(&bytes)?;
    Ok(bytes)
}

/// O(file bytes + object-key lookups) for parsing, plus migration and validation.
/// The open path separately checks whether the canonical model fits its budget.
pub(crate) fn decode(bytes: &[u8]) -> Result<DecodedCheckpoint, Error> {
    check_file_size(bytes)?;
    xyn_protocol::check_json_limits(bytes)
        .map_err(|limit| error(ErrorCode::ResourceLimit, limit.to_string()))?;
    let checkpoint = parse_checkpoint(bytes)?;
    if !matches!(checkpoint.schema_version, 1..=SCHEMA_VERSION) {
        return Err(error(
            ErrorCode::Unsupported,
            format!(
                "unsupported project schema version {}",
                checkpoint.schema_version
            ),
        ));
    }
    let revision = match (checkpoint.schema_version, checkpoint.revision) {
        (4..=SCHEMA_VERSION, Some(revision)) => revision,
        (1..=3, None) => 0,
        _ => {
            return Err(error(
                ErrorCode::LoadFailed,
                "invalid checkpoint revision for schema version",
            ));
        }
    };
    let project = decode_project(checkpoint.project, checkpoint.schema_version)?;
    Ok(DecodedCheckpoint {
        project,
        revision,
        journal_coverage: checkpoint.journal_coverage,
    })
}

pub(crate) fn decode_project(mut value: Value, version: u32) -> Result<Project, Error> {
    if !matches!(version, 1..=SCHEMA_VERSION) {
        return Err(error(
            ErrorCode::Unsupported,
            format!("unsupported project schema version {}", version),
        ));
    }
    if version < 3 {
        migrate_mixer(&mut value, version)?;
    }
    if version < 5 {
        let fields = value
            .as_object_mut()
            .ok_or_else(|| error(ErrorCode::LoadFailed, "project must be a JSON object"))?;
        for (name, value) in [
            ("assets", serde_json::json!({})),
            ("audioClips", serde_json::json!({})),
            (
                "tempoMap",
                serde_json::json!(xyn_protocol::TempoMap::default()),
            ),
        ] {
            if fields.insert(name.into(), value).is_some() {
                return Err(error(
                    ErrorCode::LoadFailed,
                    "legacy project contains arrangement extensions",
                ));
            }
        }
    }
    if version < 6 {
        let fields = value
            .as_object_mut()
            .ok_or_else(|| error(ErrorCode::LoadFailed, "project must be a JSON object"))?;
        if fields
            .insert("automationLanes".into(), serde_json::json!({}))
            .is_some()
        {
            return Err(error(
                ErrorCode::LoadFailed,
                "legacy project contains automation",
            ));
        }
    }
    if version < 8
        && let Some(patterns) = value.get_mut("patterns").and_then(Value::as_object_mut)
    {
        for (pattern_id, pattern) in patterns {
            if let Some(notes) = pattern.get_mut("notes").and_then(Value::as_array_mut) {
                for (index, note) in notes.iter_mut().enumerate() {
                    let fields = note.as_object_mut().ok_or_else(|| {
                        error(ErrorCode::LoadFailed, "legacy note must be an object")
                    })?;
                    if fields
                        .insert(
                            "noteId".into(),
                            crate::project::generated_note_id(pattern_id, index).into(),
                        )
                        .is_some()
                    {
                        return Err(error(
                            ErrorCode::LoadFailed,
                            "legacy note already has an ID",
                        ));
                    }
                }
            }
        }
    }
    if version < 9 {
        let fields = value
            .as_object_mut()
            .ok_or_else(|| error(ErrorCode::LoadFailed, "project must be an object"))?;
        if fields
            .insert("scenes".into(), serde_json::json!({}))
            .is_some()
            || fields
                .insert("sceneOrder".into(), serde_json::json!([]))
                .is_some()
        {
            return Err(error(
                ErrorCode::LoadFailed,
                "legacy project contains session fields",
            ));
        }
    }
    if version < 11
        && let Some(assets) = value.get("assets").and_then(Value::as_object)
        && assets
            .values()
            .any(|asset| asset.get("rootRelative").is_some() || asset.get("originalPath").is_some())
    {
        return Err(error(
            ErrorCode::LoadFailed,
            "legacy project contains scoped asset fields",
        ));
    }
    if version < 12 && (value.get("loop").is_some() || value.get("markers").is_some()) {
        return Err(error(
            ErrorCode::LoadFailed,
            "legacy project contains loop or markers",
        ));
    }
    if version < 16
        && value
            .get("tracks")
            .and_then(Value::as_object)
            .is_some_and(|tracks| tracks.values().any(|track| track.get("input").is_some()))
    {
        return Err(error(
            ErrorCode::LoadFailed,
            "legacy project contains a hardware input assignment",
        ));
    }
    if version < 15
        && value
            .get("tracks")
            .and_then(Value::as_object)
            .is_some_and(|tracks| tracks.values().any(|track| track.get("sampler").is_some()))
    {
        return Err(error(
            ErrorCode::LoadFailed,
            "legacy project contains an instrument sampler",
        ));
    }
    let project: Project = serde_json::from_value(value).map_err(load_error)?;
    project
        .validate_checkpoint()
        .map_err(|err| error(ErrorCode::LoadFailed, err.message))
}

/// O(previous checkpoint size). Preserve all legacy track IDs and links.
fn migrate_mixer(project: &mut Value, version: u32) -> Result<(), Error> {
    let invalid = |message| error(ErrorCode::LoadFailed, message);
    let object = project
        .as_object_mut()
        .ok_or_else(|| invalid("project must be a JSON object"))?;
    if version == 1 {
        if object.contains_key("patterns") || object.contains_key("clips") {
            return Err(invalid("version 1 projects cannot contain timeline fields"));
        }
        object.insert("patterns".into(), serde_json::json!({}));
        object.insert("clips".into(), serde_json::json!({}));
    }
    if object
        .insert("sends".into(), serde_json::json!({}))
        .is_some()
    {
        return Err(invalid("legacy project cannot contain sends"));
    }
    let tracks = object
        .get_mut("tracks")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| invalid("project tracks must be a JSON object"))?;
    for track in tracks.values_mut() {
        let fields = track
            .as_object_mut()
            .ok_or_else(|| invalid("track must be a JSON object"))?;
        if fields.insert("kind".into(), "audio".into()).is_some() {
            return Err(invalid("legacy track cannot contain a mixer kind"));
        }
    }
    let id = (0..=tracks.len())
        .map(|i| format!("00000000-0000-0000-0000-{i:012x}"))
        .find(|id| !tracks.contains_key(id))
        .expect("a free ID exists");
    tracks.insert(
        id,
        serde_json::json!({
            "kind":"master","name":"Master","armed":false,"gainDb":0,"effects":{},"effectChain":[]
        }),
    );
    Ok(())
}

/// O(model bytes) after migration. Every opened project must fit undo and replay.
pub(crate) fn check_open_model_size(project: &Project) -> Result<(), Error> {
    check_history_size(project).map_err(|err| {
        if err.code == ErrorCode::ResourceLimit {
            error(
                ErrorCode::ResourceLimit,
                "migrated project exceeds the history size limit",
            )
        } else {
            err
        }
    })
}

/// O(model bytes). Open, staged edits, history and replay share the canonical model limit.
pub(crate) fn check_history_size(project: &Project) -> Result<(), Error> {
    let model =
        serde_json::to_vec(project).map_err(|err| error(ErrorCode::IoError, err.to_string()))?;
    if model.len() - project.note_id_storage_bytes() > MAX_CHECKPOINT_BYTES {
        return Err(error(
            ErrorCode::ResourceLimit,
            "project model exceeds size limit",
        ));
    }
    Ok(())
}

/// O(file bytes + object-key lookups). Check object shape and reject duplicate keys before migration.
fn parse_checkpoint(bytes: &[u8]) -> Result<Checkpoint, Error> {
    let doc = strict_json::read(bytes).map_err(load_error)?;
    if !doc.is_object() {
        return Err(error(
            ErrorCode::LoadFailed,
            "checkpoint must be a JSON object",
        ));
    }
    let checkpoint: Checkpoint = serde_json::from_value(doc).map_err(load_error)?;
    if !checkpoint.project.is_object() {
        return Err(error(
            ErrorCode::LoadFailed,
            "project must be a JSON object",
        ));
    }
    Ok(checkpoint)
}

fn check_file_size(bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() > MAX_CHECKPOINT_FILE_BYTES {
        return Err(error(
            ErrorCode::ResourceLimit,
            "project file exceeds size limit",
        ));
    }
    Ok(())
}

fn load_error(err: serde_json::Error) -> Error {
    error(ErrorCode::LoadFailed, err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_envelope_fits_its_allowance_at_maximum_field_widths() {
        let coverage = serde_json::from_value(serde_json::json!({
            "checkpoint": {"revision": u64::MAX, "checksum": u32::MAX},
            "lastRevision": u64::MAX,
            "bytes": usize::MAX,
            "checksum": u32::MAX
        }))
        .unwrap();
        let project = Project::default();
        let bytes = serde_json::to_vec(&CheckpointRef {
            schema_version: u32::MAX,
            project: &project,
            revision: u64::MAX,
            journal_coverage: Some(coverage),
        })
        .unwrap();
        let model_bytes = serde_json::to_vec(&project).unwrap().len();
        assert!(bytes.len() - model_bytes <= MAX_CHECKPOINT_FILE_BYTES - MAX_CHECKPOINT_BYTES);
    }
}
