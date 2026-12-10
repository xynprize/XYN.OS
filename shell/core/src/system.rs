//! What the Settings window shows and keeps, read from the system and nowhere else.
//!
//! - Audio: the sound cards' outputs as ALSA names the engine opens (`/proc/asound`), PipeWire's own output
//!   (`wpctl`), the choice the window saves for the engine (`$XDG_CONFIG_HOME/xyn/audio.json`), and what the engine
//!   reports it opened (`$XDG_RUNTIME_DIR/xyn/audio-status.json`, written by `xynd-maolan`).
//! - MIDI: the raw MIDI devices the engine can open (`/dev/snd/midiC*D*`), named from `/proc/asound`.
//! - Plug-ins: the folders searched for LV2, CLAP and VST3 (the `*_PATH` variables, else the usual places on NixOS
//!   and other Linux systems), and what is in them, named from each bundle's own description where it has one.
//! - The shell's own choices (browser folders, plug-in folders, scaling): `$XDG_CONFIG_HOME/xyn/shell.json`.
//!
//! Nothing here is made up: a list that cannot be read is empty and says why.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The engine's settings file and the daemon's status file, as `xyn_engine_maolan::settings` names them.
pub const AUDIO_FILE: &str = "audio.json";
pub const AUDIO_STATUS_FILE: &str = "audio-status.json";
pub const SHELL_FILE: &str = "shell.json";

/// Rates the window offers. The engine plays audio files only at its own rate (no resampling yet).
pub const RATES: [u32; 6] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000];
/// Buffer lengths the window offers, in frames.
pub const PERIODS: [usize; 7] = [64, 128, 256, 512, 1024, 2048, 4096];
/// What the engine opens when nothing is chosen (`xyn_engine_maolan::DeviceConfig::default`).
pub const DEFAULT_DEVICE: &str = "pipewire";
pub const DEFAULT_RATE: u32 = 48_000;
pub const DEFAULT_PERIOD: usize = 1024;
pub const DEFAULT_PERIODS: usize = 2;

/// `$XDG_CONFIG_HOME/xyn` (or `~/.config/xyn`).
pub fn config_dir() -> Option<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    Some(base.join("xyn"))
}

/// `$XDG_RUNTIME_DIR/xyn`, where the control service keeps its socket.
pub fn runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("xyn"))
}

/// Write `bytes` to `path` whole: a temporary file renamed over it.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".partial");
    let partial = path.with_file_name(name);
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, path)
}

fn read_json<T: for<'a> Deserialize<'a>>(path: &Path) -> Result<Option<T>, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|err| format!("{}: {err}", path.display())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("{}: {err}", path.display())),
    }
}

// ----- Audio -----

/// An output the engine can open: an ALSA name and what to call it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    /// What the engine is given (`pipewire`, `hw:CARD=PCH,DEV=0`).
    pub name: String,
    pub label: String,
    pub playback: bool,
    pub capture: bool,
}

/// The sound cards' PCM devices under `proc` (normally `/proc/asound`), after PipeWire's and ALSA's default.
/// Cards are named by their id so the name survives the cards being found in another order.
pub fn audio_devices(proc: &Path, pipewire_output: Option<&str>) -> Vec<AudioDevice> {
    let mut devices = vec![
        AudioDevice {
            name: DEFAULT_DEVICE.to_owned(),
            label: match pipewire_output {
                Some(output) => format!("PipeWire (now playing through {output})"),
                None => "PipeWire".to_owned(),
            },
            playback: true,
            capture: true,
        },
        AudioDevice {
            name: "default".to_owned(),
            label: "ALSA default".to_owned(),
            playback: true,
            capture: true,
        },
    ];
    let cards = sound_cards(proc);
    let Ok(pcm) = std::fs::read_to_string(proc.join("pcm")) else {
        return devices;
    };
    for line in pcm.lines() {
        // `00-03: HDMI 0 : HDMI 0 : playback 1`
        let mut parts = line.split(':').map(str::trim);
        let (Some(at), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some((card, device)) = at.split_once('-') else {
            continue;
        };
        let (Ok(card), Ok(device)) = (card.parse::<u32>(), device.parse::<u32>()) else {
            continue;
        };
        let rest: Vec<&str> = parts.collect();
        let playback = rest.iter().any(|part| part.starts_with("playback"));
        let capture = rest.iter().any(|part| part.starts_with("capture"));
        let (id, card_name) = cards
            .get(&card)
            .map_or((card.to_string(), format!("Card {card}")), Clone::clone);
        devices.push(AudioDevice {
            name: format!("hw:CARD={id},DEV={device}"),
            label: format!("{card_name}: {name}"),
            playback,
            capture,
        });
    }
    devices
}

/// Card number to (id, long name), from `/proc/asound/cards`:
/// ` 0 [PCH            ]: HDA-Intel - HDA Intel PCH`.
fn sound_cards(proc: &Path) -> BTreeMap<u32, (String, String)> {
    let mut cards = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(proc.join("cards")) else {
        return cards;
    };
    for line in text.lines() {
        let Some((head, name)) = line.split_once("]:") else {
            continue;
        };
        let Some((number, id)) = head.split_once('[') else {
            continue;
        };
        let Ok(number) = number.trim().parse() else {
            continue;
        };
        let name = name.split_once(" - ").map_or(name, |(_, long)| long).trim();
        cards.insert(number, (id.trim().to_owned(), name.to_owned()));
    }
    cards
}

/// PipeWire's default output as it describes it (`wpctl inspect @DEFAULT_AUDIO_SINK@`), or `None` when `wpctl`
/// is missing or PipeWire does not answer.
pub fn pipewire_output() -> Option<String> {
    let out = std::process::Command::new("wpctl")
        .args(["inspect", "@DEFAULT_AUDIO_SINK@"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let field = |key: &str| {
        text.lines().find_map(|line| {
            let line = line.trim_start_matches(['*', ' ']);
            let value = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
            Some(value.trim().trim_matches('"').to_owned())
        })
    };
    field("node.description").or_else(|| field("node.nick"))
}

/// The window's audio choice, as `xyn_engine_maolan::settings::AudioSettings` reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioChoice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_hz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_frames: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub periods: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_inputs: Option<Vec<String>>,
}

impl AudioChoice {
    pub fn load(dir: &Path) -> Result<Self, String> {
        read_json(&dir.join(AUDIO_FILE)).map(Option::unwrap_or_default)
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_whole(&dir.join(AUDIO_FILE), &bytes)
    }
}

/// One MIDI input in the engine's status.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MidiStatus {
    pub device: String,
    pub open: bool,
    #[serde(default)]
    pub refused: Option<String>,
}

/// What the engine opened, as `xynd-maolan` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStatus {
    pub engine: String,
    pub device: String,
    #[serde(default)]
    pub input_device: Option<String>,
    pub rate_hz: u32,
    pub period_frames: usize,
    pub periods: usize,
    pub input_channels: usize,
    pub output_channels: usize,
    pub output_latency_frames: usize,
    pub underruns: u64,
    #[serde(default)]
    pub midi_inputs: Vec<MidiStatus>,
    pub source: String,
    #[serde(default)]
    pub refused: Option<String>,
}

impl AudioStatus {
    /// The status in `dir` (the service's runtime directory). `Ok(None)`: the service has not written one, which is
    /// the case when it runs without the Maolan engine.
    pub fn load(dir: &Path) -> Result<Option<Self>, String> {
        read_json(&dir.join(AUDIO_STATUS_FILE))
    }

    /// Milliseconds of `frames` at the status's rate.
    pub fn ms(&self, frames: usize) -> f64 {
        frames_ms(frames, self.rate_hz)
    }
}

pub fn frames_ms(frames: usize, rate_hz: u32) -> f64 {
    if rate_hz == 0 {
        return 0.0;
    }
    frames as f64 * 1000.0 / f64::from(rate_hz)
}

// ----- MIDI -----

/// A raw MIDI device the engine can open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiDevice {
    /// The node the engine opens (`/dev/snd/midiC1D0`).
    pub node: String,
    pub name: String,
}

/// The `midiC*D*` nodes in `dev` (normally `/dev/snd`), named from `proc` (normally `/proc/asound`).
pub fn midi_devices(dev: &Path, proc: &Path) -> Vec<MidiDevice> {
    let cards = sound_cards(proc);
    let Ok(entries) = std::fs::read_dir(dev) else {
        return Vec::new();
    };
    let mut found: Vec<(u32, u32, MidiDevice)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file = entry.file_name().to_string_lossy().into_owned();
            let (card, device) = file.strip_prefix("midiC")?.split_once('D')?;
            let (card, device): (u32, u32) = (card.parse().ok()?, device.parse().ok()?);
            // `/proc/asound/card1/midi0` starts with the port's own name.
            let own = std::fs::read_to_string(proc.join(format!("card{card}/midi{device}")))
                .ok()
                .and_then(|text| text.lines().next().map(|line| line.trim().to_owned()))
                .filter(|line| !line.is_empty());
            let name = own
                .or_else(|| cards.get(&card).map(|(_, name)| name.clone()))
                .unwrap_or_else(|| format!("MIDI card {card}"));
            let name = if device > 0 {
                format!("{name} ({})", device + 1)
            } else {
                name
            };
            Some((
                card,
                device,
                MidiDevice {
                    node: entry.path().to_string_lossy().into_owned(),
                    name,
                },
            ))
        })
        .collect();
    found.sort_by_key(|(card, device, _)| (*card, *device));
    found.into_iter().map(|(_, _, device)| device).collect()
}

// ----- Plug-ins -----

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Format {
    #[serde(rename = "LV2")]
    Lv2,
    #[serde(rename = "CLAP")]
    Clap,
    #[serde(rename = "VST3")]
    Vst3,
}

impl Format {
    pub const ALL: [Self; 3] = [Self::Lv2, Self::Clap, Self::Vst3];

    pub fn words(self) -> &'static str {
        match self {
            Self::Lv2 => "LV2",
            Self::Clap => "CLAP",
            Self::Vst3 => "VST3",
        }
    }

    /// The variable that lists this format's folders, and the folder name under a profile's `lib`.
    fn variable(self) -> (&'static str, &'static str) {
        match self {
            Self::Lv2 => ("LV2_PATH", "lv2"),
            Self::Clap => ("CLAP_PATH", "clap"),
            Self::Vst3 => ("VST3_PATH", "vst3"),
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Lv2 => "lv2",
            Self::Clap => "clap",
            Self::Vst3 => "vst3",
        }
    }
}

/// A folder searched for plug-ins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginFolder {
    pub format: Format,
    pub path: PathBuf,
    /// Whether it is searched.
    pub on: bool,
    /// Added in the window (not one of the system's).
    #[serde(default)]
    pub added: bool,
}

/// The system's folders for each format: the format's `*_PATH` variable when it is set, else the user's own folder
/// and the profiles' `lib` folders, as NixOS and other systems lay them out.
pub fn standard_folders(var: impl Fn(&str) -> Option<String>) -> Vec<PluginFolder> {
    let home = var("HOME");
    let user = var("USER");
    let mut folders = Vec::new();
    for format in Format::ALL {
        let (name, lib) = format.variable();
        let paths: Vec<PathBuf> = match var(name).filter(|value| !value.is_empty()) {
            Some(value) => value
                .split(':')
                .filter(|part| !part.is_empty())
                .map(PathBuf::from)
                .collect(),
            None => {
                let mut paths = Vec::new();
                if let Some(home) = &home {
                    paths.push(PathBuf::from(home).join(format!(".{lib}")));
                    paths.push(PathBuf::from(home).join(format!(".nix-profile/lib/{lib}")));
                }
                if let Some(user) = &user {
                    paths.push(PathBuf::from(format!(
                        "/etc/profiles/per-user/{user}/lib/{lib}"
                    )));
                }
                paths.push(PathBuf::from(format!("/run/current-system/sw/lib/{lib}")));
                paths.push(PathBuf::from(format!("/usr/lib/{lib}")));
                paths.push(PathBuf::from(format!("/usr/local/lib/{lib}")));
                paths
            }
        };
        for path in paths {
            if !folders
                .iter()
                .any(|f: &PluginFolder| f.format == format && f.path == path)
            {
                folders.push(PluginFolder {
                    format,
                    path,
                    on: true,
                    added: false,
                });
            }
        }
    }
    folders
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Instrument,
    Effect,
}

/// A plug-in found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plugin {
    pub name: String,
    pub vendor: Option<String>,
    pub format: Format,
    /// `None` when only loading the plug-in would say (CLAP).
    pub kind: Option<Kind>,
    pub path: PathBuf,
    /// Why its description could not be read, when it could not.
    pub problem: Option<String>,
}

/// How deep a folder is searched, and how many bundles at most: a folder of the whole disk must not hang the window.
const DEPTH: usize = 6;
const MOST: usize = 4096;

/// The plug-ins in the folders that are on, each once (by path), sorted by name.
pub fn find_plugins(folders: &[PluginFolder]) -> Vec<Plugin> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for folder in folders.iter().filter(|folder| folder.on) {
        walk(folder.format, &folder.path, 0, &mut found, &mut seen);
    }
    found.sort_by(|a: &Plugin, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.format.cmp(&b.format))
    });
    found
}

fn walk(
    format: Format,
    dir: &Path,
    depth: usize,
    found: &mut Vec<Plugin>,
    seen: &mut std::collections::HashSet<PathBuf>,
) {
    if depth > DEPTH || found.len() >= MOST {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if found.len() >= MOST {
            return;
        }
        let is_bundle = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(format.extension()));
        if is_bundle {
            let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if seen.insert(real) {
                found.extend(describe(format, &path));
            }
        } else if path.is_dir() {
            walk(format, &path, depth + 1, found, seen);
        }
    }
}

fn stem(path: &Path) -> String {
    path.file_stem().map_or_else(
        || path.display().to_string(),
        |stem| stem.to_string_lossy().into_owned(),
    )
}

/// The plug-ins one bundle holds, from its own description.
fn describe(format: Format, path: &Path) -> Vec<Plugin> {
    let plain = |problem: Option<String>| Plugin {
        name: stem(path),
        vendor: None,
        format,
        kind: None,
        path: path.to_path_buf(),
        problem,
    };
    match format {
        Format::Clap => vec![plain(None)],
        Format::Lv2 => match lv2(path) {
            Ok(list) if !list.is_empty() => list,
            Ok(_) => vec![plain(Some("its description names no plug-in".into()))],
            Err(why) => vec![plain(Some(why))],
        },
        Format::Vst3 => match vst3(path) {
            Ok(Some(list)) if !list.is_empty() => list,
            Ok(_) => vec![plain(None)],
            Err(why) => vec![plain(Some(why))],
        },
    }
}

/// LV2: the bundle's Turtle files. Each `doap:name` that follows a plug-in's type is a plug-in; an
/// `lv2:InstrumentPlugin` is an instrument. Read as text, without a full Turtle parser: enough for names.
fn lv2(bundle: &Path) -> Result<Vec<Plugin>, String> {
    let mut text = String::new();
    let entries = std::fs::read_dir(bundle).map_err(|err| err.to_string())?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ttl"))
        .collect();
    files.sort();
    for file in files {
        // Descriptions are small; a huge one (presets) is skipped.
        if std::fs::metadata(&file).is_ok_and(|meta| meta.len() < 1 << 20) {
            text.push_str(&std::fs::read_to_string(&file).unwrap_or_default());
            text.push('\n');
        }
    }
    let vendor = quoted_after(&text, "foaf:name");
    // Statements end with a full stop at the end of a line. A plug-in is described by subject: its type may be in
    // the manifest and its name in another file, so what each subject says is gathered before deciding.
    let mut subjects: Vec<(String, bool, bool, Option<String>)> = Vec::new();
    let mut statement = String::new();
    for line in text.lines() {
        // A comment runs to the end of its line and is not part of any statement.
        if line.trim_start().starts_with('#') {
            continue;
        }
        statement.push_str(line);
        statement.push('\n');
        if !line.trim_end().ends_with('.') {
            continue;
        }
        let said = std::mem::take(&mut statement);
        let said = said.trim();
        if said.starts_with('@') || said.starts_with("PREFIX") {
            continue;
        }
        let Some(subject) = said
            .split_whitespace()
            .next()
            .filter(|s| s.starts_with('<') || s.contains(':'))
        else {
            continue;
        };
        let at = match subjects.iter().position(|(known, ..)| known == subject) {
            Some(at) => at,
            None => {
                subjects.push((subject.to_owned(), false, false, None));
                subjects.len() - 1
            }
        };
        let entry = &mut subjects[at];
        let typed = said.contains("lv2:Plugin")
            || said.contains("lv2core#Plugin>")
            || said.contains("Plugin ,")
            || said.contains("Plugin,")
            || said.contains("Plugin ;")
            || said.contains("Plugin;");
        entry.1 |= typed;
        entry.2 |= said.contains("InstrumentPlugin");
        if entry.3.is_none() {
            entry.3 = quoted_after(said, "doap:name");
        }
    }
    let mut plugins: Vec<Plugin> = Vec::new();
    for (_, typed, instrument, name) in subjects {
        let Some(name) = name.filter(|_| typed || instrument) else {
            continue;
        };
        if plugins.iter().any(|p| p.name == name) {
            continue;
        }
        plugins.push(Plugin {
            name,
            vendor: vendor.clone(),
            format: Format::Lv2,
            kind: Some(if instrument {
                Kind::Instrument
            } else {
                Kind::Effect
            }),
            path: bundle.to_path_buf(),
            problem: None,
        });
    }
    Ok(plugins)
}

/// The first `"..."` after `key` in `text`.
fn quoted_after(text: &str, key: &str) -> Option<String> {
    let rest = &text[text.find(key)? + key.len()..];
    let rest = &rest[rest.find('"')? + 1..];
    let end = rest.find('"')?;
    let value = rest[..end].trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// VST3: `Contents/Resources/moduleinfo.json`, where the bundle has one (JSON5: trailing commas allowed).
/// `Ok(None)`: no description, only the file's name.
fn vst3(bundle: &Path) -> Result<Option<Vec<Plugin>>, String> {
    let info = bundle.join("Contents/Resources/moduleinfo.json");
    let Ok(text) = std::fs::read_to_string(&info) else {
        return Ok(None);
    };
    let value: serde_json::Value = serde_json::from_str(&without_trailing_commas(&text))
        .map_err(|err| format!("moduleinfo.json: {err}"))?;
    let factory_vendor = value
        .pointer("/Factory Info/Vendor")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let classes = value
        .get("Classes")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(Some(
        classes
            .iter()
            .filter(|class| {
                class.get("Category").and_then(|v| v.as_str()) == Some("Audio Module Class")
            })
            .filter_map(|class| {
                let name = class.get("Name")?.as_str()?.to_owned();
                let subs = class
                    .get("Sub Categories")
                    .and_then(|v| v.as_array())
                    .map(|subs| {
                        subs.iter()
                            .filter_map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join("|")
                    })
                    .unwrap_or_default();
                Some(Plugin {
                    name,
                    vendor: class
                        .get("Vendor")
                        .and_then(|v| v.as_str())
                        .filter(|v| !v.is_empty())
                        .map(str::to_owned)
                        .or_else(|| factory_vendor.clone()),
                    format: Format::Vst3,
                    kind: Some(if subs.contains("Instrument") {
                        Kind::Instrument
                    } else {
                        Kind::Effect
                    }),
                    path: bundle.to_path_buf(),
                    problem: None,
                })
            })
            .collect(),
    ))
}

/// JSON5's trailing commas removed, outside strings.
fn without_trailing_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
        }
        if c == ','
            && chars[i + 1..]
                .iter()
                .find(|c| !c.is_whitespace())
                .is_some_and(|n| matches!(n, '}' | ']'))
        {
            continue;
        }
        out.push(c);
    }
    out
}

// ----- The shell's own choices -----

/// A folder the browser lists, with the name it shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserFolder {
    pub path: PathBuf,
    #[serde(default)]
    pub name: String,
}

/// The window's scaling: fit to the window, or a fixed share.
pub const SCALES: [Option<u16>; 6] = [None, Some(75), Some(100), Some(125), Some(150), Some(200)];

/// What the Settings window keeps for the shell itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellChoice {
    #[serde(default)]
    pub browser_folders: Vec<BrowserFolder>,
    /// Folders added in the window, and system folders switched off.
    #[serde(default)]
    pub plugin_folders: Vec<PluginFolder>,
    /// Percent; `None` fits the window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<u16>,
}

impl ShellChoice {
    pub fn load(dir: &Path) -> Result<Self, String> {
        read_json(&dir.join(SHELL_FILE)).map(Option::unwrap_or_default)
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        write_whole(&dir.join(SHELL_FILE), &bytes)
    }

    /// The system's folders with this choice's switches applied, then the folders added here.
    pub fn plugin_folders(&self, system: &[PluginFolder]) -> Vec<PluginFolder> {
        let mut folders: Vec<PluginFolder> = system
            .iter()
            .map(|folder| {
                let mut folder = folder.clone();
                if let Some(kept) = self.plugin_folders.iter().find(|kept| {
                    !kept.added && kept.format == folder.format && kept.path == folder.path
                }) {
                    folder.on = kept.on;
                }
                folder
            })
            .collect();
        folders.extend(
            self.plugin_folders
                .iter()
                .filter(|kept| kept.added)
                .cloned(),
        );
        folders
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("xyn-shell-system-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Two cards as `/proc/asound` lists them on a laptop with a USB interface.
    fn proc_asound(dir: &Path) {
        put(
            &dir.join("cards"),
            " 0 [PCH            ]: HDA-Intel - HDA Intel PCH\n                      HDA Intel PCH at 0xf7f10000 irq 32\n 1 [USB            ]: USB-Audio - Scarlett 2i2 USB\n                      Focusrite Scarlett 2i2 USB at usb-0000:00:14.0-2, high speed\n",
        );
        put(
            &dir.join("pcm"),
            "00-00: ALC892 Analog : ALC892 Analog : playback 1 : capture 1\n00-03: HDMI 0 : HDMI 0 : playback 1\n01-00: USB Audio : USB Audio : playback 1 : capture 1\n",
        );
        put(
            &dir.join("card1/midi0"),
            "Scarlett 2i2 USB MIDI 1\n\nOutput 0\n",
        );
    }

    #[test]
    fn the_cards_outputs_are_listed_by_id_after_pipewire_and_the_default() {
        let dir = scratch("audio");
        proc_asound(&dir);
        let devices = audio_devices(&dir, Some("Built-in Audio Analog Stereo"));
        let names: Vec<_> = devices.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "pipewire",
                "default",
                "hw:CARD=PCH,DEV=0",
                "hw:CARD=PCH,DEV=3",
                "hw:CARD=USB,DEV=0"
            ]
        );
        assert_eq!(
            devices[0].label,
            "PipeWire (now playing through Built-in Audio Analog Stereo)"
        );
        assert_eq!(devices[3].label, "HDA Intel PCH: HDMI 0");
        assert!(devices[3].playback && !devices[3].capture);
        assert_eq!(devices[4].label, "Scarlett 2i2 USB: USB Audio");
        // No sound cards (a container): PipeWire and the default only.
        assert_eq!(audio_devices(&dir.join("none"), None).len(), 2);
    }

    #[test]
    fn midi_devices_are_the_raw_nodes_named_from_proc() {
        let dir = scratch("midi");
        proc_asound(&dir.join("proc"));
        for node in ["midiC1D0", "midiC0D1", "pcmC0D0p", "seq"] {
            put(&dir.join("dev").join(node), "");
        }
        let devices = midi_devices(&dir.join("dev"), &dir.join("proc"));
        let seen: Vec<_> = devices
            .iter()
            .map(|d| {
                (
                    d.node.rsplit('/').next().unwrap().to_owned(),
                    d.name.clone(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("midiC0D1".to_owned(), "HDA Intel PCH (2)".to_owned()),
                ("midiC1D0".to_owned(), "Scarlett 2i2 USB MIDI 1".to_owned()),
            ]
        );
        assert!(midi_devices(&dir.join("nowhere"), &dir).is_empty());
    }

    #[test]
    fn plugin_folders_come_from_the_variables_or_the_usual_places() {
        let vars = |set: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                set.iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        let folders = standard_folders(vars(&[
            ("HOME", "/home/u"),
            ("USER", "u"),
            ("CLAP_PATH", "/a/clap:/b/clap"),
        ]));
        let clap: Vec<_> = folders
            .iter()
            .filter(|f| f.format == Format::Clap)
            .map(|f| f.path.clone())
            .collect();
        assert_eq!(clap, [PathBuf::from("/a/clap"), PathBuf::from("/b/clap")]);
        let lv2: Vec<_> = folders
            .iter()
            .filter(|f| f.format == Format::Lv2)
            .map(|f| f.path.clone())
            .collect();
        assert_eq!(lv2[0], PathBuf::from("/home/u/.lv2"));
        assert!(lv2.contains(&PathBuf::from("/etc/profiles/per-user/u/lib/lv2")));
        assert!(lv2.contains(&PathBuf::from("/run/current-system/sw/lib/lv2")));
        // A switch kept in the shell's file applies; an added folder follows the system's.
        let choice = ShellChoice {
            plugin_folders: vec![
                PluginFolder {
                    format: Format::Clap,
                    path: "/a/clap".into(),
                    on: false,
                    added: false,
                },
                PluginFolder {
                    format: Format::Vst3,
                    path: "/mine/vst3".into(),
                    on: true,
                    added: true,
                },
            ],
            ..ShellChoice::default()
        };
        let merged = choice.plugin_folders(&folders);
        assert!(
            !merged
                .iter()
                .find(|f| f.path == Path::new("/a/clap"))
                .unwrap()
                .on
        );
        assert_eq!(merged.last().unwrap().path, PathBuf::from("/mine/vst3"));
    }

    #[test]
    fn plugins_are_named_from_their_own_descriptions() {
        let dir = scratch("plugins");
        put(
            &dir.join("lv2/xyn-delay.lv2/manifest.ttl"),
            "@prefix lv2: <http://lv2plug.in/ns/lv2core#> .\n# The delay, described in delay.ttl\n<urn:xyn:delay> a lv2:Plugin ;\n    rdfs:seeAlso <delay.ttl> .\n",
        );
        put(
            &dir.join("lv2/xyn-delay.lv2/delay.ttl"),
            "<urn:xyn:delay>\n    doap:name \"Tape Delay\" ;\n    doap:maintainer [ foaf:name \"Xyn Audio\" ] .\n",
        );
        put(
            &dir.join("lv2/synth.lv2/synth.ttl"),
            "<urn:x:s> a lv2:InstrumentPlugin, lv2:Plugin ;\n    doap:name \"Saw Lead\" .\n",
        );
        put(&dir.join("clap/vendor/XynSampler.clap"), "");
        put(
            &dir.join("vst3/Pad.vst3/Contents/Resources/moduleinfo.json"),
            r#"{"Name":"Pad","Factory Info":{"Vendor":"Pad Co",},"Classes":[{"Category":"Audio Module Class","Name":"Pad Synth","Sub Categories":["Instrument","Synth"],"Vendor":"",},{"Category":"Component Controller Class","Name":"Pad Ctl"},],}"#,
        );
        put(&dir.join("vst3/Plain.vst3"), "");
        put(&dir.join("vst3/readme.txt"), "");
        let folders: Vec<_> = [
            (Format::Lv2, "lv2"),
            (Format::Clap, "clap"),
            (Format::Vst3, "vst3"),
        ]
        .into_iter()
        .map(|(format, sub)| PluginFolder {
            format,
            path: dir.join(sub),
            on: true,
            added: false,
        })
        .collect();
        let found = find_plugins(&folders);
        let seen: Vec<_> = found
            .iter()
            .map(|p| (p.name.as_str(), p.format, p.kind, p.vendor.as_deref()))
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "Pad Synth",
                    Format::Vst3,
                    Some(Kind::Instrument),
                    Some("Pad Co")
                ),
                ("Plain", Format::Vst3, None, None),
                ("Saw Lead", Format::Lv2, Some(Kind::Instrument), None),
                (
                    "Tape Delay",
                    Format::Lv2,
                    Some(Kind::Effect),
                    Some("Xyn Audio")
                ),
                ("XynSampler", Format::Clap, None, None),
            ]
        );
        // A folder that is off is not searched.
        let mut off = folders.clone();
        off[1].on = false;
        assert!(find_plugins(&off).iter().all(|p| p.format != Format::Clap));
    }

    #[test]
    fn choices_are_saved_whole_and_read_back() {
        let dir = scratch("choices");
        assert_eq!(AudioChoice::load(&dir), Ok(AudioChoice::default()));
        let audio = AudioChoice {
            device: Some("hw:CARD=USB,DEV=0".into()),
            rate_hz: Some(48_000),
            period_frames: Some(256),
            midi_inputs: Some(vec!["/dev/snd/midiC1D0".into()]),
            ..AudioChoice::default()
        };
        audio.save(&dir).unwrap();
        assert_eq!(AudioChoice::load(&dir), Ok(audio));
        // The engine's reader refuses unknown fields; what is saved names only its own.
        let text = std::fs::read_to_string(dir.join(AUDIO_FILE)).unwrap();
        assert!(
            text.contains("\"periodFrames\": 256") && !text.contains("inputDevice"),
            "{text}"
        );
        let shell = ShellChoice {
            browser_folders: vec![BrowserFolder {
                path: "/home/u/Samples".into(),
                name: "Samples".into(),
            }],
            scale: Some(125),
            ..ShellChoice::default()
        };
        shell.save(&dir).unwrap();
        assert_eq!(ShellChoice::load(&dir), Ok(shell));
        assert!(!dir.join("shell.json.partial").exists());
    }

    #[test]
    fn the_engine_status_is_read_as_xynd_writes_it() {
        let dir = scratch("status");
        assert_eq!(AudioStatus::load(&dir), Ok(None));
        put(
            &dir.join(AUDIO_STATUS_FILE),
            r#"{"engine":"maolan-engine 0.4.29","device":"pipewire","inputDevice":"null","rateHz":48000,"periodFrames":512,"periods":2,"inputChannels":2,"outputChannels":2,"outputLatencyFrames":1024,"underruns":3,"midiInputs":[{"device":"/dev/snd/midiC1D0","open":false,"refused":"busy"}],"source":"service","refused":"hw:9: cannot open"}"#,
        );
        let status = AudioStatus::load(&dir).unwrap().unwrap();
        assert_eq!(status.underruns, 3);
        assert!((status.ms(status.output_latency_frames) - 21.333).abs() < 0.01);
        assert_eq!(status.midi_inputs[0].refused.as_deref(), Some("busy"));
    }
}
