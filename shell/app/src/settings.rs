//! The Settings window, as FL Studio's: tabs for MIDI, Audio, General and File, and the plug-in manager behind
//! File's "Manage plug-ins". Everything it shows is read from the system or from what the engine reported
//! (`xyn_shell_core::system`); a part the engine cannot do yet says so and offers no control for it.
//!
//! The audio device, rate, buffer and MIDI inputs are the engine's: Apply saves them where `xynd-maolan` reads
//! them (`$XDG_CONFIG_HOME/xyn/audio.json`) and restarts the service, and the Status lines are what the engine
//! then reports it opened. A choice the engine refuses is reported there too; the service falls back to its own
//! device so the window can still reach it. The folders and the scaling are the shell's own
//! (`$XDG_CONFIG_HOME/xyn/shell.json`) and apply at once.
//!
//! The view is self-contained and of a fixed size ([`SIZE`]), so the window-management code can host it as a
//! window of its own; today it floats over the shell's window, under the hint line.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::widget::{
    Space, button, column, container, mouse_area, pick_list, row, scrollable, text, text_input,
};
use iced::{Background, Border, Element, Length, Size, Task, alignment};
use xyn_shell_core::hint::{Over, Setting};
use xyn_shell_core::keys;
use xyn_shell_core::paint::{Colour, Design, Face};
use xyn_shell_core::system::{
    self, AudioChoice, AudioDevice, AudioStatus, BrowserFolder, Format, Kind, MidiDevice, Plugin,
    PluginFolder, ShellChoice,
};

use crate::{Message as Outer, colour, face};

/// The window's size: FL's settings window, a little wider for the plug-in manager's columns.
pub const SIZE: Size = Size::new(780.0, 640.0);

/// How often the engine's status is read again while the window is open (its underrun count moves).
const REREAD: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    Midi,
    #[default]
    Audio,
    General,
    File,
    /// The plug-in manager, opened from File.
    Plugins,
}

impl Tab {
    const TABS: [(Self, &'static str); 4] = [
        (Self::Midi, "MIDI"),
        (Self::Audio, "Audio"),
        (Self::General, "General"),
        (Self::File, "File"),
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Midi => "Settings - MIDI",
            Self::Audio => "Settings - Audio devices",
            Self::General => "Settings - General",
            Self::File => "Settings - Files and folders",
            Self::Plugins => "Plug-in manager",
        }
    }
}

/// Where a folder picked with the system's folder dialog goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Browser,
    Plugin,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Open(Tab),
    /// F10: opens the window on the tab it was last on, or closes it.
    Toggle,
    Close,
    Tab(Tab),
    /// Read the devices, the folders and the engine's status again.
    Refresh,
    Device(Choice<String>),
    Input(Choice<String>),
    Rate(u32),
    Period(Frames),
    Periods(usize),
    /// Save the audio choice and restart the engine on it.
    Apply,
    /// Forget the changes not yet applied.
    Revert,
    /// Light or darken a MIDI input (its node).
    Midi(String),
    BrowserPath(String),
    AddBrowser,
    RemoveBrowser(usize),
    PluginPath(String),
    PluginFormat(Format),
    AddPlugin,
    RemovePlugin(usize),
    PluginOn(usize),
    /// Ask the system's folder dialog for a folder.
    Browse(Target),
    Picked(Target, Result<Option<PathBuf>, String>),
    Find,
    Found(Vec<Plugin>),
    Filter(String),
}

const NOT_MANAGED: &str = "This window is not on the XynOS engine service (a demo, or another socket): Apply would restart a service it does not show, so it is off.";

/// What the main window must do after a change here.
#[derive(Debug)]
pub enum Effect {
    None,
    Task(Task<Message>),
    /// The audio choice was saved: the engine service restarts to open it.
    RestartEngine,
}

/// An item of a pick list: the value and the words shown for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice<T> {
    pub value: T,
    pub words: String,
}

impl<T> fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words)
    }
}

/// A buffer length, shown with its time at the chosen rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frames {
    pub frames: usize,
    pub rate: u32,
}

impl fmt::Display for Frames {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} smp ({:.1} ms)",
            self.frames,
            system::frames_ms(self.frames, self.rate)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FormatItem(Format);

impl fmt::Display for FormatItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.words())
    }
}

/// The window's state: what was read, and what is being changed.
#[derive(Debug)]
pub struct Settings {
    pub open: bool,
    /// Whether the shell is attached to the `xynd` user service, the one Apply restarts. A demo session or a
    /// service on another socket is not: Apply would restart a service this window does not show.
    pub managed: bool,
    tab: Tab,
    config: Option<PathBuf>,
    runtime: Option<PathBuf>,
    /// Where the system's devices are listed: `/proc/asound` and `/dev/snd`, or a test's folders.
    proc: PathBuf,
    dev: PathBuf,
    devices: Vec<AudioDevice>,
    pipewire: Option<String>,
    choice: AudioChoice,
    saved: AudioChoice,
    /// What reading the saved choice said, when it could not be read.
    choice_problem: Option<String>,
    status: Result<Option<AudioStatus>, String>,
    read: Instant,
    midi: Vec<MidiDevice>,
    shell: ShellChoice,
    // A failed save must not be undone by the next poll of shell.json.
    shell_unsaved: bool,
    system_folders: Vec<PluginFolder>,
    plugins: Option<Vec<Plugin>>,
    finding: bool,
    filter: String,
    browser_path: String,
    plugin_path: String,
    plugin_format: Format,
    /// The system's folder dialog, if it has one.
    picker: Option<&'static str>,
    /// The last thing the window did or could not do.
    said: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self::new(
            system::config_dir(),
            system::runtime_dir(),
            PathBuf::from("/proc/asound"),
            PathBuf::from("/dev/snd"),
        )
    }
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

impl Settings {
    pub fn new(
        config: Option<PathBuf>,
        runtime: Option<PathBuf>,
        proc: PathBuf,
        dev: PathBuf,
    ) -> Self {
        let (shell, problem) = match config.as_deref().map(ShellChoice::load) {
            Some(Ok(shell)) => (shell, None),
            Some(Err(why)) => (ShellChoice::default(), Some(why)),
            None => (ShellChoice::default(), None),
        };
        Self {
            open: false,
            managed: false,
            tab: Tab::default(),
            config,
            runtime,
            proc,
            dev,
            devices: Vec::new(),
            pipewire: None,
            choice: AudioChoice::default(),
            saved: AudioChoice::default(),
            choice_problem: None,
            status: Ok(None),
            read: Instant::now(),
            midi: Vec::new(),
            shell,
            shell_unsaved: false,
            system_folders: Vec::new(),
            plugins: None,
            finding: false,
            filter: String::new(),
            browser_path: String::new(),
            plugin_path: String::new(),
            plugin_format: Format::Clap,
            picker: ["kdialog", "zenity"]
                .into_iter()
                .find(|program| on_path(program)),
            said: problem,
        }
    }

    /// Read everything the window shows again.
    pub fn read(&mut self) {
        self.pipewire = system::pipewire_output();
        self.devices = system::audio_devices(&self.proc, self.pipewire.as_deref());
        self.midi = system::midi_devices(&self.dev, &self.proc);
        match self.config.as_deref().map(AudioChoice::load) {
            Some(Ok(choice)) => {
                // A change not yet applied survives a Refresh.
                if self.choice == self.saved {
                    self.choice = choice.clone();
                }
                self.saved = choice;
                self.choice_problem = None;
            }
            Some(Err(why)) => self.choice_problem = Some(why),
            None => {
                self.choice_problem =
                    Some("set XDG_CONFIG_HOME or HOME to keep settings".to_owned())
            }
        }
        self.system_folders = system::standard_folders(|name| std::env::var(name).ok());
        self.read_status();
        self.read_shell();
    }

    fn read_shell(&mut self) {
        self.read = Instant::now();
        // Keep the last usable choices if an external writer is partway through a save.
        if !self.shell_unsaved
            && let Some(dir) = &self.config
            && let Ok(choice) = ShellChoice::load(dir)
        {
            self.shell = choice;
        }
    }

    fn read_status(&mut self) {
        self.status = match self.runtime.as_deref() {
            Some(dir) => AudioStatus::load(dir),
            None => Err("XDG_RUNTIME_DIR is not set".to_owned()),
        };
    }

    /// The sample folders the browser lists (File).
    pub fn browser_folders(&self) -> &[system::BrowserFolder] {
        &self.shell.browser_folders
    }

    /// The rate the engine opened its device at, as it reports it now.
    pub fn engine_rate(&mut self) -> Option<u32> {
        self.read_status();
        self.status
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .map(|status| status.rate_hz)
    }

    /// Shared sample folders can change even while Settings is closed.
    pub fn tick(&mut self) {
        if self.read.elapsed() >= REREAD {
            self.read_shell();
            if self.open {
                self.read_status();
            }
        }
    }

    fn plugin_folders(&self) -> Vec<PluginFolder> {
        self.shell.plugin_folders(&self.system_folders)
    }

    fn save_shell(&mut self) {
        let Some(dir) = &self.config else {
            self.said = Some("Not saved: set XDG_CONFIG_HOME or HOME.".to_owned());
            return;
        };
        let saved = self.shell.save(dir);
        self.shell_unsaved = saved.is_err();
        if let Err(why) = saved {
            self.said = Some(format!("Not saved: {why}"));
        }
    }

    pub fn update(&mut self, message: Message) -> Effect {
        match message {
            Message::Open(tab) => {
                self.open = true;
                self.tab = tab;
                self.read();
            }
            Message::Toggle if self.open => self.open = false,
            Message::Toggle => return self.update(Message::Open(self.tab)),
            Message::Close => self.open = false,
            Message::Tab(tab) => {
                self.tab = tab;
                if tab == Tab::Plugins && self.plugins.is_none() && !self.finding {
                    return self.update(Message::Find);
                }
            }
            Message::Refresh => {
                self.read();
                self.said = Some("Devices, folders and the engine's status read again.".to_owned());
            }
            Message::Device(device) => self.choice.device = Some(device.value),
            Message::Input(input) => self.choice.input_device = Some(input.value),
            Message::Rate(rate) => self.choice.rate_hz = Some(rate),
            Message::Period(frames) => self.choice.period_frames = Some(frames.frames),
            Message::Periods(periods) => self.choice.periods = Some(periods),
            Message::Midi(node) => {
                let mut inputs = self.choice.midi_inputs.clone().unwrap_or_default();
                if let Some(at) = inputs.iter().position(|input| *input == node) {
                    inputs.remove(at);
                } else {
                    inputs.push(node);
                }
                self.choice.midi_inputs = Some(inputs);
            }
            Message::Revert => {
                self.choice = self.saved.clone();
                self.said = Some("Changes not applied were taken back.".to_owned());
            }
            Message::Apply if !self.managed => {
                self.said = Some(NOT_MANAGED.to_owned());
            }
            Message::Apply => {
                let Some(dir) = self.config.clone() else {
                    self.said = Some("Not applied: set XDG_CONFIG_HOME or HOME.".to_owned());
                    return Effect::None;
                };
                return match self.choice.save(&dir) {
                    Ok(()) => {
                        self.saved = self.choice.clone();
                        self.said = Some(
                            "Saved. The engine restarts on it now; playback stops while it does."
                                .to_owned(),
                        );
                        Effect::RestartEngine
                    }
                    Err(why) => {
                        self.said = Some(format!("Not applied: {why}"));
                        Effect::None
                    }
                };
            }
            Message::BrowserPath(path) => self.browser_path = path,
            Message::AddBrowser => {
                let path = PathBuf::from(self.browser_path.trim());
                if let Some(why) = not_a_folder(&path) {
                    self.said = Some(why);
                } else if self
                    .shell
                    .browser_folders
                    .iter()
                    .any(|folder| folder.path == path)
                {
                    self.said = Some(format!("{} is already listed.", path.display()));
                } else {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.shell
                        .browser_folders
                        .push(BrowserFolder { path, name });
                    self.browser_path.clear();
                    self.save_shell();
                }
            }
            Message::RemoveBrowser(index) => {
                if index < self.shell.browser_folders.len() {
                    self.shell.browser_folders.remove(index);
                    self.save_shell();
                }
            }
            Message::PluginPath(path) => self.plugin_path = path,
            Message::PluginFormat(format) => self.plugin_format = format,
            Message::AddPlugin => {
                let path = PathBuf::from(self.plugin_path.trim());
                let format = self.plugin_format;
                if let Some(why) = not_a_folder(&path) {
                    self.said = Some(why);
                } else if self
                    .plugin_folders()
                    .iter()
                    .any(|f| f.format == format && f.path == path)
                {
                    self.said = Some(format!(
                        "{} is already searched for {}.",
                        path.display(),
                        format.words()
                    ));
                } else {
                    self.shell.plugin_folders.push(PluginFolder {
                        format,
                        path,
                        on: true,
                        added: true,
                    });
                    self.plugin_path.clear();
                    self.save_shell();
                    self.plugins = None;
                }
            }
            Message::RemovePlugin(index) => {
                let Some(folder) = self.plugin_folders().get(index).cloned() else {
                    return Effect::None;
                };
                if folder.added {
                    self.shell.plugin_folders.retain(|kept| {
                        !(kept.added && kept.format == folder.format && kept.path == folder.path)
                    });
                    self.save_shell();
                    self.plugins = None;
                }
            }
            Message::PluginOn(index) => {
                let Some(folder) = self.plugin_folders().get(index).cloned() else {
                    return Effect::None;
                };
                let same = |kept: &PluginFolder| {
                    kept.added == folder.added
                        && kept.format == folder.format
                        && kept.path == folder.path
                };
                match self.shell.plugin_folders.iter_mut().find(|kept| same(kept)) {
                    Some(kept) => kept.on = !folder.on,
                    None => self.shell.plugin_folders.push(PluginFolder {
                        on: !folder.on,
                        ..folder
                    }),
                }
                self.save_shell();
                self.plugins = None;
            }
            Message::Browse(target) => {
                let Some(program) = self.picker else {
                    self.said =
                        Some("No folder dialog on this system: type the folder's path.".to_owned());
                    return Effect::None;
                };
                let start = std::env::var("HOME").unwrap_or_else(|_| "/".to_owned());
                return Effect::Task(Task::perform(
                    async move { pick_folder(program, &start) },
                    move |picked| Message::Picked(target, picked),
                ));
            }
            Message::Picked(target, picked) => match picked {
                Ok(Some(path)) => {
                    let path = path.to_string_lossy().into_owned();
                    return self.update(match target {
                        Target::Browser => Message::BrowserPath(path),
                        Target::Plugin => Message::PluginPath(path),
                    });
                }
                Ok(None) => {}
                Err(why) => self.said = Some(format!("The folder dialog failed: {why}")),
            },
            Message::Find => {
                self.finding = true;
                let folders = self.plugin_folders();
                return Effect::Task(Task::perform(
                    async move { system::find_plugins(&folders) },
                    Message::Found,
                ));
            }
            Message::Found(plugins) => {
                self.finding = false;
                self.said = Some(format!(
                    "{} plug-in{} found in the folders that are on.",
                    plugins.len(),
                    if plugins.len() == 1 { "" } else { "s" }
                ));
                self.plugins = Some(plugins);
            }
            Message::Filter(words) => self.filter = words,
        }
        Effect::None
    }
}

fn not_a_folder(path: &Path) -> Option<String> {
    if path.as_os_str().is_empty() {
        Some("Type a folder's path first.".to_owned())
    } else if !path.is_absolute() {
        Some(format!(
            "{} is not a whole path (it must start with /).",
            path.display()
        ))
    } else if !path.is_dir() {
        Some(format!(
            "{} is not a folder on this system.",
            path.display()
        ))
    } else {
        None
    }
}

/// The system's folder dialog. `Ok(None)`: the person closed it without choosing.
fn pick_folder(program: &str, start: &str) -> Result<Option<PathBuf>, String> {
    let mut command = std::process::Command::new(program);
    match program {
        "kdialog" => command.args(["--getexistingdirectory", start]),
        _ => command.args([
            "--file-selection",
            "--directory",
            "--filename",
            &format!("{start}/"),
        ]),
    };
    let out = command.output().map_err(|err| err.to_string())?;
    let chosen = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    Ok((out.status.success() && !chosen.is_empty()).then(|| PathBuf::from(chosen)))
}

// ----- Drawing -----

fn words<'a>(content: impl text::IntoFragment<'a>, size: f32, ink: Colour) -> text::Text<'a> {
    text(content)
        .font(face(Face::Label600))
        .size(size)
        .color(colour(ink))
}

fn mono<'a>(content: impl text::IntoFragment<'a>, ink: Colour) -> text::Text<'a> {
    text(content)
        .font(face(Face::Mono400))
        .size(12)
        .color(colour(ink))
}

fn hinted<'a>(
    content: impl Into<Element<'a, Outer>>,
    name: &'static str,
    does: &'static str,
) -> Element<'a, Outer> {
    let over = Over::Setting(Setting { name, does });
    mouse_area(content)
        .on_enter(Outer::Hover(over))
        .on_exit(Outer::Unhover(over))
        .into()
}

fn send(message: Message) -> Outer {
    Outer::Settings(message)
}

/// A key: the bevelled button of the shell's bar. `None` draws it unavailable.
fn key<'a>(label: &'a str, message: Option<Message>, lit: bool) -> button::Button<'a, Outer> {
    let design = Design::get();
    let live = message.is_some();
    button(text(label).font(face(Face::Label700)).size(12))
        .padding([4, 12])
        .on_press_maybe(message.map(send))
        .style(move |_, status| button::Style {
            background: Some(Background::Color(colour(match () {
                () if lit => design.accent,
                () if !live => design.well,
                () if status == button::Status::Pressed => design.well,
                () if status == button::Status::Hovered => design.hover,
                () => design.control,
            }))),
            text_color: colour(match () {
                () if lit => design.on_accent,
                () if !live => design.text_muted,
                () => design.text,
            }),
            border: Border {
                color: colour(design.border),
                width: 1.0,
                radius: 3.0.into(),
            },
            ..button::Style::default()
        })
}

/// A light: lit when on, as mute and the rack's steps are in the XynOS look, with its words beside it.
fn light<'a>(
    on: bool,
    label: impl text::IntoFragment<'a>,
    message: Option<Message>,
) -> Element<'a, Outer> {
    let design = Design::get();
    let live = message.is_some();
    let lamp = container(Space::new().width(12).height(12)).style(move |_| container::Style {
        background: Some(Background::Color(colour(if on {
            design.accent
        } else {
            design.well
        }))),
        border: Border {
            color: colour(if on {
                design.bevel_light
            } else {
                design.bevel_dark
            }),
            width: 1.0,
            radius: 6.0.into(),
        },
        ..container::Style::default()
    });
    button(
        row![
            lamp,
            words(
                label,
                13.0,
                if live { design.text } else { design.text_muted }
            )
        ]
        .spacing(8)
        .align_y(alignment::Vertical::Center),
    )
    .padding([2, 2])
    .on_press_maybe(message.map(send))
    .style(|_, _| button::Style::default())
    .into()
}

fn picker<'a, T: ToString + PartialEq + Clone + 'a>(
    options: Vec<T>,
    selected: Option<T>,
    on: impl Fn(T) -> Message + 'a,
    width: f32,
) -> Element<'a, Outer> {
    let design = Design::get();
    pick_list(options, selected, move |value| send(on(value)))
        .font(face(Face::Label600))
        .text_size(13)
        .width(Length::Fixed(width))
        .padding([5, 8])
        .style(move |_, status| pick_list::Style {
            text_color: colour(design.text),
            placeholder_color: colour(design.text_muted),
            handle_color: colour(design.text_secondary),
            background: Background::Color(colour(if status == pick_list::Status::Hovered {
                design.hover
            } else {
                design.well
            })),
            border: Border {
                color: colour(design.border),
                width: 1.0,
                radius: 3.0.into(),
            },
        })
        .into()
}

fn field<'a>(
    placeholder: &'a str,
    value: &'a str,
    on: fn(String) -> Message,
) -> Element<'a, Outer> {
    let design = Design::get();
    text_input(placeholder, value)
        .on_input(move |words| send(on(words)))
        .font(face(Face::Mono400))
        .size(12)
        .padding([5, 8])
        .style(move |_, _| text_input::Style {
            background: Background::Color(colour(design.well)),
            border: Border {
                color: colour(design.border),
                width: 1.0,
                radius: 3.0.into(),
            },
            icon: colour(design.text_secondary),
            placeholder: colour(design.text_muted),
            value: colour(design.text),
            selection: colour(design.select),
        })
        .into()
}

/// A panel with its title on a tab at its top left, as FL's settings sections are drawn.
fn section<'a>(title: &'a str, body: impl Into<Element<'a, Outer>>) -> Element<'a, Outer> {
    let design = Design::get();
    let tab = container(words(title, 13.0, design.text))
        .padding([3, 10])
        .style(move |_| container::Style {
            background: Some(Background::Color(colour(design.raised))),
            border: Border {
                color: colour(design.border),
                width: 1.0,
                radius: iced::border::Radius {
                    top_left: 3.0,
                    top_right: 3.0,
                    bottom_right: 0.0,
                    bottom_left: 0.0,
                },
            },
            ..container::Style::default()
        });
    column![
        tab,
        container(body)
            .padding(12)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(colour(design.panel))),
                border: Border {
                    color: colour(design.border),
                    width: 1.0,
                    radius: iced::border::Radius {
                        top_left: 0.0,
                        top_right: 3.0,
                        bottom_right: 3.0,
                        bottom_left: 3.0
                    }
                },
                ..container::Style::default()
            }),
    ]
    .into()
}

/// A control with its label to its right, as FL lays its settings out.
fn labelled<'a>(control: Element<'a, Outer>, label: &'a str) -> Element<'a, Outer> {
    let design = Design::get();
    row![control, words(label, 13.0, design.text)]
        .spacing(10)
        .align_y(alignment::Vertical::Center)
        .into()
}

/// A line of the "not yet" kind: what the engine cannot do, in the muted ink.
fn note<'a>(content: impl text::IntoFragment<'a>) -> Element<'a, Outer> {
    let design = Design::get();
    text(content)
        .font(face(Face::Ui400))
        .size(12)
        .color(colour(design.text_secondary))
        .into()
}

impl Settings {
    /// The window itself, [`SIZE`] large.
    pub fn window(&self) -> Element<'_, Outer> {
        let design = Design::get();
        let title = row![
            words(self.tab.title(), 15.0, design.text),
            Space::new().width(Length::Fill),
            hinted(
                key("Refresh", Some(Message::Refresh), false),
                "Refresh",
                "reads the devices, folders and the engine's status again"
            ),
            hinted(
                key("Close", Some(Message::Close), false),
                "Close",
                "closes Settings (F10 opens it again)"
            ),
        ]
        .spacing(8)
        .align_y(alignment::Vertical::Center);
        let tabs = row(Tab::TABS.map(|(tab, label)| {
            let lit = self.tab == tab || (tab == Tab::File && self.tab == Tab::Plugins);
            key(label, Some(Message::Tab(tab)), lit).into()
        }))
        .spacing(4);
        let body: Element<'_, Outer> = match self.tab {
            Tab::Audio => self.audio(),
            Tab::Midi => self.midi(),
            Tab::General => self.general(),
            Tab::File => self.file(),
            Tab::Plugins => self.plugins(),
        };
        let said = words(
            self.said.clone().unwrap_or_default(),
            12.0,
            design.text_secondary,
        );
        container(column![title, tabs, scrollable(body).height(Length::Fill), said].spacing(10))
            .padding(14)
            .width(Length::Fixed(SIZE.width))
            .height(Length::Fixed(SIZE.height))
            .style(move |_| container::Style {
                background: Some(Background::Color(colour(design.chassis))),
                border: Border {
                    color: colour(design.bevel_light),
                    width: 1.0,
                    radius: 4.0.into(),
                },
                ..container::Style::default()
            })
            .into()
    }

    fn rate(&self) -> u32 {
        self.choice.rate_hz.unwrap_or(system::DEFAULT_RATE)
    }

    fn audio(&self) -> Element<'_, Outer> {
        let design = Design::get();
        let device_name = self
            .choice
            .device
            .clone()
            .unwrap_or_else(|| system::DEFAULT_DEVICE.to_owned());
        let mut outputs: Vec<Choice<String>> = self
            .devices
            .iter()
            .filter(|device| device.playback)
            .map(|device| Choice {
                value: device.name.clone(),
                words: device.label.clone(),
            })
            .collect();
        // A saved device that is not plugged in now is still shown as chosen.
        if !outputs.iter().any(|choice| choice.value == device_name) {
            outputs.push(Choice {
                words: format!("{device_name} (not found now)"),
                value: device_name.clone(),
            });
        }
        let selected = outputs
            .iter()
            .find(|choice| choice.value == device_name)
            .cloned();
        let input_name = self
            .choice
            .input_device
            .clone()
            .unwrap_or_else(|| "null".to_owned());
        let mut inputs = vec![Choice {
            value: "null".to_owned(),
            words: "None (silence)".to_owned(),
        }];
        inputs.extend(
            self.devices
                .iter()
                .filter(|device| device.capture)
                .map(|device| Choice {
                    value: device.name.clone(),
                    words: device.label.clone(),
                }),
        );
        if !inputs.iter().any(|choice| choice.value == input_name) {
            inputs.push(Choice {
                words: format!("{input_name} (not found now)"),
                value: input_name.clone(),
            });
        }
        let input = inputs
            .iter()
            .find(|choice| choice.value == input_name)
            .cloned();
        let rate = self.rate();
        let period = self.choice.period_frames.unwrap_or(system::DEFAULT_PERIOD);
        let periods = self.choice.periods.unwrap_or(system::DEFAULT_PERIODS);
        let frames: Vec<Frames> = system::PERIODS
            .iter()
            .map(|&frames| Frames { frames, rate })
            .collect();
        let changed = self.choice != self.saved;
        let io = column![
            hinted(
                labelled(picker(outputs, selected, Message::Device, 440.0), "Device"),
                "Output device",
                "the sound card or PipeWire output the engine plays through"
            ),
            hinted(
                labelled(picker(inputs, input, Message::Input, 440.0), "Input"),
                "Input device",
                "what the engine records from; None opens no microphone"
            ),
            row![
                hinted(
                    labelled(
                        picker(system::RATES.to_vec(), Some(rate), Message::Rate, 110.0),
                        "Sample rate (Hz)"
                    ),
                    "Sample rate",
                    "the engine's clock; audio files play only at this rate"
                ),
                Space::new().width(24),
                hinted(
                    labelled(
                        picker(vec![2, 3, 4], Some(periods), Message::Periods, 60.0),
                        "Periods"
                    ),
                    "Periods",
                    "buffers the device queues: more is safer against underruns, and later"
                ),
            ]
            .align_y(alignment::Vertical::Center),
            hinted(
                labelled(
                    picker(
                        frames,
                        Some(Frames {
                            frames: period,
                            rate
                        }),
                        Message::Period,
                        170.0
                    ),
                    "Buffer length"
                ),
                "Buffer length",
                "frames per period: shorter answers sooner, longer is safer against underruns"
            ),
            self.status_lines(),
            row![
                hinted(
                    key(
                        "Apply",
                        (changed && self.managed).then_some(Message::Apply),
                        changed && self.managed
                    ),
                    "Apply",
                    "saves the choice and restarts the engine on it"
                ),
                hinted(
                    key("Revert", changed.then_some(Message::Revert), false),
                    "Revert",
                    "takes back the changes not yet applied"
                ),
                words(
                    if changed {
                        "Not applied yet: Apply restarts the engine, which stops playback."
                    } else {
                        ""
                    },
                    12.0,
                    design.text_secondary
                ),
            ]
            .spacing(8)
            .align_y(alignment::Vertical::Center),
        ]
        .spacing(10);
        let mut io = io;
        if !self.managed {
            io = io.push(note(NOT_MANAGED));
        }
        if let Some(problem) = &self.choice_problem {
            io = io.push(note(format!(
                "The saved choice could not be read: {problem}"
            )));
        }
        column![
            section("Input / output", io),
            section(
                "Engine",
                column![
                    note("Audio files are played at the engine's rate as they are: nothing resamples them yet, so a project's 48 kHz files are refused at another rate."),
                    note("Mixer, CPU and resampling options appear here as the engine gains them."),
                ]
                .spacing(6)
            ),
        ]
        .spacing(12)
        .into()
    }

    /// The Status lines: what the engine reports it opened.
    fn status_lines(&self) -> Element<'_, Outer> {
        let design = Design::get();
        let lines: Element<'_, Outer> = match &self.status {
            Err(why) => note(format!("The engine's status could not be read: {why}")),
            Ok(None) => note(
                "The control service has not reported an audio device: it is not running, or runs without the audio engine.",
            ),
            Ok(Some(status)) => {
                let mut lines = column![
                    row![
                        words("Open", 13.0, design.play),
                        mono(
                            format!(
                                "at {} Hz on {}, {} output{} and {} input{}",
                                status.rate_hz,
                                status.device,
                                status.output_channels,
                                if status.output_channels == 1 { "" } else { "s" },
                                status.input_channels,
                                if status.input_channels == 1 { "" } else { "s" },
                            ),
                            design.text
                        ),
                    ]
                    .spacing(6),
                    mono(
                        format!(
                            "Buffer {} smp x {} ({:.1} ms output latency)",
                            status.period_frames,
                            status.periods,
                            status.ms(status.output_latency_frames)
                        ),
                        design.text
                    ),
                    mono(
                        format!(
                            "{} underrun{}",
                            status.underruns,
                            if status.underruns == 1 { "" } else { "s" }
                        ),
                        if status.underruns == 0 {
                            design.text
                        } else {
                            design.record
                        }
                    ),
                    mono(status.engine.clone(), design.text_secondary),
                ]
                .spacing(3);
                if let Some(why) = &status.refused {
                    lines = lines.push(
                        words(
                            format!("Your choice was not opened ({why}); the service's own device is playing instead."),
                            12.0,
                            design.record,
                        ),
                    );
                }
                lines.into()
            }
        };
        row![
            words("Status", 13.0, design.text_secondary).width(Length::Fixed(52.0)),
            lines
        ]
        .spacing(8)
        .into()
    }

    fn midi(&self) -> Element<'_, Outer> {
        let design = Design::get();
        let chosen = self.choice.midi_inputs.clone().unwrap_or_default();
        let engine = |node: &str| -> (String, Colour) {
            let reported = match &self.status {
                Ok(Some(status)) => status.midi_inputs.iter().find(|input| input.device == node),
                _ => None,
            };
            match reported {
                Some(input) if input.open => ("Open in the engine".to_owned(), design.play),
                Some(input) => (
                    format!("Refused: {}", input.refused.clone().unwrap_or_default()),
                    design.record,
                ),
                None => (String::new(), design.text_secondary),
            }
        };
        let mut list = column![row![
            words("Device", 12.0, design.text_secondary).width(Length::FillPortion(3)),
            words("Port", 12.0, design.text_secondary).width(Length::FillPortion(2)),
            words("Engine", 12.0, design.text_secondary).width(Length::FillPortion(2)),
        ]]
        .spacing(6);
        if self.midi.is_empty() {
            list = list.push(note(format!(
                "No MIDI devices found ({} has no midiC*D* nodes). Plug in a controller and press Refresh.",
                self.dev.display()
            )));
        }
        // A chosen input that is not plugged in now stays listed, so it can be switched off.
        let missing: Vec<MidiDevice> = chosen
            .iter()
            .filter(|node| !self.midi.iter().any(|device| device.node == **node))
            .map(|node| MidiDevice {
                node: node.clone(),
                name: format!("{node} (not found now)"),
            })
            .collect();
        for device in self.midi.iter().chain(&missing) {
            let on = chosen.contains(&device.node);
            let (state, ink) = engine(&device.node);
            list = list.push(
                row![
                    container(hinted(
                        light(
                            on,
                            device.name.clone(),
                            Some(Message::Midi(device.node.clone()))
                        ),
                        "MIDI input",
                        "lit: the engine opens this device as an input when it restarts (Apply)"
                    ))
                    .width(Length::FillPortion(3)),
                    mono(device.node.clone(), design.text_secondary).width(Length::FillPortion(2)),
                    words(state, 12.0, ink).width(Length::FillPortion(2)),
                ]
                .align_y(alignment::Vertical::Center),
            );
        }
        let changed = self.choice != self.saved;
        column![
            section(
                "Input",
                column![
                    list,
                    row![
                        hinted(
                            key("Apply", (changed && self.managed).then_some(Message::Apply), changed && self.managed),
                            "Apply",
                            "saves the choice and restarts the engine on it"
                        ),
                        hinted(
                            key("Revert", changed.then_some(Message::Revert), false),
                            "Revert",
                            "takes back the changes not yet applied"
                        ),
                    ]
                    .spacing(8),
                    note("The engine opens the lit inputs. Playing a track from them is not wired yet: notes reach no track until the engine plays instrument tracks."),
                ]
                .spacing(10)
            ),
            section(
                "Output",
                note("MIDI output is not wired yet: the engine can open an output, but nothing in XynOS sends to one."),
            ),
        ]
        .spacing(12)
        .into()
    }

    fn general(&self) -> Element<'_, Outer> {
        let design = Design::get();
        let shortcuts = column(keys::XYNOS.iter().map(|(chord, target)| {
            row![
                mono(*chord, design.text).width(Length::Fixed(90.0)),
                words(action_words(target), 13.0, design.text),
            ]
            .into()
        }))
        .spacing(3);
        let status = match &self.status {
            Ok(Some(status)) => status.engine.clone(),
            _ => "not reported".to_owned(),
        };
        column![
            section(
                "Display",
                note("The window draws its 1920 by 1080 page scaled to fit itself, so it has no scaling setting of its own."),
            ),
            section(
                "Shortcuts (XynOS keymap)",
                column![shortcuts, note("Hovering a control names it and its shortcut in the hint line.")].spacing(8),
            ),
            section(
                "System",
                column![
                    row![words("Audio engine", 13.0, design.text_secondary).width(Length::Fixed(130.0)), mono(status, design.text)],
                    row![
                        words("PipeWire output", 13.0, design.text_secondary).width(Length::Fixed(130.0)),
                        mono(self.pipewire.clone().unwrap_or_else(|| "not reported (wpctl did not answer)".to_owned()), design.text)
                    ],
                    row![
                        words("Settings folder", 13.0, design.text_secondary).width(Length::Fixed(130.0)),
                        mono(self.config.as_ref().map_or_else(|| "none".to_owned(), |dir| dir.display().to_string()), design.text)
                    ],
                ]
                .spacing(4)
            ),
        ]
        .spacing(12)
        .into()
    }

    fn file(&self) -> Element<'_, Outer> {
        let design = Design::get();
        let mut folders = column![row![
            words("Folder", 12.0, design.text_secondary).width(Length::FillPortion(3)),
            words("Browser name", 12.0, design.text_secondary).width(Length::FillPortion(1)),
            Space::new().width(70),
        ]]
        .spacing(4);
        if self.shell.browser_folders.is_empty() {
            folders = folders.push(note("No folders added."));
        }
        for (index, folder) in self.shell.browser_folders.iter().enumerate() {
            folders = folders.push(
                row![
                    mono(folder.path.display().to_string(), design.text)
                        .width(Length::FillPortion(3)),
                    words(folder.name.clone(), 13.0, design.text).width(Length::FillPortion(1)),
                    hinted(
                        key("Remove", Some(Message::RemoveBrowser(index)), false),
                        "Remove folder",
                        "the browser stops listing it; nothing on disk changes"
                    ),
                ]
                .align_y(alignment::Vertical::Center),
            );
        }
        let mut add = row![field(
            "/home/you/Samples",
            &self.browser_path,
            Message::BrowserPath
        )]
        .spacing(6);
        if self.picker.is_some() {
            add = add.push(hinted(
                key("Browse", Some(Message::Browse(Target::Browser)), false),
                "Browse",
                "chooses a folder with the system's folder dialog",
            ));
        }
        add = add.push(hinted(
            key("Add", Some(Message::AddBrowser), false),
            "Add folder",
            "the browser lists this folder",
        ));
        let on = self
            .plugin_folders()
            .iter()
            .filter(|folder| folder.on)
            .count();
        column![
            section(
                "Plug-ins",
                row![
                    hinted(key("Manage plug-ins", Some(Message::Tab(Tab::Plugins)), false), "Manage plug-ins", "the plug-in search folders and what is in them"),
                    words(format!("{on} folders searched for LV2, CLAP and VST3"), 13.0, design.text_secondary),
                ]
                .spacing(10)
                .align_y(alignment::Vertical::Center),
            ),
            section(
                "Browser extra search folders",
                column![
                    folders,
                    add.align_y(alignment::Vertical::Center),
                    note("Saved with the shell's settings for the browser, which lists the project's own patterns and audio today."),
                ]
                .spacing(8)
            ),
        ]
        .spacing(12)
        .into()
    }

    fn plugins(&self) -> Element<'_, Outer> {
        let design = Design::get();
        let folders_list = self.plugin_folders();
        let mut folders = column![].spacing(3);
        for (index, folder) in folders_list.iter().enumerate() {
            let exists = folder.path.is_dir();
            let mut line = row![
                hinted(
                    light(
                        folder.on,
                        folder.format.words(),
                        Some(Message::PluginOn(index))
                    ),
                    "Search this folder",
                    "lit: Find installed plug-ins looks in this folder"
                ),
                mono(
                    folder.path.display().to_string(),
                    if exists {
                        design.text
                    } else {
                        design.text_muted
                    }
                ),
            ]
            .spacing(8)
            .align_y(alignment::Vertical::Center);
            if folder.added {
                line = line.push(Space::new().width(Length::Fill)).push(hinted(
                    key("Remove", Some(Message::RemovePlugin(index)), false),
                    "Remove folder",
                    "stops searching this folder; nothing on disk changes",
                ));
            }
            folders = folders.push(line);
        }
        let formats: Vec<FormatItem> = Format::ALL
            .iter()
            .map(|&format| FormatItem(format))
            .collect();
        let mut add = row![
            picker(
                formats,
                Some(FormatItem(self.plugin_format)),
                |FormatItem(format)| Message::PluginFormat(format),
                80.0
            ),
            field("/path/to/plugins", &self.plugin_path, Message::PluginPath),
        ]
        .spacing(6)
        .align_y(alignment::Vertical::Center);
        if self.picker.is_some() {
            add = add.push(key("Browse", Some(Message::Browse(Target::Plugin)), false));
        }
        add = add.push(hinted(
            key("Add", Some(Message::AddPlugin), false),
            "Add folder",
            "searches this folder for plug-ins of the chosen format",
        ));
        let filter = self.filter.to_lowercase();
        let shown: Vec<&Plugin> = self
            .plugins
            .iter()
            .flatten()
            .filter(|plugin| {
                filter.is_empty()
                    || plugin.name.to_lowercase().contains(&filter)
                    || plugin
                        .vendor
                        .as_deref()
                        .is_some_and(|vendor| vendor.to_lowercase().contains(&filter))
            })
            .collect();
        let heading = row![
            words("Name", 12.0, design.text_secondary).width(Length::FillPortion(4)),
            words("Status", 12.0, design.text_secondary).width(Length::FillPortion(2)),
            words("Format", 12.0, design.text_secondary).width(Length::FillPortion(1)),
            words("Effect/Synth", 12.0, design.text_secondary).width(Length::FillPortion(2)),
            words("Vendor", 12.0, design.text_secondary).width(Length::FillPortion(3)),
        ];
        let table = column(shown.iter().map(|plugin| {
            let (status, ink) = match &plugin.problem {
                None => ("found".to_owned(), design.text),
                Some(why) => (format!("unreadable: {why}"), design.record),
            };
            let kind = match plugin.kind {
                Some(Kind::Instrument) => "Synth",
                Some(Kind::Effect) => "Effect",
                None => "",
            };
            row![
                words(plugin.name.clone(), 13.0, design.accent).width(Length::FillPortion(4)),
                words(status, 12.0, ink).width(Length::FillPortion(2)),
                mono(plugin.format.words(), design.text).width(Length::FillPortion(1)),
                words(kind, 12.0, design.text).width(Length::FillPortion(2)),
                words(plugin.vendor.clone().unwrap_or_default(), 12.0, design.text)
                    .width(Length::FillPortion(3)),
            ]
            .into()
        }))
        .spacing(2);
        let count = match (&self.plugins, self.finding) {
            (_, true) => "Searching…".to_owned(),
            (None, false) => "Not searched yet".to_owned(),
            (Some(all), false) => format!("{} plug-ins", all.len()),
        };
        let left = column![
            hinted(
                key("Find installed plug-ins", (!self.finding).then_some(Message::Find), false),
                "Find installed plug-ins",
                "searches the lit folders and names each plug-in from its bundle"
            ),
            section("Plug-in search paths", column![folders, add].spacing(8)),
            note("Found on disk and named from each bundle's own description (LV2 Turtle, VST3 moduleinfo; CLAP by its file name). Loading one onto a track is not wired yet: the engine refuses plug-ins for now."),
            hinted(key("Back to File", Some(Message::Tab(Tab::File)), false), "Back", "returns to the File tab"),
        ]
        .spacing(10)
        .width(Length::FillPortion(2));
        let right = column![
            heading,
            scrollable(table).height(Length::Fill),
            row![
                words(count, 12.0, design.text_secondary),
                Space::new().width(Length::Fill),
                words("Find", 12.0, design.text_secondary),
                container(field("name or vendor", &self.filter, Message::Filter))
                    .width(Length::Fixed(160.0)),
            ]
            .spacing(8)
            .align_y(alignment::Vertical::Center),
        ]
        .spacing(6)
        .width(Length::FillPortion(3))
        .height(Length::Fixed(SIZE.height - 140.0));
        row![left, right].spacing(14).into()
    }
}

/// A keymap target in words: `view:channel-rack` is "Channel rack".
fn action_words(target: &str) -> String {
    let name = target.split_once(':').map_or(target, |(_, name)| name);
    let name = name.replace(['-', '.'], " ");
    let mut letters = name.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("xyn-shell-settings-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A window on folders of its own: a USB card and a controller, and an engine status.
    pub(crate) fn fixture(name: &str) -> (Settings, PathBuf) {
        let dir = scratch(name);
        put(
            &dir.join("proc/cards"),
            " 0 [PCH            ]: HDA-Intel - HDA Intel PCH\n 1 [USB            ]: USB-Audio - Scarlett 2i2 USB\n",
        );
        put(
            &dir.join("proc/pcm"),
            "00-00: ALC892 Analog : ALC892 Analog : playback 1 : capture 1\n01-00: USB Audio : USB Audio : playback 1 : capture 1\n",
        );
        put(&dir.join("proc/card1/midi0"), "Scarlett 2i2 USB MIDI 1\n");
        put(&dir.join("dev/midiC1D0"), "");
        put(
            &dir.join("run/audio-status.json"),
            r#"{"engine":"maolan-engine 0.4.29","device":"pipewire","inputDevice":"null","rateHz":48000,"periodFrames":1024,"periods":2,"inputChannels":2,"outputChannels":2,"outputLatencyFrames":2048,"underruns":0,"midiInputs":[],"source":"service"}"#,
        );
        let mut settings = Settings::new(
            Some(dir.join("config")),
            Some(dir.join("run")),
            dir.join("proc"),
            dir.join("dev"),
        );
        settings.managed = true;
        (settings, dir)
    }

    #[test]
    fn apply_saves_what_the_engine_reads_and_restarts_it() {
        let (mut settings, dir) = fixture("apply");
        assert!(matches!(
            settings.update(Message::Open(Tab::Audio)),
            Effect::None
        ));
        assert!(
            settings
                .devices
                .iter()
                .any(|device| device.name == "hw:CARD=USB,DEV=0")
        );
        assert_eq!(
            settings.status.as_ref().unwrap().as_ref().unwrap().rate_hz,
            48_000
        );
        settings.update(Message::Device(Choice {
            value: "hw:CARD=USB,DEV=0".into(),
            words: String::new(),
        }));
        settings.update(Message::Period(Frames {
            frames: 256,
            rate: 48_000,
        }));
        settings.update(Message::Midi(
            dir.join("dev/midiC1D0").display().to_string(),
        ));
        assert!(matches!(
            settings.update(Message::Apply),
            Effect::RestartEngine
        ));
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("config/audio.json")).unwrap()).unwrap();
        assert_eq!(saved["device"], "hw:CARD=USB,DEV=0");
        assert_eq!(saved["periodFrames"], 256);
        assert_eq!(
            saved["midiInputs"][0],
            dir.join("dev/midiC1D0").display().to_string()
        );
        // Nothing left to apply; a change taken back is the saved one again.
        assert_eq!(settings.choice, settings.saved);
        settings.update(Message::Rate(96_000));
        settings.update(Message::Revert);
        assert_eq!(settings.choice.rate_hz, None);
    }

    #[test]
    fn closed_settings_follow_saved_folders_and_keep_the_last_good_list() {
        let (mut settings, dir) = fixture("shared");
        let file = dir.join("config/shell.json");
        let mut poll = |json: &str| {
            put(&file, json);
            settings.read -= REREAD;
            settings.tick();
            settings.browser_folders().to_vec()
        };
        let folders = poll(r#"{"browserFolders":[{"path":"/media/samples","name":"Shared"}]}"#);
        assert_eq!(folders[0].name, "Shared");
        assert_eq!(poll("{"), folders);
        assert!(poll(r#"{"browserFolders":[]}"#).is_empty());
    }

    #[test]
    fn a_failed_save_does_not_lose_the_folder_on_the_next_poll() {
        let (mut settings, dir) = fixture("unsaved");
        put(&dir.join("config"), "not a directory");
        settings.update(Message::BrowserPath(dir.display().to_string()));
        settings.update(Message::AddBrowser);
        std::fs::remove_file(dir.join("config")).unwrap();
        settings.read -= REREAD;
        settings.tick();
        assert_eq!(settings.browser_folders()[0].path, dir);
    }

    #[test]
    fn folders_are_checked_kept_and_switched() {
        let (mut settings, dir) = fixture("folders");
        settings.update(Message::Open(Tab::File));
        settings.update(Message::BrowserPath("relative/path".into()));
        settings.update(Message::AddBrowser);
        assert!(settings.shell.browser_folders.is_empty());
        assert!(
            settings
                .said
                .as_deref()
                .unwrap()
                .contains("not a whole path")
        );
        let samples = dir.join("Samples");
        std::fs::create_dir_all(&samples).unwrap();
        settings.update(Message::BrowserPath(samples.display().to_string()));
        settings.update(Message::AddBrowser);
        assert_eq!(settings.shell.browser_folders[0].name, "Samples");
        // Kept for the next start.
        let again = Settings::new(
            Some(dir.join("config")),
            None,
            dir.join("proc"),
            dir.join("dev"),
        );
        assert_eq!(again.shell.browser_folders.len(), 1);
        // A plug-in folder added, switched off, then removed.
        settings.update(Message::PluginFormat(Format::Vst3));
        settings.update(Message::PluginPath(samples.display().to_string()));
        settings.update(Message::AddPlugin);
        let at = settings
            .plugin_folders()
            .iter()
            .position(|folder| folder.added)
            .unwrap();
        settings.update(Message::PluginOn(at));
        assert!(!settings.plugin_folders()[at].on);
        settings.update(Message::RemovePlugin(at));
        assert!(settings.plugin_folders().iter().all(|folder| !folder.added));
        // A system folder switched off stays off.
        settings.update(Message::PluginOn(0));
        let again = Settings::new(
            Some(dir.join("config")),
            None,
            dir.join("proc"),
            dir.join("dev"),
        );
        let mut again = again;
        again.read();
        assert!(!again.plugin_folders()[0].on);
    }

    #[test]
    fn refresh_keeps_a_change_not_applied_and_apply_is_off_away_from_the_service() {
        let (mut settings, dir) = fixture("draft");
        settings.update(Message::Open(Tab::Audio));
        settings.update(Message::Period(Frames {
            frames: 256,
            rate: 48_000,
        }));
        settings.update(Message::Refresh);
        assert_eq!(
            settings.choice.period_frames,
            Some(256),
            "Refresh kept the change"
        );
        settings.managed = false;
        assert!(matches!(settings.update(Message::Apply), Effect::None));
        assert!(
            !dir.join("config/audio.json").exists(),
            "nothing saved for a service the window is not on"
        );
    }

    #[test]
    fn a_chosen_midi_input_that_is_unplugged_can_still_be_switched_off() {
        let (mut settings, _dir) = fixture("unplugged");
        settings.update(Message::Open(Tab::Midi));
        settings.update(Message::Midi("/dev/snd/midiC7D0".into()));
        let size = SIZE;
        let mut ui = iced_test::simulator(
            iced::widget::container(settings.window())
                .width(size.width)
                .height(size.height),
        );
        ui.click("/dev/snd/midiC7D0 (not found now)")
            .expect("the unplugged input is listed");
        assert!(
            ui.into_messages().any(
                |message| message == Outer::Settings(Message::Midi("/dev/snd/midiC7D0".into()))
            )
        );
    }

    #[test]
    fn keymap_targets_read_as_words() {
        assert_eq!(action_words("view:channel-rack"), "Channel rack");
        assert_eq!(action_words("route:project.undo"), "Project undo");
        assert_eq!(action_words("view:settings"), "Settings");
    }
}
