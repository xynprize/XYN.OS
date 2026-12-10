use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};
use xyn_cli::Result;
use xyn_protocol::{MAX_PATTERN_STEPS, Note, TICKS_PER_BEAT};

use crate::Mixer;

const STEP: u32 = TICKS_PER_BEAT / 4;

#[derive(Debug, Deserialize)]
pub struct Pattern {
    pub name: String,
    pub steps: Vec<u8>,
    pub notes: Vec<Note>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Panel {
    #[default]
    Mixer,
    Steps,
    Notes,
}

#[derive(Debug, Default)]
pub struct Editor {
    pub panel: Panel,
    pattern_id: Option<String>,
    note_id: Option<String>,
    step: usize,
}

#[derive(Debug, Clone, Copy)]
pub enum Edit {
    ToggleStep,
    StepVelocity(i8),
    StepLength(isize),
    MoveNote(i32),
    ResizeNote(i32),
    Transpose(i16),
    Quantize,
}

impl Editor {
    pub fn cycle(&mut self) {
        self.panel = match self.panel {
            Panel::Mixer => Panel::Steps,
            Panel::Steps => Panel::Notes,
            Panel::Notes => Panel::Mixer,
        }
    }

    /// Keep pattern and note identity when a refreshed snapshot reorders them.
    pub fn reconcile(&mut self, patterns: &BTreeMap<String, Pattern>) {
        if self.pattern(patterns).is_none() {
            self.pattern_id = patterns.keys().next().cloned();
            self.note_id = None;
            self.step = 0;
        }
        if let Some(pattern) = self.pattern(patterns) {
            self.step = self.step.min(pattern.steps.len().saturating_sub(1));
            if self.note_index(pattern).is_none() {
                self.note_id = pattern.notes.first().map(|note| note.note_id.clone());
            }
        }
    }

    pub fn select_pattern(&mut self, patterns: &BTreeMap<String, Pattern>, delta: isize) {
        let index = patterns
            .keys()
            .position(|id| Some(id) == self.pattern_id.as_ref())
            .unwrap_or(0);
        let target = index
            .saturating_add_signed(delta)
            .min(patterns.len().saturating_sub(1));
        if index != target {
            self.pattern_id = patterns.keys().nth(target).cloned();
            self.note_id = None;
            self.step = 0;
        }
        self.reconcile(patterns);
    }

    pub fn pattern<'a>(&self, patterns: &'a BTreeMap<String, Pattern>) -> Option<&'a Pattern> {
        patterns.get(self.pattern_id.as_ref()?)
    }

    pub fn note_index(&self, pattern: &Pattern) -> Option<usize> {
        pattern
            .notes
            .iter()
            .position(|note| Some(&note.note_id) == self.note_id.as_ref())
    }

    pub fn step_index(&self) -> usize {
        self.step
    }

    pub fn select_item(&mut self, patterns: &BTreeMap<String, Pattern>, delta: isize) {
        let Some(pattern) = self.pattern(patterns) else {
            return;
        };
        if self.panel == Panel::Steps {
            self.step = self
                .step
                .saturating_add_signed(delta)
                .min(pattern.steps.len().saturating_sub(1));
        } else if self.panel == Panel::Notes {
            let index = self
                .note_index(pattern)
                .unwrap_or(0)
                .saturating_add_signed(delta)
                .min(pattern.notes.len().saturating_sub(1));
            self.note_id = pattern.notes.get(index).map(|note| note.note_id.clone());
        }
    }

    /// O(steps or notes) to resolve the selection and build the revision-checked edit.
    pub fn apply(&mut self, mixer: &mut Mixer, edit: Edit) -> Result<()> {
        let id = self.pattern_id.as_ref().ok_or("select a pattern first")?;
        let pattern = self
            .pattern(&mixer.patterns)
            .ok_or("pattern no longer exists")?;
        let (route, args) = match edit {
            Edit::ToggleStep | Edit::StepVelocity(_) | Edit::StepLength(_) => {
                let mut steps = pattern.steps.clone();
                match edit {
                    Edit::ToggleStep => {
                        let value = steps.get_mut(self.step).ok_or("select a step first")?;
                        *value = if *value == 0 { 100 } else { 0 };
                    }
                    Edit::StepVelocity(delta) => {
                        let value = steps.get_mut(self.step).ok_or("select a step first")?;
                        *value = value.saturating_add_signed(delta).min(127);
                    }
                    Edit::StepLength(delta) => steps.resize(
                        steps
                            .len()
                            .saturating_add_signed(delta)
                            .clamp(1, usize::from(MAX_PATTERN_STEPS)),
                        0,
                    ),
                    _ => unreachable!(),
                }
                // A clamped key press changes nothing. Sending it anyway
                // would record an empty undo entry and clear redo.
                if steps == pattern.steps {
                    return Ok(());
                }
                ("pattern.setSteps", json!({"patternId":id,"steps":steps}))
            }
            _ => {
                let note = self
                    .note_index(pattern)
                    .and_then(|index| pattern.notes.get(index))
                    .ok_or("select a note first")?;
                let mut args = json!({"patternId":id,"noteIds":[note.note_id]});
                let route = match edit {
                    Edit::MoveNote(steps) => {
                        args["tickDelta"] = Value::from(steps.saturating_mul(STEP as i32));
                        args["pitchDelta"] = 0.into();
                        "note.move"
                    }
                    Edit::ResizeNote(steps) => {
                        let length = note
                            .length_ticks
                            .saturating_add_signed(steps.saturating_mul(STEP as i32))
                            .max(1);
                        if length == note.length_ticks {
                            return Ok(());
                        }
                        args["lengthTicks"] = length.into();
                        "note.resize"
                    }
                    Edit::Transpose(semitones) => {
                        args["semitones"] = semitones.into();
                        "note.transpose"
                    }
                    Edit::Quantize => {
                        // Full-strength, start-only quantize leaves an
                        // on-grid note where it is.
                        if note.start_tick.is_multiple_of(STEP) {
                            return Ok(());
                        }
                        args["gridTicks"] = STEP.into();
                        args["strength"] = 100.into();
                        "note.quantize"
                    }
                    _ => unreachable!(),
                };
                (route, args)
            }
        };
        let result = mixer.apply_command(route, args);
        self.reconcile(&mixer.patterns);
        result
    }
}
