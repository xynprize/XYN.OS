use std::{
    io::{self, Write},
    path::Path,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use xyn_script::MAX_SOURCE_BYTES;

use crate::{
    ActionCatalog, KeymapFile, LoadError, Mode, ScriptContext, ScriptDirectory, ScriptError,
    keymap::valid_script_name,
    load_keymap,
    scripts::{directory, lower, open_file, publish, read_text},
};

pub const MAX_STEPS: usize = 32;
pub const MAX_RECORD_TIME: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedAction {
    pub command: String,
    pub args: Value,
}

#[derive(Debug)]
pub enum MacroError {
    Empty,
    StepLimit,
    TimeLimit,
    Unsupported(Vec<String>),
    Script(ScriptError),
    Keymap(LoadError),
    InvalidKeymap,
}

impl std::fmt::Display for MacroError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("macro contains no actions"),
            Self::StepLimit => write!(f, "macro reached its {MAX_STEPS}-step limit"),
            Self::TimeLimit => write!(f, "macro exceeded {} seconds", MAX_RECORD_TIME.as_secs()),
            Self::Unsupported(steps) => {
                write!(f, "cannot reproduce macro actions: {}", steps.join(", "))
            }
            Self::Script(error) => error.fmt(f),
            Self::Keymap(error) => error.fmt(f),
            Self::InvalidKeymap => f.write_str("invalid user keymap"),
        }
    }
}

impl std::error::Error for MacroError {}
impl From<ScriptError> for MacroError {
    fn from(error: ScriptError) -> Self {
        Self::Script(error)
    }
}

#[derive(Debug, Clone, Copy)]
enum Limit {
    Steps,
    Time,
}

impl Limit {
    fn error(self) -> MacroError {
        match self {
            Self::Steps => MacroError::StepLimit,
            Self::Time => MacroError::TimeLimit,
        }
    }
}

#[derive(Debug)]
pub struct MacroRecorder {
    context: ScriptContext,
    started: Instant,
    steps: Vec<RecordedAction>,
    limit: Option<Limit>,
}

impl MacroRecorder {
    pub fn start(context: ScriptContext, now: Instant) -> Self {
        Self {
            context,
            started: now,
            steps: Vec::with_capacity(MAX_STEPS),
            limit: None,
        }
    }

    /// Record an action already dispatched by the host. O(1) amortized,
    /// excluding the host's argument construction. Never receives raw keys.
    pub fn record(
        &mut self,
        mode: Mode,
        now: Instant,
        action: RecordedAction,
    ) -> Result<(), MacroError> {
        self.check_time(now)?;
        if mode == Mode::Typing {
            return Ok(());
        }
        if self.steps.len() == MAX_STEPS {
            self.limit = Some(Limit::Steps);
            return Err(MacroError::StepLimit);
        }
        self.steps.push(action);
        Ok(())
    }

    fn check_time(&mut self, now: Instant) -> Result<(), MacroError> {
        if now.saturating_duration_since(self.started) >= MAX_RECORD_TIME {
            self.limit.get_or_insert(Limit::Time);
        }
        self.limit.map_or(Ok(()), |limit| Err(limit.error()))
    }

    /// Verify against the snapshot taken before recording. Unsupported or
    /// unfaithful sequences cannot create a verified macro.
    pub fn stop(mut self, name: &str, now: Instant) -> Result<VerifiedMacro, MacroError> {
        self.check_time(now)?;
        if self.steps.is_empty() {
            return Err(MacroError::Empty);
        }
        if !valid_script_name(name) {
            return Err(ScriptError::InvalidName.into());
        }
        let mut unsupported = Vec::new();
        let mut source = String::new();
        let mut lines = Vec::new();
        let mut new_ids = Vec::<String>::new();
        for action in &self.steps {
            if references_created_id(&action.args, &new_ids)
                || (self.steps.len() != 1
                    && matches!(
                        action.command.as_str(),
                        "transport.setTempo" | "transport.seek"
                    ))
            {
                unsupported.push(action.command.clone());
            } else if let Some(statement) = emit(action, &self.context.bindings, &mut new_ids) {
                source.push_str(&statement);
                source.push('\n');
                lines.push(source.len());
            } else {
                unsupported.push(action.command.clone());
            }
        }
        if !unsupported.is_empty() {
            return Err(MacroError::Unsupported(unsupported));
        }
        if source.len() > MAX_SOURCE_BYTES {
            return Err(ScriptError::TooLarge.into());
        }
        let mut ids = new_ids.into_iter();
        let names = || {
            self.steps
                .iter()
                .map(|action| action.command.clone())
                .collect()
        };
        let plan = match lower(
            name,
            &source,
            &self.context,
            "macro-verification".into(),
            || ids.next().unwrap_or_else(|| "unexpected-macro-id".into()),
        ) {
            Err(ScriptError::Lower { error, .. }) => {
                let step = lines.partition_point(|&end| end <= error.span.start);
                let failed = self
                    .steps
                    .get(step)
                    .map_or_else(names, |action| vec![action.command.clone()]);
                return Err(MacroError::Unsupported(failed));
            }
            result => result?,
        };
        let expected: Vec<_> = self
            .steps
            .iter()
            .map(|action| json!({"command":action.command,"args":action.args}))
            .collect();
        let single;
        let actual = if plan["command"] == "project.transaction" {
            plan["args"]["commands"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
        } else {
            single = [json!({"command":plan["command"],"args":plan["args"]})];
            &single
        };
        if actual.len() != expected.len()
            || actual.iter().zip(&expected).any(|(a, b)| !same_json(a, b))
            || ids.next().is_some()
        {
            let different: Vec<_> = self
                .steps
                .iter()
                .zip(&expected)
                .enumerate()
                .filter(|(i, (_, command))| {
                    actual
                        .get(*i)
                        .is_none_or(|value| !same_json(value, command))
                })
                .map(|(_, (action, _))| action.command.clone())
                .collect();
            return Err(MacroError::Unsupported(if different.is_empty() {
                names()
            } else {
                different
            }));
        }
        Ok(VerifiedMacro {
            name: name.into(),
            source,
        })
    }
}

// JSON numbers may arrive as integers even when the lowering path uses
// a float. Compare integral representations only within exact f64 range.
fn same_json(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|other| same_json(value, other)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_json(a, b))
        }
        (Value::Number(a), Value::Number(b)) if a.is_f64() != b.is_f64() => {
            let integer = if a.is_f64() { b } else { a };
            integer
                .as_i64()
                .is_some_and(|n| n.unsigned_abs() <= (1 << 53))
                && a.as_f64() == b.as_f64()
        }
        _ => a == b,
    }
}

fn references_created_id(value: &Value, ids: &[String]) -> bool {
    match value {
        Value::String(value) => ids.contains(value),
        Value::Array(values) => values.iter().any(|value| references_created_id(value, ids)),
        Value::Object(values) => values
            .values()
            .any(|value| references_created_id(value, ids)),
        _ => false,
    }
}

// Emit only constructs understood by the pinned XynScript lowerer.
// Verification checks all argument fields, including those unused here.
fn emit(step: &RecordedAction, bindings: &Value, ids: &mut Vec<String>) -> Option<String> {
    let text = |key| Some(Value::String(step.args.get(key)?.as_str()?.into()).to_string());
    let number = |key| Some(step.args.get(key)?.as_number()?.to_string());
    let mut alloc_id = |key| -> Option<()> {
        ids.push(step.args.get(key)?.as_str()?.into());
        Some(())
    };
    Some(match step.command.as_str() {
        "track.set" => {
            let track = step.args["trackId"].as_str()?;
            let slot = bindings["channels"]
                .as_object()?
                .iter()
                .filter(|(_, id)| id.as_str() == Some(track))
                .filter_map(|(slot, _)| slot.parse::<u16>().ok())
                .min()?;
            format!("ch{slot} vol {}dB", number("gainDb")?)
        }
        "fx.add" if step.args["slot"].is_null() => {
            let statement = format!("{}.insert({})", text("trackId")?, text("pluginId")?);
            alloc_id("instanceId")?;
            statement
        }
        "fx.remove" => format!("{}.fx.remove({})", text("trackId")?, text("instanceId")?),
        "bus.create" => {
            let statement = format!("bus({})", text("name")?);
            alloc_id("trackId")?;
            statement
        }
        "route.connect" => {
            let from = step.args["source"]["trackId"].as_str()?;
            let to = step.args["destination"]["trackId"].as_str()?;
            alloc_id("routeId")?;
            format!("{from:?}.route({to:?})")
        }
        "transport.setTempo" => format!("bpm = {}", number("bpm")?),
        "transport.seek" => format!("transport.seekMarker({})", text("markerId")?),
        "loop.set" => format!(
            "loop.set({}, {}, {})",
            number("startTick")?,
            number("endTick")?,
            step.args["enabled"].as_bool()?
        ),
        "loop.clear" => "loop.clear()".into(),
        "marker.add" => format!(
            "marker.add({}, {}, {})",
            text("markerId")?,
            number("tick")?,
            text("name")?
        ),
        "marker.move" => format!("marker.move({}, {})", text("markerId")?, number("tick")?),
        "marker.rename" => format!("marker.rename({}, {})", text("markerId")?, text("name")?),
        "marker.remove" => format!("marker.remove({})", text("markerId")?),
        "tempoMap.setMeter" => format!(
            "tempoMap.setMeter({}, {}, {})",
            number("tick")?,
            number("numerator")?,
            number("denominator")?
        ),
        _ => return None,
    })
}

#[derive(Debug)]
pub struct VerifiedMacro {
    name: String,
    source: String,
}

impl VerifiedMacro {
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn save(&self, scripts: &ScriptDirectory, overwrite: bool) -> Result<(), MacroError> {
        scripts.save(&self.name, &self.source, overwrite)?;
        Ok(())
    }

    /// Bind this verified and saved macro in the user TOML. The edit is
    /// validated as a preset override before atomic publication.
    pub fn bind(
        &self,
        user_file: &Path,
        shortcut: &str,
        preset: KeymapFile<'_>,
        catalog: &impl ActionCatalog,
    ) -> Result<(), MacroError> {
        let name = user_file
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(MacroError::InvalidKeymap)?;
        let parent = user_file
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let root = directory(parent)?;
        let (existing, overwrite) = match open_file(&root, name) {
            Ok(file) => (read_text(&file)?, true),
            Err(ScriptError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                (String::new(), false)
            }
            Err(error) => return Err(error.into()),
        };
        let mut document = existing
            .parse::<toml_edit::Document>()
            .map_err(|_| MacroError::InvalidKeymap)?;
        let section = if shortcut.contains('+') {
            "chords"
        } else {
            "studio"
        };
        if !document.contains_key(section) {
            document[section] = toml_edit::Item::Table(toml_edit::Table::new());
        }
        let table = document[section]
            .as_table_mut()
            .ok_or(MacroError::InvalidKeymap)?;
        let chord = crate::keymap::parse_chord(shortcut);
        let prior = table
            .iter()
            .find(|(key, _)| crate::keymap::parse_chord(key) == chord)
            .map(|(key, _)| key.to_owned());
        let key = prior.as_deref().unwrap_or(shortcut);
        table[key] = toml_edit::value(format!("macro:{}", self.name));
        let text = document.to_string();
        if text.len() > MAX_SOURCE_BYTES {
            return Err(ScriptError::TooLarge.into());
        }
        load_keymap(preset, Some(KeymapFile { name, text: &text }), catalog)
            .map_err(MacroError::Keymap)?;
        publish(&root, name, overwrite, |file| {
            file.write_all(text.as_bytes())
        })?;
        Ok(())
    }
}
