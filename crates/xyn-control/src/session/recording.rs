use std::{
    fs::{self, DirBuilder},
    io,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use xyn_protocol::{Error, ErrorCode, EventKind, Transaction, tool_request};
pub use xyn_take::external::WaveEncoding;
use xyn_take::{
    ExpectedTake,
    external::{Salvaged, salvage},
    import_take,
};

use super::{EngineControl, MAX_ERROR_MESSAGE_BYTES, Session, error, file_error};
use crate::{fresh_id, project::rooted_asset_path};

/// A closed engine recording and the expected geometry of the capture.
#[derive(Debug, Clone)]
pub struct FinishedTake {
    pub track_id: String,
    pub path: PathBuf,
    pub start_sample: u64,
    pub channels: u16,
    pub sample_rate: u32,
    pub frames: u64,
    pub encoding: WaveEncoding,
    pub capture_offset_frames: Option<i64>,
}

impl<E: EngineControl> Session<E> {
    pub(super) fn finish_recording(&mut self, response: &mut Value) {
        let mut warnings = Vec::new();
        for take in self.engine.recording_finished() {
            match self.import_recorded_take(&take) {
                Ok(None) => {}
                Ok(Some(warning)) => {
                    warnings.push(self.take_warning(&take, ErrorCode::IoError, &warning));
                }
                Err(err) => {
                    warnings.push(self.take_warning(&take, err.code, &err.message));
                }
            }
        }
        if !warnings.is_empty() {
            response["takeWarnings"] = json!(warnings);
        }
    }

    fn import_recorded_take(&mut self, take: &FinishedTake) -> Result<Option<String>, Error> {
        self.require_writer()?;
        let root = self.project_context(None).asset_root.ok_or_else(|| {
            error(
                ErrorCode::Unsupported,
                "recording import requires project storage",
            )
        })?;
        let id = fresh_id().map_err(|err| file_error(err, ErrorCode::IoError))?;
        let cache_dir =
            private_waveform_cache(&root).map_err(|err| file_error(err, ErrorCode::IoError))?;
        let imported = import_take(
            &take.path,
            &ExpectedTake {
                project_root: root,
                cache_dir,
                encoding: take.encoding,
                sample_rate: take.sample_rate,
                channels: take.channels,
                frames: take.frames,
                track_id: take.track_id.clone(),
                clip_id: id.clone(),
                start_sample: take.start_sample,
                capture_offset_frames: take.capture_offset_frames,
            },
        )
        .map_err(|err| error(ErrorCode::LoadFailed, err.to_string()))?;
        let mut commands = imported.commands().to_vec();
        if let Some((hash, path, root_relative)) = self
            .project
            .asset_paths()
            .find(|(hash, _, _)| *hash == imported.asset.sha256)
        {
            let relative = rooted_asset_path(self.bundle_origin.as_deref(), path, root_relative);
            self.store
                .as_deref()
                .expect("configured project storage")
                .verify_asset(&relative, hash)
                .map_err(|err| file_error(err, ErrorCode::IoError))?;
            commands.remove(0);
        }
        let mut request = tool_request(id.clone(), "project.transaction".into(), Value::Null, None);
        request.transaction_id = Some(id);
        let next = self.next_revision()?;
        let warning = self
            .apply_transaction(&request, &Transaction { commands }, next)?
            .and_then(|value| value["journalWarning"].as_str().map(str::to_owned));
        self.events.publish(
            next,
            EventKind::RecordTake,
            json!({
                "trackId":take.track_id,
                "clipId":imported.clip.clip_id,
                "lengthSamples":imported.clip.length_samples,
            }),
            None,
        );
        Ok(warning)
    }

    fn take_warning(&mut self, take: &FinishedTake, code: ErrorCode, reason: &str) -> Value {
        let mut warning = json!({
            "trackId": take.track_id,
            "code": code,
            "reason": &reason[..reason.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES)],
        });
        if let Some(track) = warning["trackId"].as_str() {
            warning["trackId"] = track[..track.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES)].into();
        }
        self.events.publish(
            self.revision,
            EventKind::RecordWarning,
            warning.clone(),
            None,
        );
        warning
    }

    /// Run before accepting clients, with the daemon's writer lock held.
    /// The take library only creates recovered copies in the recording directory.
    pub fn salvage_recordings(&self) {
        let Some(root) = self.project_context(None).asset_root else {
            return;
        };
        let directory = root.join("takes");
        match fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.is_dir() => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => return,
            Ok(_) => {
                eprintln!("xynd: recording recovery directory is not a real directory");
                return;
            }
            Err(err) => {
                eprintln!("xynd: recording recovery directory: {err}");
                return;
            }
        }
        for result in salvage(directory) {
            match result {
                Salvaged::Recovered { copy, frames, .. } => {
                    eprintln!(
                        "xynd: recovered {frames} recording frames in {}",
                        copy.display()
                    );
                }
                Salvaged::Unrecoverable { path, error } => {
                    eprintln!("xynd: recording recovery {}: {error}", path.display());
                }
            }
        }
    }
}

fn private_waveform_cache(root: &Path) -> io::Result<PathBuf> {
    let directory = root.join(".xyn-waveforms");
    match DirBuilder::new().mode(0o700).create(&directory) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    let metadata = fs::symlink_metadata(&directory)?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o777 != 0o700 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "waveform cache must be a private directory",
        ));
    }
    Ok(directory)
}
