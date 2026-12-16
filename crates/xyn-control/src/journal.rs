//! Data-only recovery records, written and replayed on the control thread.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use xyn_protocol::{
    Command, Error, ErrorCode, MAX_TRANSACTION_COMMANDS, TransactionCommand, tool_request,
};

use crate::{
    checkpoint,
    project::{Project, error},
    storage::{MAX_CHECKPOINT_FILE_BYTES, MAX_JOURNAL_BYTES, ProjectFileAccess},
};

const MAX_RECORDS: usize = 4096;
const MAX_RECORD_BYTES: usize = MAX_CHECKPOINT_FILE_BYTES + 1024;
// Check a joined pair of maximum-size records without hashing arbitrary tails.
const MAX_CHECKSUM_FRAME_BYTES: usize = 2 * MAX_RECORD_BYTES;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CheckpointId {
    revision: u64,
    checksum: u32,
}

/// Proof that the immediately preceding journal is represented in a checkpoint.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct JournalCoverage {
    checkpoint: CheckpointId,
    last_revision: u64,
    bytes: usize,
    checksum: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record<P> {
    checkpoint: CheckpointId,
    previous_revision: u64,
    revision: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    asset_paths_from_root: bool,
    edit: Edit<P>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Edit<P> {
    Commands {
        commands: Vec<TransactionCommand>,
    },
    Undo {
        project: P,
        #[serde(default = "legacy_history_schema", rename = "schemaVersion")]
        schema_version: u32,
    },
    Redo {
        project: P,
        #[serde(default = "legacy_history_schema", rename = "schemaVersion")]
        schema_version: u32,
    },
}

fn legacy_history_schema() -> u32 {
    4
}

#[derive(Debug)]
pub(crate) struct Journal {
    checkpoint: CheckpointId,
    revision: u64,
    bytes: usize,
    records: usize,
    prefix_checksum: u32,
    write_failed: bool,
    recovery_incomplete: bool,
}

pub(crate) struct Recovery {
    pub project: Project,
    pub journal: Journal,
    pub warning: Option<String>,
    pub trim_tail: bool,
}

#[derive(Debug)]
struct ReplayFailure {
    reason: String,
    preserve: bool,
}

impl ReplayFailure {
    fn corrupt(reason: &str) -> Self {
        Self {
            reason: reason.into(),
            preserve: false,
        }
    }

    fn incompatible(reason: &str) -> Self {
        Self {
            reason: format!("{reason}; journal preserved"),
            preserve: true,
        }
    }
}

impl From<&str> for ReplayFailure {
    fn from(reason: &str) -> Self {
        Self::corrupt(reason)
    }
}

impl From<Error> for ReplayFailure {
    fn from(err: Error) -> Self {
        if matches!(
            err.code,
            ErrorCode::Unsupported | ErrorCode::ResourceLimit | ErrorCode::LoadFailed
        ) {
            Self::incompatible(&err.message)
        } else {
            Self::corrupt(&err.message)
        }
    }
}

impl Journal {
    /// O(checkpoint bytes) to bind future records to the exact checkpoint.
    pub fn for_checkpoint(bytes: &[u8], revision: u64) -> Self {
        Self {
            checkpoint: CheckpointId {
                revision,
                checksum: checksum(bytes),
            },
            revision,
            bytes: 0,
            records: 0,
            prefix_checksum: 0,
            write_failed: false,
            recovery_incomplete: false,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn record_count(&self) -> usize {
        self.records
    }

    pub fn valid_bytes(&self) -> usize {
        self.bytes
    }

    pub fn coverage(&self) -> Option<JournalCoverage> {
        (self.records != 0).then_some(JournalCoverage {
            checkpoint: self.checkpoint,
            last_revision: self.revision,
            bytes: self.bytes,
            checksum: self.prefix_checksum,
        })
    }

    pub fn check_recovery_complete(&self) -> Result<(), Error> {
        if self.recovery_incomplete {
            return Err(error(
                ErrorCode::IoError,
                "journal recovery is incomplete; save a copy at a new path",
            ));
        }
        Ok(())
    }

    pub fn mark_write_failed(&mut self) {
        self.write_failed = true;
    }

    /// A fresh checkpoint's journal is writable once the previous bytes are durably gone.
    pub fn resume_after_checkpoint_cleanup(&mut self) {
        debug_assert_eq!(self.records, 0);
        self.write_failed = false;
    }

    /// O(edit bytes) plus one bounded checksum and serialization. Run before engine apply.
    pub fn prepare(&self, revision: u64, edit: Edit<&Project>) -> Result<Vec<u8>, Error> {
        self.check_recovery_complete()?;
        if self.write_failed {
            return Err(error(
                ErrorCode::IoError,
                "journal unavailable; save the project before editing again",
            ));
        }
        if self.records == MAX_RECORDS {
            return Err(journal_full());
        }
        let asset_paths_from_root = matches!(&edit, Edit::Commands { commands }
            if commands.iter().any(|entry| entry.command == "asset.register"));
        let json = serde_json::to_vec(&Record {
            checkpoint: self.checkpoint,
            previous_revision: self.revision,
            revision,
            asset_paths_from_root,
            edit,
        })
        .map_err(|err| error(ErrorCode::IoError, err.to_string()))?;
        let mut bytes = format!("{:08x} ", checksum(&json)).into_bytes();
        bytes.extend(json);
        bytes.push(b'\n');
        if bytes.len() > MAX_RECORD_BYTES || self.bytes + bytes.len() > MAX_JOURNAL_BYTES {
            return Err(journal_full());
        }
        Ok(bytes)
    }

    /// O(record bytes) plus a synchronous storage flush, after the engine applies the edit.
    pub fn append(
        &mut self,
        files: &dyn ProjectFileAccess,
        revision: u64,
        bytes: &[u8],
    ) -> Result<(), std::io::Error> {
        if let Err(err) = files.append_journal(self.bytes, bytes) {
            self.mark_write_failed();
            return Err(err);
        }
        self.revision = revision;
        self.bytes += bytes.len();
        self.prefix_checksum = extend_checksum(self.prefix_checksum, bytes);
        self.records += 1;
        Ok(())
    }

    /// Replay a validated prefix in O(bytes + sum of model validation costs).
    pub fn recover(
        mut self,
        mut project: Project,
        bytes: &[u8],
        coverage: Option<JournalCoverage>,
    ) -> Recovery {
        let mut warning = None;
        let mut trim_tail = false;
        for line in bytes.split_inclusive(|&byte| byte == b'\n') {
            let parsed = decode_line(line).and_then(|record| {
                if self.bytes + line.len() > MAX_JOURNAL_BYTES || self.records == MAX_RECORDS {
                    return Err(ReplayFailure::incompatible("journal limit exceeded"));
                }
                if self.bytes == 0
                    && record.checkpoint != self.checkpoint
                    && !covered_by_checkpoint(
                        bytes,
                        record.checkpoint,
                        self.checkpoint.revision,
                        coverage,
                    )
                {
                    return Err(ReplayFailure::incompatible(
                        "records belong to a different checkpoint",
                    ));
                }
                self.replay_record(&project, record)
            });
            match parsed {
                Ok((updated, revision)) => {
                    project = updated;
                    self.revision = revision;
                    self.bytes += line.len();
                    self.prefix_checksum = extend_checksum(self.prefix_checksum, line);
                    self.records += 1;
                }
                Err(failure) => {
                    warning = Some(format!(
                        "journal recovery stopped at byte {}: {}",
                        self.bytes, failure.reason
                    ));
                    trim_tail = !failure.preserve;
                    if failure.preserve {
                        self.recovery_incomplete = true;
                    }
                    break;
                }
            }
        }
        Recovery {
            project,
            journal: self,
            warning,
            trim_tail,
        }
    }

    fn replay_record(
        &self,
        project: &Project,
        record: Record<Value>,
    ) -> Result<(Project, u64), ReplayFailure> {
        if record.checkpoint != self.checkpoint {
            return Err("record belongs to a different checkpoint".into());
        }
        if record.previous_revision != self.revision || record.revision <= self.revision {
            return Err("revision chain is broken".into());
        }
        let staged = match record.edit {
            Edit::Commands { commands } => {
                replay_edits(project, commands, record.asset_paths_from_root)
            }
            Edit::Undo {
                project,
                schema_version,
            }
            | Edit::Redo {
                project,
                schema_version,
            } => checkpoint::decode_project(project, schema_version),
        }?;
        // Old schemas used their own wire projection. Canonical storage sizing
        // allows bounded migration growth while preserving acknowledged edits.
        checkpoint::check_history_size(&staged)?;
        Ok((staged, record.revision))
    }
}

/// O(journal bytes). A durable checkpoint may already cover the old journal
/// after a crash between rename and clearing it.
fn covered_by_checkpoint(
    bytes: &[u8],
    old: CheckpointId,
    saved_revision: u64,
    coverage: Option<JournalCoverage>,
) -> bool {
    let Some(coverage) = coverage else {
        return false;
    };
    if bytes.len() > MAX_JOURNAL_BYTES
        || old != coverage.checkpoint
        || bytes.len() != coverage.bytes
        || checksum(bytes) != coverage.checksum
        || coverage.last_revision > saved_revision
    {
        return false;
    }
    let mut previous = old.revision;
    for (index, line) in bytes.split_inclusive(|&byte| byte == b'\n').enumerate() {
        let Ok(record) = decode_line(line) else {
            return false;
        };
        if index >= MAX_RECORDS
            || record.checkpoint != old
            || record.previous_revision != previous
            || record.revision <= previous
            || record.revision > saved_revision
        {
            return false;
        }
        previous = record.revision;
    }
    previous == coverage.last_revision
}

/// O(record bytes) up to the checksum budget. Verify the frame and checksum
/// before classifying a line as incompatible. JSON parsing has a smaller bound.
fn decode_line(line: &[u8]) -> Result<Record<Value>, ReplayFailure> {
    let frame_bytes = line.len();
    if frame_bytes > MAX_CHECKSUM_FRAME_BYTES {
        return Err("journal frame exceeds checksum limit".into());
    }
    let line = line.strip_suffix(b"\n").ok_or("incomplete record")?;
    let (sum, body) = line.split_at_checked(9).ok_or("missing checksum")?;
    let sum = sum.strip_suffix(b" ").ok_or("invalid checksum separator")?;
    let sum = std::str::from_utf8(sum)
        .ok()
        .and_then(|sum| u32::from_str_radix(sum, 16).ok())
        .ok_or("invalid checksum")?;
    if checksum(body) != sum {
        return Err("checksum mismatch".into());
    }
    if frame_bytes > MAX_RECORD_BYTES {
        return Err(ReplayFailure::incompatible(
            "journal record exceeds size limit",
        ));
    }
    xyn_protocol::check_json_limits(body)
        .map_err(|limit| ReplayFailure::incompatible(&limit.to_string()))?;
    serde_json::from_slice(body).map_err(|err| {
        if err.is_data() {
            ReplayFailure::incompatible("unsupported journal record structure")
        } else {
            ReplayFailure::corrupt("invalid record JSON")
        }
    })
}

fn replay_edits(
    project: &Project,
    commands: Vec<TransactionCommand>,
    root_relative: bool,
) -> Result<Project, Error> {
    if commands.is_empty() || commands.len() > MAX_TRANSACTION_COMMANDS {
        return Err(error(
            ErrorCode::InvalidArgument,
            "invalid journal edit count",
        ));
    }
    let mut staged = project.clone();
    for entry in commands {
        let request = tool_request(String::new(), entry.command, entry.args, None);
        let command = Command::decode(&request)?;
        if !command.is_reversible() {
            return Err(error(
                ErrorCode::InvalidArgument,
                "journal contains a non-edit route",
            ));
        }
        staged.apply(&command)?;
        if !root_relative && let Command::AssetRegister(args) = command {
            staged.restore_legacy_asset_scope(&args.sha256);
        }
    }
    Ok(staged)
}

fn journal_full() -> Error {
    error(
        ErrorCode::ResourceLimit,
        "journal is full; save the project before editing again",
    )
}

/// CRC-32/ISO-HDLC over exact record bytes, for detection of accidental corruption.
fn checksum(bytes: &[u8]) -> u32 {
    extend_checksum(0, bytes)
}

fn extend_checksum(prefix: u32, bytes: &[u8]) -> u32 {
    let mut crc = !prefix;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn checksummed_record_cannot_invoke_file_or_transport_routes() {
        let initial = Journal::for_checkpoint(b"test checkpoint", 0);
        for (command, args) in [
            ("project.open", json!({"path":"never-read.json"})),
            ("transport.record", json!({})),
        ] {
            let bytes = initial
                .prepare(
                    1,
                    Edit::Commands {
                        commands: vec![TransactionCommand {
                            command: command.into(),
                            args,
                        }],
                    },
                )
                .unwrap();
            let recovered = Journal::for_checkpoint(b"test checkpoint", 0).recover(
                Project::default(),
                &bytes,
                None,
            );
            assert!(recovered.warning.unwrap().contains("non-edit route"));
            assert!(recovered.trim_tail);
            assert_eq!(recovered.journal.revision(), 0);
        }
    }

    #[test]
    fn journal_accepts_record_and_storage_caps_then_refuses_one_over() {
        let mut journal = Journal::for_checkpoint(b"checkpoint", 0);
        let edit = || Edit::Commands { commands: vec![] };
        let record = journal.prepare(1, edit()).unwrap();
        let body = &record[9..record.len() - 1];
        let mut padded = body.to_vec();
        padded.resize(MAX_RECORD_BYTES - 10, b' ');
        let mut line = format!("{:08x} ", checksum(&padded)).into_bytes();
        line.extend(padded);
        line.push(b'\n');
        assert!(decode_line(&line).is_ok());
        let oversized = large_record(&journal, 0, 1, MAX_RECORD_BYTES + 1);
        let failure = decode_line(&oversized).unwrap_err();
        assert!(failure.reason.contains("size limit"));
        assert!(failure.preserve);
        journal.bytes = MAX_JOURNAL_BYTES - record.len();
        journal.records = MAX_RECORDS - 1;
        assert!(journal.prepare(1, edit()).is_ok());
        journal.bytes += 1;
        assert_eq!(
            journal.prepare(1, edit()).unwrap_err().code,
            ErrorCode::ResourceLimit
        );
        journal.bytes = 0;
        journal.records += 1;
        assert_eq!(
            journal.prepare(1, edit()).unwrap_err().code,
            ErrorCode::ResourceLimit
        );
    }

    #[test]
    fn incompatible_checksummed_record_is_preserved() {
        let checkpoint = b"test checkpoint";
        let journal = Journal::for_checkpoint(checkpoint, 0);
        let body = serde_json::to_vec(&json!({
            "checkpoint":journal.checkpoint, "previousRevision":0, "revision":1,
            "edit":{"kind":"futureEdit"}
        }))
        .unwrap();
        let mut bytes = format!("{:08x} ", checksum(&body)).into_bytes();
        bytes.extend(body);
        bytes.push(b'\n');
        let result = journal.recover(Project::default(), &bytes, None);
        assert!(!result.trim_tail);
        assert!(result.warning.unwrap().contains("journal preserved"));
    }

    /// Make a checksummed historical record with valid trailing JSON whitespace.
    fn large_record(journal: &Journal, previous: u64, revision: u64, len: usize) -> Vec<u8> {
        let mut body = serde_json::to_vec(&json!({
            "checkpoint":journal.checkpoint, "previousRevision":previous, "revision":revision,
            "edit":{"kind":"commands","commands":[{"command":"track.create","args":{
                "trackId":format!("00000000-0000-4000-8000-{revision:012}"),"name":"New track"
            }}]}
        }))
        .unwrap();
        body.resize(len - 10, b' ');
        let mut line = format!("{:08x} ", checksum(&body)).into_bytes();
        line.extend(body);
        line.push(b'\n');
        line
    }

    #[test]
    fn oversized_checksummed_record_is_preserved_after_validation() {
        let journal = Journal::for_checkpoint(b"test checkpoint", 0);
        let line = large_record(&journal, 0, 1, MAX_RECORD_BYTES + 1);
        let result = journal.recover(Project::default(), &line, None);
        assert!(!result.trim_tail);
        assert!(result.warning.unwrap().contains("journal preserved"));
    }

    #[test]
    fn damaged_newline_between_large_records_is_trimmed_on_writable_open() {
        use crate::{EngineControl, Session, storage::RootedProjectStore};
        use std::{fs, os::unix::fs::OpenOptionsExt};

        struct Mock;
        impl EngineControl for Mock {
            fn apply(&mut self, _: &Command) -> Result<(), Error> {
                Ok(())
            }
            fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
                Ok(())
            }
        }
        let root = std::env::temp_dir().join(format!("xyn-journal-newline-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let start =
            || Session::new(Mock).with_project_store(RootedProjectStore::new(&root).unwrap());
        let call = |session: &mut Session<Mock>, id: &str, route: &str, args| {
            session.dispatch(tool_request(id.into(), route.into(), args, None))
        };
        let mut session = start();
        assert_eq!(
            call(
                &mut session,
                "save",
                "project.save",
                json!({"path":"mix.json"})
            )
            .status,
            xyn_protocol::Status::Applied
        );
        drop(session);
        let checkpoint = fs::read(root.join("mix.json")).unwrap();
        let journal = Journal::for_checkpoint(&checkpoint, 0);
        let mut first = large_record(&journal, 0, 1, MAX_RECORD_BYTES / 2 + 64);
        let second = large_record(&journal, 1, 2, MAX_RECORD_BYTES / 2 + 64);
        assert!(decode_line(&first).is_ok() && decode_line(&second).is_ok());
        *first.last_mut().unwrap() = b' ';
        first.extend(second);
        let dir = root.join(".xyn-journals");
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let file = dir.join("mix.json");
        use std::io::Write;
        fs::OpenOptions::new()
            .mode(0o600)
            .create_new(true)
            .write(true)
            .open(&file)
            .unwrap()
            .write_all(&first)
            .unwrap();
        let mut session = start();
        let open = call(
            &mut session,
            "open",
            "project.open",
            json!({"path":"mix.json"}),
        );
        assert_eq!(open.status, xyn_protocol::Status::Applied);
        assert!(
            open.result.unwrap()["journalWarning"]
                .as_str()
                .unwrap()
                .contains("checksum mismatch")
        );
        assert_eq!(fs::metadata(&file).unwrap().len(), 0);
        let edit = call(
            &mut session,
            "edit",
            "track.create",
            json!({
                "trackId":"00000000-0000-4000-8000-000000000123","name":"After recovery"
            }),
        );
        assert_eq!(edit.status, xyn_protocol::Status::Applied, "{edit:?}");
    }

    #[test]
    fn checksum_matches_crc32_check_vector() {
        assert_eq!(checksum(b"123456789"), 0xcbf4_3926);
    }
}
