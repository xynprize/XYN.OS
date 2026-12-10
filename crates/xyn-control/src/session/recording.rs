use std::{
    fs::{self, DirBuilder},
    io,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use xyn_protocol::{
    Error, ErrorCode, EventKind, MAX_LABEL_CHARS, MAX_PATTERN_NOTES, MAX_PATTERN_STEPS,
    TICKS_PER_BEAT, Transaction, tool_request,
};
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

/// A closed MIDI recording on one track: the notes played, from the moment recording started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishedMidiTake {
    pub track_id: String,
    /// Where recording started on the timeline, in samples at `sample_rate`.
    pub start_sample: u64,
    pub sample_rate: u32,
    /// In the order played; positions are from `start_sample`.
    pub notes: Vec<RecordedNote>,
    /// The engine's own file of the take, if it kept one: removed once the notes are in the
    /// project, kept (and named in the warning) if they could not be.
    pub source: Option<PathBuf>,
}

/// A played note, in samples from its take's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedNote {
    pub start_sample: u64,
    pub length_samples: u64,
    pub pitch: u8,
    pub velocity: u8,
}

const TICKS_PER_STEP: u32 = TICKS_PER_BEAT / 4;
const STEPS_PER_BAR: u32 = 16;
/// The note data one take batch may carry, half a message frame: its model event repeats
/// the commands, and the rest of the frame is the event around them.
const TAKE_BATCH_BYTES: usize = xyn_protocol::MAX_MESSAGE_BYTES / 2;

/// One pattern's worth of a MIDI take: where it goes on the timeline, how long it is, and its
/// notes in ticks from its start.
struct TakePart {
    start_tick: u32,
    steps: u16,
    notes: Vec<Value>,
}

/// Cut a take into patterns of at most 256 steps (and 4,096 notes), each a whole number of
/// bars long and starting on the 16th at or before the first part's start, as FL Studio
/// starts a recorded pattern on the grid. O(notes) time. A note that crosses a cut ends there.
fn take_parts(
    take: &FinishedMidiTake,
    tempo_map: &xyn_protocol::TempoMap,
) -> Result<Vec<TakePart>, Error> {
    let tick = |sample: u64| {
        tempo_map
            .sample_to_tick(sample, take.sample_rate)
            .ok_or_else(|| {
                error(
                    ErrorCode::InvalidArgument,
                    "the take runs past the timeline",
                )
            })
    };
    let origin = tick(take.start_sample)? / TICKS_PER_STEP * TICKS_PER_STEP;
    let max_ticks = u32::from(MAX_PATTERN_STEPS) * TICKS_PER_STEP;
    let mut placed = Vec::with_capacity(take.notes.len());
    for note in &take.notes {
        let at = take.start_sample.saturating_add(note.start_sample);
        let start = tick(at)? - origin;
        let end = tick(at.saturating_add(note.length_samples))?.saturating_sub(origin);
        let velocity = note.velocity.clamp(1, 127);
        if note.pitch <= 127 {
            placed.push((start, end.max(start + 1), note.pitch, velocity));
        }
    }
    // A pattern holds one note of a pitch at a time: a note played again before it ended (or a
    // second controller on the same key) ends the first there; two at once are one.
    placed.sort_unstable_by_key(|&(start, end, pitch, _)| (pitch, start, end));
    let mut kept: Vec<(u32, u32, u8, u8)> = Vec::with_capacity(placed.len());
    for note in placed {
        match kept.last_mut() {
            Some(last) if last.2 == note.2 && last.0 == note.0 => {}
            Some(last) if last.2 == note.2 && note.0 < last.1 => {
                last.1 = note.0;
                kept.push(note);
            }
            _ => kept.push(note),
        }
    }
    let mut placed = kept;
    placed.sort_unstable();
    let mut parts: Vec<TakePart> = Vec::new();
    for (start, end, pitch, velocity) in placed {
        let part_start = start / max_ticks * max_ticks;
        let fits = parts.last().is_some_and(|part| {
            part.start_tick == origin + part_start && part.notes.len() < MAX_PATTERN_NOTES
        });
        if !fits {
            parts.push(TakePart {
                start_tick: origin + part_start,
                steps: 0,
                notes: Vec::new(),
            });
        }
        let part = parts.last_mut().expect("a part");
        let local = start - (part.start_tick - origin);
        let length = (end - start).min(max_ticks - local);
        let bars = (local + length).div_ceil(STEPS_PER_BAR * TICKS_PER_STEP);
        let steps = u16::try_from(bars * STEPS_PER_BAR).unwrap_or(MAX_PATTERN_STEPS);
        part.steps = part.steps.max(steps.min(MAX_PATTERN_STEPS));
        part.notes.push(json!({
            "startTick": local,
            "lengthTicks": length,
            "pitch": pitch,
            "velocity": velocity,
        }));
    }
    Ok(parts)
}

impl<E: EngineControl> Session<E> {
    pub(super) fn finish_recording(&mut self, response: &mut Value) {
        let mut warnings = Vec::new();
        for take in self.engine.midi_recording_finished() {
            match self.import_midi_take(&take) {
                Ok(None) => {}
                Ok(Some(warning)) => warnings.push(self.midi_take_warning(
                    &take.track_id,
                    ErrorCode::IoError,
                    &warning,
                )),
                Err(err) => {
                    warnings.push(self.midi_take_warning(&take.track_id, err.code, &err.message));
                }
            }
        }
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

    /// Turn a MIDI take into patterns placed on its track, as one undoable transaction. If a
    /// pattern cannot be placed (another clip is there), the notes are still kept: the
    /// patterns are made without clips, and the warning says so.
    fn import_midi_take(&mut self, take: &FinishedMidiTake) -> Result<Option<String>, Error> {
        self.require_writer()?;
        if take.notes.is_empty() {
            return Ok(None);
        }
        let parts = take_parts(take, self.project.tempo_map())?;
        let track = self
            .project
            .track_name(&take.track_id)
            .unwrap_or("Track")
            .to_owned();
        // Each part is a pattern (create, notes) and the clip that places it.
        let mut made = Vec::with_capacity(parts.len());
        for part in &parts {
            let pattern = fresh_id().map_err(|err| file_error(err, ErrorCode::IoError))?;
            let bar = part.start_tick / (STEPS_PER_BAR * TICKS_PER_STEP) + 1;
            let name: String = format!("{track} take, bar {bar}")
                .chars()
                .take(MAX_LABEL_CHARS)
                .collect();
            let pattern_commands = [
                json!({"command":"pattern.create","args":{
                    "patternId":pattern,"name":name.trim_end(),"lengthSteps":part.steps.max(1)}}),
                json!({"command":"pattern.setNotes","args":{
                    "patternId":pattern,"notes":part.notes}}),
            ];
            let clip = json!({"command":"clip.place","args":{
                "clipId":fresh_id().map_err(|err| file_error(err, ErrorCode::IoError))?,
                "trackId":take.track_id,"patternId":pattern,"startTick":part.start_tick}});
            let bytes = pattern_commands
                .iter()
                .chain([&clip])
                .map(|command| serde_json::to_vec(command).map_or(usize::MAX, |b| b.len()))
                .fold(0usize, usize::saturating_add);
            made.push((pattern_commands, clip, bytes));
        }
        // One transaction holds at most 32 commands (ten parts with their clips, 160 bars),
        // and its model event must fit one message frame, so dense parts go in smaller
        // batches. One undo takes one batch away. A part alone always fits: 4096 notes are
        // well under the budget.
        let mut batches: Vec<std::ops::Range<usize>> = Vec::new();
        let mut start = 0;
        let mut bytes = 0usize;
        for (index, (_, _, size)) in made.iter().enumerate() {
            if index > start
                && (index - start == 10 || bytes.saturating_add(*size) > TAKE_BATCH_BYTES)
            {
                batches.push(start..index);
                start = index;
                bytes = 0;
            }
            bytes = bytes.saturating_add(*size);
        }
        if start < made.len() {
            batches.push(start..made.len());
        }
        let mut journal = None;
        let mut unplaced = None;
        for batch in batches {
            let parts = &made[batch];
            let patterns: Vec<Value> = parts
                .iter()
                .flat_map(|(pattern, _, _)| pattern.iter().cloned())
                .collect();
            let placed: Vec<Value> = patterns
                .iter()
                .cloned()
                .chain(parts.iter().map(|(_, clip, _)| clip.clone()))
                .collect();
            let warning = match self.commit_take(placed) {
                Ok(warning) => warning,
                // The clips do not fit (another clip is in the way, or the project holds as
                // many as it can): keep the notes as patterns without clips.
                Err(err) => match self.commit_take(patterns) {
                    Ok(warning) => {
                        unplaced = Some(err.message);
                        warning
                    }
                    Err(again) => {
                        return Err(match &take.source {
                            Some(path) => error(
                                again.code,
                                format!(
                                    "{}; the take is kept in {}",
                                    again.message,
                                    path.display()
                                ),
                            ),
                            None => again,
                        });
                    }
                },
            };
            journal = journal.or(warning);
        }
        // A batch that is in the project but not in its journal is lost if the daemon exits
        // before a save, so the file stays until then and the warning names it.
        let journal = match (journal, &take.source) {
            (Some(warning), Some(path)) => Some(format!(
                "{warning}; the take is also kept in {}",
                path.display()
            )),
            (journal, Some(path)) => {
                let _ = fs::remove_file(path);
                journal
            }
            (journal, None) => journal,
        };
        self.events.publish(
            self.revision,
            EventKind::RecordTake,
            json!({"trackId":take.track_id,"notes":take.notes.len(),"placed":unplaced.is_none()}),
            None,
        );
        Ok(match (unplaced, journal) {
            (Some(why), journal) => Some(format!(
                "the notes are kept as a pattern that is not on the track: {why}{}",
                journal.map(|j| format!("; {j}")).unwrap_or_default()
            )),
            (None, journal) => journal,
        })
    }

    fn commit_take(&mut self, commands: Vec<Value>) -> Result<Option<String>, Error> {
        let id = fresh_id().map_err(|err| file_error(err, ErrorCode::IoError))?;
        let mut request = tool_request(id.clone(), "project.transaction".into(), Value::Null, None);
        request.transaction_id = Some(id);
        let next = self.next_revision()?;
        Ok(self
            .apply_transaction(&request, &Transaction { commands }, next)?
            .and_then(|value| value["journalWarning"].as_str().map(str::to_owned)))
    }

    fn midi_take_warning(&mut self, track_id: &str, code: ErrorCode, reason: &str) -> Value {
        let mut warning = json!({
            "trackId": &track_id[..track_id.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES)],
            "code": code,
            "reason": &reason[..reason.floor_char_boundary(MAX_ERROR_MESSAGE_BYTES)],
        });
        warning["kind"] = "midi".into();
        self.events.publish(
            self.revision,
            EventKind::RecordWarning,
            warning.clone(),
            None,
        );
        warning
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
