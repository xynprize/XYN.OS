use std::{
    collections::BTreeMap,
    env,
    fs::File,
    io::{self, Read},
    path::PathBuf,
};

use crossterm::event::KeyCode;
use xyn_cli::Result;
use xyn_protocol::TERMINAL_ACTIONS;

pub struct Keys(Vec<(&'static str, KeyCode, String)>);

impl Keys {
    pub fn load() -> Result<Self> {
        let path = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
        let mut overrides = BTreeMap::new();
        if let Some(path) = path {
            let path = path.join("xyn/keys.json");
            match File::open(&path) {
                Ok(file) => {
                    let mut bytes = Vec::new();
                    file.take(8193).read_to_end(&mut bytes)?;
                    if bytes.len() > 8192 {
                        return Err("keyboard configuration exceeds 8192 bytes".into());
                    }
                    overrides = serde_json::from_slice(&bytes)?;
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
        Self::new(overrides)
    }

    /// O(actions × bindings + overrides log overrides) with a bounded registry.
    fn new(overrides: BTreeMap<String, String>) -> Result<Self> {
        let mut bindings = Vec::new();
        for action in TERMINAL_ACTIONS {
            let Some(name) = overrides.get(action.id) else {
                continue;
            };
            let key = key_code(name)
                .ok_or_else(|| format!("invalid or reserved key {name:?} for {}", action.id))?;
            if let Some((other, _, _)) = bindings.iter().find(|(_, code, _)| *code == key) {
                return Err(
                    format!("key {name} conflicts between {other} and {}", action.id).into(),
                );
            }
            bindings.push((action.id, key, name.clone()));
        }
        if let Some(id) = overrides.keys().find(|id| {
            !TERMINAL_ACTIONS
                .iter()
                .any(|action| action.id == id.as_str())
        }) {
            return Err(format!("unknown keyboard action {id}").into());
        }
        for action in TERMINAL_ACTIONS {
            if overrides.contains_key(action.id) {
                continue;
            }
            for &name in action.keys {
                let key = key_code(name).expect("registered default key");
                if !bindings.iter().any(|(_, code, _)| *code == key) {
                    bindings.push((action.id, key, name.to_owned()));
                }
            }
        }
        if !bindings.iter().any(|(id, _, _)| *id == "panel") {
            let (other, _, _) = bindings
                .iter()
                .find(|(_, code, _)| *code == KeyCode::Tab)
                .expect("an override displaced the panel default");
            return Err(format!("key Tab conflicts between {other} and panel").into());
        }
        Ok(Self(bindings))
    }

    pub fn action(&self, key: KeyCode) -> Option<&'static str> {
        self.0
            .iter()
            .find(|(_, code, _)| *code == key)
            .map(|(id, _, _)| *id)
    }

    pub fn label(&self, id: &str) -> String {
        let action = TERMINAL_ACTIONS
            .iter()
            .find(|action| action.id == id)
            .expect("registered key action");
        let key = self.0.iter().find(|(candidate, _, _)| *candidate == id);
        match key {
            Some((_, _, name)) => format!("{name} {}", action.label),
            None => format!("{} (unbound)", action.label),
        }
    }
}

fn key_code(name: &str) -> Option<KeyCode> {
    match name {
        "Tab" => Some(KeyCode::Tab),
        "Space" => Some(KeyCode::Char(' ')),
        "Up" => Some(KeyCode::Up),
        "Down" => Some(KeyCode::Down),
        "Left" => Some(KeyCode::Left),
        "Right" => Some(KeyCode::Right),
        "PageUp" => Some(KeyCode::PageUp),
        "PageDown" => Some(KeyCode::PageDown),
        "F5" => Some(KeyCode::F(5)),
        _ => {
            let mut chars = name.chars();
            let ch = chars.next()?;
            (chars.next().is_none() && !ch.is_control() && (ch == ' ' || !ch.is_whitespace()))
                .then_some(KeyCode::Char(ch))
        }
    }
}

#[test]
fn explicit_collision_names_both_actions() {
    let err = Keys::new(BTreeMap::from([
        ("mute".into(), "a".into()),
        ("arm".into(), "a".into()),
    ]))
    .err()
    .unwrap()
    .to_string();
    assert_eq!(err, "key a conflicts between mute and arm");
}

#[test]
fn a_literal_space_binds_like_the_named_key() {
    let keys = Keys::new(BTreeMap::from([("step.toggle".into(), " ".into())])).unwrap();
    assert_eq!(keys.action(KeyCode::Char(' ')), Some("step.toggle"));
    assert!(key_code("\t").is_none());
}

#[test]
fn existing_mute_override_displaces_the_new_output_default() {
    let overrides = serde_json::from_str(r#"{"mute":"o"}"#).unwrap();
    let keys = Keys::new(overrides).unwrap();
    assert_eq!(keys.action(KeyCode::Char('o')), Some("mute"));
    let output = TERMINAL_ACTIONS
        .iter()
        .find(|action| action.keys == ["o"])
        .unwrap();
    assert_eq!(keys.label(output.id), format!("{} (unbound)", output.label));
}

#[test]
fn tab_override_requires_a_panel_binding() {
    let overrides = BTreeMap::from([("mute".into(), "Tab".into())]);
    let error = Keys::new(overrides.clone()).err().unwrap();
    assert_eq!(
        error.to_string(),
        "key Tab conflicts between mute and panel"
    );

    let mut rebound = overrides;
    rebound.insert("panel".into(), "p".into());
    let keys = Keys::new(rebound).unwrap();
    assert_eq!(keys.action(KeyCode::Tab), Some("mute"));
    assert_eq!(keys.action(KeyCode::Char('p')), Some("panel"));
}
