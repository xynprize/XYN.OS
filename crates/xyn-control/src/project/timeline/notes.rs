use super::{Pattern, Project, error, invalid, ticks, validate_id};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use xyn_protocol::{
    Command, Error, ErrorCode, MAX_NOTE_PAGE, MAX_NOTES_PER_EDIT, MAX_PATTERN_NOTES,
    MAX_PROJECT_NOTES, Note, NotesInRange, PatternNote, QuantizeMode, ResizeAnchor,
};

/// O(1) for a canonical UUID. Derive UUIDv8 from the first 128 SHA-256 bits.
pub(crate) fn generated_note_id(pattern: &str, index: usize) -> String {
    let hash = Sha256::digest(format!("xyn.note:{pattern}:{index}"));
    let mut bytes: [u8; 16] = hash[..16].try_into().expect("digest prefix");
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let value = u128::from_be_bytes(bytes);
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        value >> 96,
        (value >> 80) & 0xffff,
        (value >> 64) & 0xffff,
        (value >> 48) & 0xffff,
        value & 0xffff_ffff_ffff
    )
}

pub(super) fn identified(pattern: &str, index: usize, note: &PatternNote) -> Note {
    Note {
        note_id: generated_note_id(pattern, index),
        start_tick: note.start_tick,
        length_ticks: note.length_ticks,
        pitch: note.pitch,
        velocity: note.velocity,
    }
}

pub(super) fn sort_notes(notes: &mut [Note]) {
    notes.sort_unstable_by(|a, b| {
        (a.start_tick, a.pitch, &a.note_id).cmp(&(b.start_tick, b.pitch, &b.note_id))
    });
}

fn note_error(note: &Note, reason: &str) -> Error {
    invalid(&format!("note {}: {reason}", note.note_id))
}

/// O(n log n) for unique IDs and O(n) for overlaps in ordered notes.
pub(super) fn validate_notes(notes: &[Note], length: u32) -> Result<(), Error> {
    if notes.len() > MAX_PATTERN_NOTES {
        return Err(error(
            ErrorCode::ResourceLimit,
            "pattern note capacity reached",
        ));
    }
    let mut ids = BTreeSet::new();
    let mut last = [None::<(u32, &str)>; 128];
    for note in notes {
        validate_id(&note.note_id)?;
        if !ids.insert(&note.note_id) {
            return Err(note_error(note, "duplicate ID"));
        }
        if note.pitch > 127 || !(1..=127).contains(&note.velocity) || note.length_ticks == 0 {
            return Err(note_error(
                note,
                "expected pitch 0–127, velocity 1–127 and positive length",
            ));
        }
        let end = note
            .start_tick
            .checked_add(note.length_ticks)
            .filter(|end| *end <= length)
            .ok_or_else(|| note_error(note, "exceeds the pattern length"))?;
        let previous = &mut last[usize::from(note.pitch)];
        if let Some((end, id)) = previous
            && *end > note.start_tick
        {
            return Err(note_error(
                note,
                &format!("notes of the same pitch overlap with {id}"),
            ));
        }
        *previous = Some((end, &note.note_id));
    }
    Ok(())
}

fn selection<'a, 'b>(
    ids: &'a [String],
    notes: &'b [Note],
) -> Result<BTreeMap<&'a str, &'b Note>, Error> {
    batch_len(ids.len())?;
    let indexed: BTreeMap<_, _> = notes
        .iter()
        .map(|note| (note.note_id.as_str(), note))
        .collect();
    let mut selected = BTreeMap::new();
    for id in ids {
        let note = indexed
            .get(id.as_str())
            .ok_or_else(|| error(ErrorCode::NotFound, format!("note {id} not found")))?;
        if selected.insert(id.as_str(), *note).is_some() {
            return Err(invalid(&format!("note {id}: repeated selection")));
        }
    }
    Ok(selected)
}

fn batch_len(length: usize) -> Result<(), Error> {
    if length == 0 {
        return Err(invalid("supply at least one note"));
    }
    if length > MAX_NOTES_PER_EDIT {
        return Err(error(
            ErrorCode::ResourceLimit,
            "note edit exceeds 512 notes",
        ));
    }
    Ok(())
}

fn shift(note: &mut Note, tick_delta: i32, pitch_delta: i16) -> Result<(), Error> {
    note.start_tick = note
        .start_tick
        .checked_add_signed(tick_delta)
        .ok_or_else(|| note_error(note, "tick outside the pattern"))?;
    note.pitch = u8::try_from(i32::from(note.pitch) + i32::from(pitch_delta))
        .ok()
        .filter(|pitch| *pitch <= 127)
        .ok_or_else(|| note_error(note, "pitch outside 0–127"))?;
    Ok(())
}

fn quantized(tick: u32, grid: u32, strength: u8, note: &Note) -> Result<u32, Error> {
    let (tick, grid) = (i64::from(tick), i64::from(grid));
    let target = ((tick + grid / 2) / grid) * grid;
    let scaled = (target - tick) * i64::from(strength);
    let delta = (scaled + 50 * scaled.signum()) / 100;
    u32::try_from(tick + delta).map_err(|_| note_error(note, "quantized tick outside the timeline"))
}

impl Project {
    pub(super) fn replace_notes(
        &mut self,
        pattern_id: &str,
        mut notes: Vec<Note>,
    ) -> Result<(), Error> {
        let pattern = self.pattern(pattern_id)?;
        let total = self
            .patterns
            .values()
            .map(|entry| entry.notes.len())
            .sum::<usize>();
        if total - pattern.notes.len() + notes.len() > MAX_PROJECT_NOTES {
            return Err(error(
                ErrorCode::ResourceLimit,
                "project note capacity reached",
            ));
        }
        sort_notes(&mut notes);
        validate_notes(&notes, ticks(pattern.steps.len()))?;
        self.patterns
            .get_mut(pattern_id)
            .expect("validated pattern")
            .notes = notes;
        Ok(())
    }

    /// O((n+k) log(n+k) + patterns) for staging, ordered insertion and validation.
    pub(in crate::project) fn edit_notes(&mut self, command: &Command) -> Result<(), Error> {
        let (pattern_id, ids) = match command {
            Command::NoteAdd(args) => {
                batch_len(args.notes.len())?;
                let mut notes = self.pattern(&args.pattern_id)?.notes.clone();
                notes.extend_from_slice(&args.notes);
                return self.replace_notes(&args.pattern_id, notes);
            }
            Command::NoteRemove(a) => (&a.pattern_id, &a.note_ids),
            Command::NoteMove(a) => (&a.pattern_id, &a.note_ids),
            Command::NoteResize(a) => (&a.pattern_id, &a.note_ids),
            Command::NoteSetVelocity(a) => (&a.pattern_id, &a.note_ids),
            Command::NoteQuantize(a) => (&a.pattern_id, &a.note_ids),
            Command::NoteTranspose(a) => (&a.pattern_id, &a.note_ids),
            Command::NoteDuplicate(a) => (&a.pattern_id, &a.note_ids),
            _ => unreachable!("classified note edit"),
        };
        let Pattern { notes, .. } = self.pattern(pattern_id)?;
        let selected = selection(ids, notes)?;
        let mut result = notes.clone();
        if let Command::NoteDuplicate(args) = command {
            if args.new_note_ids.len() != ids.len() {
                return Err(invalid("supply one fresh ID per selected note"));
            }
            for (id, new_id) in ids.iter().zip(&args.new_note_ids) {
                let mut note = selected[id.as_str()].clone();
                note.note_id.clone_from(new_id);
                shift(&mut note, args.tick_delta, 0)?;
                result.push(note);
            }
        } else if matches!(command, Command::NoteRemove(_)) {
            result.retain(|note| !selected.contains_key(note.note_id.as_str()));
        } else {
            for note in &mut result {
                if selected.contains_key(note.note_id.as_str()) {
                    change(note, command)?;
                }
            }
        }
        self.replace_notes(pattern_id, result)
    }

    /// O(log n + k) with k candidate notes visited in the selected tick range.
    pub(crate) fn notes_in_range(&self, query: &NotesInRange) -> Result<Value, Error> {
        let low = query.min_pitch.unwrap_or(0);
        let high = query.max_pitch.unwrap_or(127);
        if query.start_tick >= query.end_tick || low > high || high > 127 {
            return Err(invalid("invalid note tick or pitch range"));
        }
        let notes = &self.pattern(&query.pattern_id)?.notes;
        let from = notes.partition_point(|note| note.start_tick < query.start_tick);
        let to = notes.partition_point(|note| note.start_tick < query.end_tick);
        let cursor = query.cursor.unwrap_or(0);
        let window = notes[from..to]
            .get(cursor..)
            .ok_or_else(|| invalid("invalid note cursor"))?;
        let mut matches = window
            .iter()
            .enumerate()
            .filter(|(_, note)| (low..=high).contains(&note.pitch));
        let page: Vec<_> = matches
            .by_ref()
            .take(MAX_NOTE_PAGE)
            .map(|(_, note)| note)
            .collect();
        let next = matches.next().map(|(index, _)| cursor + index);
        Ok(json!({"notes":page,"nextCursor":next}))
    }
}

fn change(note: &mut Note, command: &Command) -> Result<(), Error> {
    match command {
        Command::NoteMove(args) => shift(note, args.tick_delta, args.pitch_delta)?,
        Command::NoteTranspose(args) => shift(note, 0, args.semitones)?,
        Command::NoteResize(args) => {
            if args.anchor == Some(ResizeAnchor::End) {
                note.start_tick = note
                    .start_tick
                    .checked_add(note.length_ticks)
                    .and_then(|end| end.checked_sub(args.length_ticks))
                    .ok_or_else(|| note_error(note, "anchored resize starts before the pattern"))?;
            }
            note.length_ticks = args.length_ticks;
        }
        Command::NoteSetVelocity(args) => note.velocity = args.velocity,
        Command::NoteQuantize(args) => {
            if args.grid_ticks == 0 || args.strength > 100 {
                return Err(invalid(
                    "quantize requires a positive grid and strength 0–100",
                ));
            }
            let start = quantized(note.start_tick, args.grid_ticks, args.strength, note)?;
            if args.mode == Some(QuantizeMode::StartAndEnd) {
                let end = quantized(
                    note.start_tick + note.length_ticks,
                    args.grid_ticks,
                    args.strength,
                    note,
                )?;
                note.length_ticks = end
                    .checked_sub(start)
                    .ok_or_else(|| note_error(note, "quantized end precedes start"))?;
            }
            note.start_tick = start;
        }
        _ => unreachable!("classified note change"),
    }
    Ok(())
}
