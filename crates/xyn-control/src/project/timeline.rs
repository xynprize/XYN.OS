use super::{Project, TrackKind, error, invalid, require_space, validate_id, validate_label};
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use xyn_protocol::{
    ClipMove, ClipPlace, ClipResize, DEFAULT_PATTERN_STEPS, Error, ErrorCode, MAX_PATTERN_STEPS,
    Note, PatternCopyMode, PatternCreate, PatternDuplicate, PatternSetNotes, PatternSetSteps,
    TICK_TIME_DENOMINATOR, TICKS_PER_BEAT,
};

mod notes;
pub(crate) use notes::generated_note_id;
use notes::{identified, validate_notes};

const TICKS_PER_STEP: u32 = TICKS_PER_BEAT / 4;
const TICKS_PER_BAR: u32 = TICKS_PER_BEAT * 4;
const MAX_PATTERNS: usize = 128;
const MAX_CLIPS: usize = 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Pattern {
    name: String,
    pub(super) steps: Vec<u8>,
    pub(super) notes: Vec<Note>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Clip {
    pub(super) track_id: String,
    pub(super) pattern_id: String,
    pub(super) start_tick: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(super) offset_ticks: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) length_ticks: Option<u32>,
}

impl Project {
    /// O(patterns). Stable note UUIDs add exactly 48 bytes per validated note.
    pub(crate) fn note_id_storage_bytes(&self) -> usize {
        const NOTE_ID_BYTES: usize = b",\"noteId\":\"00000000-0000-0000-0000-000000000000\"".len();
        self.patterns
            .values()
            .map(|pattern| pattern.notes.len())
            .sum::<usize>()
            * NOTE_ID_BYTES
    }

    /// O(steps + log patterns) time including initialization.
    pub(super) fn create_pattern(&mut self, args: &PatternCreate) -> Result<(), Error> {
        validate_id(&args.pattern_id)?;
        validate_label(&args.name)?;
        if self.patterns.contains_key(&args.pattern_id) {
            return Err(invalid("pattern ID already exists"));
        }
        require_space(self.patterns.len(), MAX_PATTERNS)?;
        let length = args.length_steps.unwrap_or(DEFAULT_PATTERN_STEPS);
        if !(1..=MAX_PATTERN_STEPS).contains(&length) {
            return Err(invalid("pattern step count must be 1–256"));
        }
        self.patterns.insert(
            args.pattern_id.clone(),
            Pattern {
                name: args.name.clone(),
                steps: vec![0; usize::from(length)],
                notes: Vec::new(),
            },
        );
        Ok(())
    }

    /// O(steps + notes log notes + clips × (log clips + log patterns)) to validate a length change.
    pub(super) fn set_pattern_steps(&mut self, args: &PatternSetSteps) -> Result<(), Error> {
        if !(1..=usize::from(MAX_PATTERN_STEPS)).contains(&args.steps.len())
            || args.steps.iter().any(|velocity| *velocity > 127)
        {
            return Err(invalid("supply 1–256 step velocities in 0–127"));
        }
        let pattern = self.pattern(&args.pattern_id)?;
        if pattern.steps.len() != args.steps.len() {
            let length = ticks(args.steps.len());
            validate_notes(&pattern.notes, length)?;
            self.validate_clip_ranges(Some((&args.pattern_id, length)))?;
        }
        self.patterns
            .get_mut(&args.pattern_id)
            .expect("validated pattern")
            .steps
            .clone_from(&args.steps);
        Ok(())
    }

    /// O(notes log notes) validation with O(notes) temporary space.
    pub(super) fn set_pattern_notes(&mut self, args: &PatternSetNotes) -> Result<(), Error> {
        let notes = args
            .notes
            .iter()
            .enumerate()
            .map(|(index, note)| identified(&args.pattern_id, index, note))
            .collect();
        self.replace_notes(&args.pattern_id, notes)
    }

    /// O(patterns log patterns) on bounded labels. Match bare script selectors
    /// case-insensitively and leave enough characters for the copy suffix.
    fn copy_pattern_name(&self, source: &str) -> String {
        let names: BTreeSet<_> = self
            .patterns
            .values()
            .map(|pattern| pattern.name.to_ascii_lowercase())
            .collect();
        for index in 1..=MAX_PATTERNS + 1 {
            let suffix = if index == 1 {
                " Copy".into()
            } else {
                format!(" Copy {index}")
            };
            let base: String = source
                .chars()
                .take(super::MAX_LABEL_CHARS - suffix.len())
                .collect();
            let name = format!("{}{suffix}", base.trim_end());
            if !names.contains(&name.to_ascii_lowercase()) {
                return name;
            }
        }
        unreachable!("there are more candidate suffixes than patterns")
    }

    /// O(notes log notes + clip validation) for independent copies and O(clip
    /// validation) for a linked instance of the same pattern.
    pub(super) fn duplicate_pattern(&mut self, args: &PatternDuplicate) -> Result<(), Error> {
        let source = self
            .clips
            .get(&args.clip_id)
            .ok_or_else(|| error(ErrorCode::NotFound, "source pattern clip not found"))?
            .clone();
        let pattern_id = match (args.mode, args.new_pattern_id.as_deref()) {
            (PatternCopyMode::Linked, None) => source.pattern_id,
            (PatternCopyMode::Independent, Some(new)) => {
                let source = self.pattern(&source.pattern_id)?.clone();
                self.create_pattern(&PatternCreate {
                    pattern_id: new.into(),
                    name: self.copy_pattern_name(&source.name),
                    length_steps: None,
                })?;
                self.patterns.get_mut(new).expect("created pattern").steps = source.steps;
                let mut notes = source.notes;
                for (index, note) in notes.iter_mut().enumerate() {
                    note.note_id = generated_note_id(new, index);
                }
                self.replace_notes(new, notes)?;
                new.into()
            }
            _ => {
                return Err(invalid(
                    "newPatternId is required only for independent copies",
                ));
            }
        };
        self.place_clip(&ClipPlace {
            clip_id: args.new_clip_id.clone(),
            track_id: args.track_id.clone().unwrap_or(source.track_id),
            pattern_id,
            start_tick: Some(args.start_tick),
            offset_ticks: Some(source.offset_ticks),
            length_ticks: source.length_ticks,
            bar: None,
            bar_in_meter: None,
        })
    }

    /// O(clips × tempo points + clips log clips) wrong-range and overlap validation.
    pub(super) fn place_clip(&mut self, args: &ClipPlace) -> Result<(), Error> {
        self.insert_pattern_clip(args)?;
        self.validate_clip_ranges(None)
    }

    pub(super) fn move_pattern_clip(&mut self, args: &ClipMove) -> Result<(), Error> {
        let mut clip = self.pattern_clip(&args.clip_id)?.clone();
        if let Some(track_id) = &args.track_id
            && *track_id != clip.track_id
        {
            let track = self
                .tracks
                .get(track_id)
                .ok_or_else(|| error(ErrorCode::NotFound, "track not found"))?;
            if track.kind != TrackKind::Instrument {
                return Err(invalid("pattern clips can move only to instrument tracks"));
            }
            clip.track_id.clone_from(track_id);
        }
        clip.start_tick = args.start_tick;
        self.replace_pattern_clip(&args.clip_id, clip)
    }

    pub(super) fn resize_pattern_clip(&mut self, args: &ClipResize) -> Result<(), Error> {
        let mut clip = self.pattern_clip(&args.clip_id)?.clone();
        if args.offset_ticks.is_none() && args.length_ticks.is_none() {
            return Err(invalid("supply offsetTicks or lengthTicks"));
        }
        if let Some(offset) = args.offset_ticks {
            let shift = i64::from(offset) - i64::from(clip.offset_ticks);
            clip.start_tick = u32::try_from(i64::from(clip.start_tick) + shift)
                .map_err(|_| invalid("clip start exceeds the timeline"))?;
            clip.offset_ticks = offset;
            if args.length_ticks.is_none()
                && let Some(length) = clip.length_ticks
            {
                clip.length_ticks = Some(
                    u32::try_from(i64::from(length) - shift)
                        .map_err(|_| invalid("clip trim would remove the whole clip"))?,
                );
            }
        }
        if let Some(length) = args.length_ticks {
            clip.length_ticks = length;
        }
        self.replace_pattern_clip(&args.clip_id, clip)
    }

    pub(super) fn remove_pattern_clip(&mut self, id: &str) -> Result<(), Error> {
        self.clips
            .remove(id)
            .map(|_| ())
            .ok_or_else(|| error(ErrorCode::NotFound, "pattern clip not found"))
    }

    fn pattern_clip(&self, id: &str) -> Result<&Clip, Error> {
        self.clips
            .get(id)
            .ok_or_else(|| error(ErrorCode::NotFound, "pattern clip not found"))
    }

    fn replace_pattern_clip(&mut self, id: &str, clip: Clip) -> Result<(), Error> {
        let previous = self
            .clips
            .insert(id.into(), clip)
            .expect("validated clip ID");
        if let Err(err) = self.validate_clip_ranges(None) {
            self.clips.insert(id.into(), previous);
            return Err(err);
        }
        Ok(())
    }

    fn insert_pattern_clip(&mut self, args: &ClipPlace) -> Result<(), Error> {
        validate_id(&args.clip_id)?;
        if self.clips.contains_key(&args.clip_id) || self.audio_clips.contains_key(&args.clip_id) {
            return Err(invalid("clip ID already exists"));
        }
        require_space(self.clips.len(), MAX_CLIPS)?;
        if !self.tracks.contains_key(&args.track_id) {
            return Err(error(ErrorCode::NotFound, "track not found"));
        }
        let start = match (args.start_tick, args.bar, args.bar_in_meter) {
            (Some(tick), None, None) => tick,
            (None, Some(bar), None) => bar
                .checked_mul(TICKS_PER_BAR)
                .ok_or_else(|| invalid("bar exceeds the timeline"))?,
            (None, None, Some(bar)) => self
                .tempo_map
                .bar_tick(bar)
                .ok_or_else(|| invalid("bar exceeds the timeline"))?,
            _ => {
                return Err(invalid(
                    "supply exactly one of startTick, bar or barInMeter",
                ));
            }
        };
        self.pattern(&args.pattern_id)?;
        self.clips.insert(
            args.clip_id.clone(),
            Clip {
                track_id: args.track_id.clone(),
                pattern_id: args.pattern_id.clone(),
                start_tick: start,
                offset_ticks: args.offset_ticks.unwrap_or(0),
                length_ticks: args.length_ticks,
            },
        );
        Ok(())
    }

    pub(super) fn pattern_ticks(&self, id: &str) -> Result<u32, Error> {
        Ok(ticks(self.pattern(id)?.steps.len()))
    }

    fn pattern(&self, id: &str) -> Result<&Pattern, Error> {
        self.patterns
            .get(id)
            .ok_or_else(|| error(ErrorCode::NotFound, "pattern not found"))
    }

    pub(super) fn validate_clip_ranges(&self, resized: Option<(&str, u32)>) -> Result<(), Error> {
        let mut ranges = Vec::with_capacity(self.clips.len() + self.audio_clips.len());
        for clip in self.clips.values() {
            let length = match resized {
                Some((id, length)) if id == clip.pattern_id => length,
                _ => ticks(self.pattern(&clip.pattern_id)?.steps.len()),
            };
            let playable = length
                .checked_sub(clip.offset_ticks)
                .ok_or_else(|| invalid("clip offset exceeds the pattern"))?;
            let length = clip.length_ticks.unwrap_or(playable);
            if length == 0 || length > playable {
                return Err(invalid("clip length exceeds the pattern bounds"));
            }
            ranges.push((
                &clip.track_id,
                TimelineTime(
                    self.tempo_map.time_numerator(clip.start_tick),
                    TICK_TIME_DENOMINATOR,
                ),
                TimelineTime(
                    self.tempo_map
                        .time_numerator(clip_end(clip.start_tick, length)?),
                    TICK_TIME_DENOMINATOR,
                ),
            ));
        }
        for clip in self.audio_clips.values() {
            let rate = u64::from(self.assets[&clip.asset_sha256].sample_rate);
            ranges.push((
                &clip.track_id,
                TimelineTime(clip.start_sample, rate),
                TimelineTime(clip.start_sample + clip.length_samples, rate),
            ));
        }
        ranges.sort_unstable();
        if ranges
            .windows(2)
            .any(|pair| pair[0].0 == pair[1].0 && pair[0].2 > pair[1].1)
        {
            return Err(invalid("clips overlap on the same track"));
        }
        Ok(())
    }

    /// Rebuild using the same validators as live edits.
    pub(super) fn restore_timeline(
        &mut self,
        patterns: BTreeMap<String, Pattern>,
        clips: BTreeMap<String, Clip>,
    ) -> Result<(), Error> {
        for (id, pattern) in patterns {
            self.create_pattern(&PatternCreate {
                pattern_id: id.clone(),
                name: pattern.name,
                length_steps: None,
            })?;
            self.set_pattern_steps(&PatternSetSteps {
                pattern_id: id.clone(),
                steps: pattern.steps,
            })?;
            self.replace_notes(&id, pattern.notes)?;
        }
        for (id, clip) in clips {
            self.insert_pattern_clip(&ClipPlace {
                clip_id: id,
                track_id: clip.track_id,
                pattern_id: clip.pattern_id,
                start_tick: Some(clip.start_tick),
                offset_ticks: Some(clip.offset_ticks),
                length_ticks: clip.length_ticks,
                bar: None,
                bar_in_meter: None,
            })?;
        }
        Ok(())
    }
}

/// Exact time as a fraction of a second. Products fit in u128.
#[derive(Clone, Copy, Eq)]
struct TimelineTime(u64, u64);

impl PartialEq for TimelineTime {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl PartialOrd for TimelineTime {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TimelineTime {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (u128::from(self.0) * u128::from(other.1)).cmp(&(u128::from(other.0) * u128::from(self.1)))
    }
}

fn ticks(steps: usize) -> u32 {
    steps as u32 * TICKS_PER_STEP
}

fn clip_end(start: u32, length: u32) -> Result<u32, Error> {
    start
        .checked_add(length)
        .ok_or_else(|| invalid("clip exceeds the timeline"))
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}
