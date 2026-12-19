//! The browser's sample folders: the folders chosen in Settings (File), listed as FL Studio's browser lists them
//! (folders first, then the audio files in them), what a chosen sample is (its length, rate and picture), and how a
//! sample is brought into a project.
//!
//! A sample is brought in as the engine can play it: decoded, converted to the engine's rate, and written as a WAV
//! file under the projects root (`Samples/<sha256>.wav`), which the session then registers. The file the producer
//! chose is only read, never moved or changed.

use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

use crate::system::BrowserFolder;

/// The audio files the browser lists, by extension: what the media reader decodes.
pub const AUDIO: [&str; 6] = ["wav", "aif", "aiff", "flac", "mp3", "ogg"];
/// One row of the browser's list.
pub const ROW: f32 = 22.0;
/// Where samples brought into a project are written, under the projects root.
pub const SAMPLES: &str = "Samples";
/// The most entries one folder lists, so that a folder of the whole disk does not hang the window.
const MOST: usize = 5000;

/// Whether a file is one the browser lists.
pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| AUDIO.iter().any(|known| ext.eq_ignore_ascii_case(known)))
}

/// One entry of a folder: a folder in it, or an audio file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    pub name: String,
    pub folder: bool,
}

/// What a folder holds that the browser shows: its folders, then its audio files, each by name as a person
/// sorts them (case aside, numbers by value). Hidden entries are left out.
pub fn list(dir: &Path) -> Result<Vec<Item>, String> {
    let entries = fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    let mut items: Vec<Item> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let path = entry.path();
            // A link is followed: a kit is often a link to another disk.
            let folder = fs::metadata(&path).ok()?.is_dir();
            (folder || is_audio(&path)).then_some(Item { path, name, folder })
        })
        .take(MOST)
        .collect();
    items.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| natural(&a.name).cmp(&natural(&b.name)))
    });
    Ok(items)
}

/// A name as a person sorts it: case aside, and runs of digits by their value ("Kick 2" before "Kick 10").
fn natural(name: &str) -> Vec<(u8, u64, String)> {
    let mut out = Vec::new();
    let mut chars = name.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            let mut digits = String::new();
            while let Some(&d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                digits.push(d);
                chars.next();
            }
            out.push((0, digits.parse().unwrap_or(u64::MAX), String::new()));
        } else {
            let mut words = String::new();
            while let Some(&w) = chars.peek().filter(|w| !w.is_ascii_digit()) {
                words.extend(w.to_lowercase());
                chars.next();
            }
            out.push((1, 0, words));
        }
    }
    out
}

/// What a row of the browser is.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// A sample folder, or a folder in one.
    Folder { open: bool },
    /// An audio file.
    Sample,
    /// A line that says something (a folder that cannot be read, or holds nothing).
    Note,
    /// A heading of the current project's part, open or shut.
    Section { open: bool },
    /// A pattern or an audio file of the current project, with its icon and ink.
    Project {
        icon: &'static str,
        ink: &'static str,
    },
}

/// One row of the browser, in the order it is drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub depth: u8,
    pub name: String,
    pub kind: Kind,
    pub path: Option<PathBuf>,
}

/// What a chosen sample is, for the strip at the browser's foot.
#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub path: PathBuf,
    pub rate: u32,
    pub channels: usize,
    pub seconds: f64,
    /// The lowest and highest value of each column, both channels mixed.
    pub wave: Vec<(f32, f32)>,
}

/// The browser: the sample folders, which are open, what is chosen, and how far it is scrolled.
#[derive(Debug, Clone, Default)]
pub struct Library {
    folders: Vec<BrowserFolder>,
    open: BTreeSet<PathBuf>,
    listed: HashMap<PathBuf, Result<Vec<Item>, String>>,
    /// Whether the current project's part is open.
    pub project_open: bool,
    pub chosen: Option<PathBuf>,
    pub details: Option<Result<Details, String>>,
    pub scroll: f32,
}

impl Library {
    pub fn new(folders: Vec<BrowserFolder>) -> Self {
        Self {
            folders,
            project_open: true,
            ..Self::default()
        }
    }

    /// The sample folders, as Settings keeps them.
    pub fn folders(&self) -> &[BrowserFolder] {
        &self.folders
    }

    /// Takes the folders Settings now keeps. What was open stays open.
    pub fn set_folders(&mut self, folders: Vec<BrowserFolder>) {
        self.folders = folders;
        self.open.retain(|path| {
            self.folders
                .iter()
                .any(|folder| path.starts_with(&folder.path))
        });
        self.listed.retain(|path, _| self.open.contains(path));
    }

    /// Opens a folder, reading it, or shuts it.
    pub fn toggle(&mut self, path: &Path) {
        if !self.open.remove(path) {
            self.open.insert(path.to_owned());
            self.listed.insert(path.to_owned(), list(path));
        }
    }

    /// Reads the open folders again, for files added since.
    pub fn reread(&mut self) {
        self.listed = self
            .open
            .iter()
            .map(|path| (path.clone(), list(path)))
            .collect();
    }

    fn items(&self, path: &Path) -> Option<&Result<Vec<Item>, String>> {
        self.listed.get(path)
    }

    /// The rows, in order: the current project's part (`project`, its rows under the heading), then each sample
    /// folder with what is open in it.
    pub fn rows(&self, project: Vec<Row>) -> Vec<Row> {
        let mut rows = vec![Row {
            depth: 0,
            name: "Current project".into(),
            kind: Kind::Section {
                open: self.project_open,
            },
            path: None,
        }];
        if self.project_open {
            rows.extend(project);
        }
        if self.folders.is_empty() {
            rows.push(Row {
                depth: 0,
                name: "Add sample folders in Settings (F10), File".into(),
                kind: Kind::Note,
                path: None,
            });
        }
        for folder in &self.folders {
            let name = if folder.name.is_empty() {
                folder.path.file_name().map_or_else(
                    || folder.path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                )
            } else {
                folder.name.clone()
            };
            self.push_folder(&mut rows, 0, name, &folder.path);
        }
        rows
    }

    fn push_folder(&self, rows: &mut Vec<Row>, depth: u8, name: String, path: &Path) {
        let open = self.open.contains(path);
        rows.push(Row {
            depth,
            name,
            kind: Kind::Folder { open },
            path: Some(path.to_owned()),
        });
        if !open {
            return;
        }
        let note = |rows: &mut Vec<Row>, words: String| {
            rows.push(Row {
                depth: depth + 1,
                name: words,
                kind: Kind::Note,
                path: None,
            });
        };
        match self.items(path) {
            None => note(rows, "Not read yet".into()),
            Some(Err(why)) => note(rows, format!("Cannot be read: {why}")),
            Some(Ok(items)) if items.is_empty() => note(rows, "No audio files".into()),
            Some(Ok(items)) => {
                for item in items {
                    if item.folder {
                        // Depth is capped so that a deep tree still shows its names.
                        self.push_folder(rows, (depth + 1).min(8), item.name.clone(), &item.path);
                    } else {
                        rows.push(Row {
                            depth: depth + 1,
                            name: item.name.clone(),
                            kind: Kind::Sample,
                            path: Some(item.path.clone()),
                        });
                    }
                }
            }
        }
    }
}

/// Reads a sample for the strip at the browser's foot: its rate, channels, length and picture in `columns`.
pub fn inspect(path: &Path, columns: usize) -> Result<Details, String> {
    let mut mono: Vec<f32> = Vec::new();
    let info = xyn_media::decode_file(path, |spec, block| {
        let channels = spec.channels.max(1);
        mono.extend(
            block
                .chunks(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32),
        );
        Ok(())
    })
    .map_err(|err| err.to_string())?;
    let columns = columns.max(1);
    let per = mono.len().div_ceil(columns).max(1);
    let wave = mono
        .chunks(per)
        .map(|part| {
            part.iter().fold((0.0f32, 0.0f32), |(low, high), &v| {
                (low.min(v), high.max(v))
            })
        })
        .collect();
    Ok(Details {
        path: path.to_owned(),
        rate: info.spec.sample_rate,
        channels: info.spec.channels,
        seconds: info.duration_seconds(),
        wave,
    })
}

/// A sample brought into the projects root, ready for `asset.register`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub sha256: String,
    /// Relative to the projects root.
    pub path: String,
    pub sample_rate: u32,
    pub frames: u64,
    /// The file's name without its extension, to name a channel or a track after it.
    pub name: String,
}

/// Brings a sample into the projects root as the engine plays it: a stereo or mono WAV at `rate`, named by its
/// SHA-256 under [`SAMPLES`]. The same sound brought in twice is one file.
pub fn import(source: &Path, root: &Path, rate: u32) -> Result<Imported, String> {
    let shown = |err: &dyn std::fmt::Display| format!("{}: {err}", source.display());
    let mut samples: Vec<f32> = Vec::new();
    let mut channels = 0usize;
    let info = xyn_media::resample_file(source, rate, |spec, block| {
        let from = spec.channels.max(1);
        channels = from.min(2);
        if from <= 2 {
            samples.extend_from_slice(block);
        } else {
            // More than two channels: the first two, as a stereo track plays them.
            for frame in block.chunks(from) {
                samples.extend_from_slice(&frame[..2]);
            }
        }
        Ok(())
    })
    .map_err(|err| shown(&err))?;
    if channels == 0 || info.frames == 0 {
        return Err(shown(&"it holds no audio"));
    }
    let dir = root.join(SAMPLES);
    fs::create_dir_all(&dir).map_err(|err| shown(&err))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let staged = dir.join(format!(".import-{}-{stamp}.wav", std::process::id()));
    let report = xyn_media::export_wav(
        &staged,
        xyn_media::WavOptions {
            dither: false,
            ..xyn_media::WavOptions::new(rate, channels, xyn_media::WavEncoding::Float32)
        },
        |stream| stream.write(&samples),
    )
    .map_err(|err| shown(&err))?;
    let sha256 = xyn_media::hash_file(&staged)
        .map_err(|err| shown(&err))?
        .to_string();
    let name = format!("{sha256}.wav");
    let kept = dir.join(&name);
    if kept.exists() {
        let _ = fs::remove_file(&staged);
    } else {
        fs::rename(&staged, &kept).map_err(|err| shown(&err))?;
    }
    Ok(Imported {
        sha256,
        path: format!("{SAMPLES}/{name}"),
        sample_rate: rate,
        frames: report.frames,
        name: track_name(source),
    })
}

/// The longest name a channel or track is given from a file, within the session's 128-character labels with
/// room for "Add " before it in the step's name.
const NAME_MOST: usize = 100;

/// A track's name from a sample's file: its stem without control characters, cut short, or "Sample".
pub fn track_name(source: &Path) -> String {
    let stem = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let clean: String = stem
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_MOST)
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        "Sample".into()
    } else {
        clean.to_owned()
    }
}

/// The sample at which a tick of the project falls, at `rate`, through its tempo map.
pub fn tick_to_sample(project: &serde_json::Value, tick: u64, rate: u32) -> u64 {
    let tempo: xyn_protocol::TempoMap =
        serde_json::from_value(project["tempoMap"].clone()).unwrap_or_default();
    tempo
        .tick_to_sample(u32::try_from(tick).unwrap_or(u32::MAX), rate)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "xyn-library-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A short WAV of a rising ramp, at `rate`, with `channels`.
    fn wav(path: &Path, rate: u32, channels: usize, frames: usize) {
        xyn_media::export_wav(
            path,
            xyn_media::WavOptions::new(rate, channels, xyn_media::WavEncoding::Int16),
            |stream| {
                let ramp: Vec<f32> = (0..frames * channels)
                    .map(|i| (i / channels) as f32 / frames as f32 - 0.5)
                    .collect();
                stream.write(&ramp)
            },
        )
        .unwrap();
    }

    #[test]
    fn a_folder_lists_its_folders_then_its_audio_by_name() {
        let dir = scratch("list");
        let kit = dir.join("730! Drumkit");
        fs::create_dir_all(kit.join("Kicks")).unwrap();
        fs::create_dir_all(kit.join(".hidden")).unwrap();
        for name in [
            "Snare 10.wav",
            "Snare 2.WAV",
            "notes.txt",
            "Clap.flac",
            ".DS_Store",
        ] {
            fs::write(kit.join(name), b"").unwrap();
        }
        let names: Vec<(String, bool)> = list(&kit)
            .unwrap()
            .into_iter()
            .map(|item| (item.name, item.folder))
            .collect();
        assert_eq!(
            names,
            [
                ("Kicks".to_owned(), true),
                ("Clap.flac".into(), false),
                ("Snare 2.WAV".into(), false),
                ("Snare 10.wav".into(), false),
            ]
        );
        assert!(list(&dir.join("gone")).unwrap_err().contains("gone"));
    }

    #[test]
    fn the_rows_show_each_folder_and_what_is_open_in_it() {
        let dir = scratch("rows");
        let kit = dir.join("730! Drumkit");
        fs::create_dir_all(kit.join("808s")).unwrap();
        fs::write(kit.join("Kick.wav"), b"").unwrap();
        let mut library = Library::new(vec![BrowserFolder {
            path: dir.clone(),
            name: "samples".into(),
        }]);
        let names = |library: &Library| -> Vec<String> {
            library
                .rows(Vec::new())
                .into_iter()
                .map(|row| format!("{}{}", " ".repeat(row.depth.into()), row.name))
                .collect()
        };
        assert_eq!(names(&library), ["Current project", "samples"]);
        library.toggle(&dir);
        library.toggle(&kit);
        assert_eq!(
            names(&library),
            [
                "Current project",
                "samples",
                " 730! Drumkit",
                "  808s",
                "  Kick.wav"
            ]
        );
        let rows = library.rows(Vec::new());
        assert_eq!(rows[4].kind, Kind::Sample);
        assert_eq!(
            rows[4].path.as_deref(),
            Some(kit.join("Kick.wav").as_path())
        );
        library.toggle(&kit);
        assert_eq!(
            names(&library),
            ["Current project", "samples", " 730! Drumkit"]
        );
        // No folders: the browser says where they are chosen.
        assert_eq!(
            Library::new(Vec::new()).rows(Vec::new())[1].kind,
            Kind::Note
        );
    }

    #[test]
    fn a_sample_is_brought_in_at_the_engine_rate_once() {
        let dir = scratch("import");
        let source = dir.join("Kick 44k.wav");
        wav(&source, 44_100, 2, 4410);
        let root = dir.join("Projects");
        let imported = import(&source, &root, 48_000).unwrap();
        assert_eq!(imported.name, "Kick 44k");
        assert_eq!(imported.sample_rate, 48_000);
        assert_eq!(imported.frames, 4800);
        assert_eq!(imported.path, format!("Samples/{}.wav", imported.sha256));
        let kept = root.join(&imported.path);
        assert_eq!(
            xyn_media::hash_file(&kept).unwrap().to_string(),
            imported.sha256
        );
        let details = inspect(&kept, 100).unwrap();
        assert_eq!((details.rate, details.channels), (48_000, 2));
        assert_eq!(details.wave.len(), 100);
        assert!(
            details.wave[10].0 < -0.3 && details.wave[90].1 > 0.3,
            "{:?}",
            (details.wave[10], details.wave[90])
        );
        // The same sound again is the same file, and nothing is left behind.
        assert_eq!(import(&source, &root, 48_000).unwrap(), imported);
        assert_eq!(fs::read_dir(root.join(SAMPLES)).unwrap().count(), 1);
        assert_eq!(
            track_name(Path::new(&format!("/s/{}.wav", "k".repeat(300)))).len(),
            NAME_MOST
        );
        assert_eq!(track_name(Path::new("/s/ \u{7}.wav")), "Sample");
        // A file that is not audio says so.
        let text = dir.join("Not audio.wav");
        fs::write(&text, b"hello").unwrap();
        assert!(
            import(&text, &root, 48_000)
                .unwrap_err()
                .contains("Not audio.wav")
        );
    }
}
