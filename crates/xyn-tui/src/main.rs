mod keys;

use keys::Keys;
use std::{
    env,
    io::{self, IsTerminal, Stdout, Write},
    path::PathBuf,
    process::ExitCode,
};

use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute, queue,
    style::Print,
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use serde_json::Value;
use unicode_width::UnicodeWidthChar;
use xyn_cli::{Result, SocketClient, socket_path};
use xyn_tui::{Action, Edit, Editor, Effect, EventFeed, Mixer, Panel, Track, TransportBar};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xyn-tui: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let first = args.next();
    let socket = match first.as_deref().and_then(|arg| arg.to_str()) {
        None if first.is_none() => None,
        Some("--socket") => Some(PathBuf::from(args.next().ok_or("expected --socket PATH")?)),
        Some("--help" | "-h") if args.next().is_none() => {
            println!("Usage: xyn-tui [--socket PATH]");
            return Ok(());
        }
        _ => return Err("usage: xyn-tui [--socket PATH]".into()),
    };
    if args.next().is_some() {
        return Err("usage: xyn-tui [--socket PATH]".into());
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("xyn-tui needs a terminal".into());
    }
    let client = SocketClient::new(socket_path(socket)?);
    let keys = Keys::load()?;
    let mut terminal = Terminal::enter()?;
    let mut feed = EventFeed::connect(&client)?;
    let mut mixer = Mixer::connect(client)?;
    let mut ui = Ui {
        keys,
        help: false,
        help_offset: 0,
        editor: Editor::default(),
        transport: mixer.take_transport_snapshot(),
        route_result: None,
    };
    // Initialize the resize event source before the first visible frame.
    event::poll(std::time::Duration::ZERO)?;
    let mut insert_page = 0;
    let mut prompt: Option<Prompt> = None;
    let mut status = String::new();
    let mut dirty = true;
    loop {
        dirty |= feed.update(&mut mixer, &mut ui.transport)?;
        if let Some(notice) = mixer.take_recording_notice() {
            status = notice;
        }
        // The insert list is redrawn from live state, so a removal prompt
        // whose numbering no longer matches the screen closes instead of
        // mapping a number the user read on screen to a different effect.
        if prompt
            .as_ref()
            .is_some_and(|prompt| !prompt.shows(mixer.selected_track()))
        {
            prompt = None;
            status = "The effects changed while you were choosing; press remove again".into();
            dirty = true;
        }
        if dirty {
            ui.editor.reconcile(&mixer.patterns);
            draw(
                &mut terminal.0,
                &mixer,
                &mut insert_page,
                prompt.as_ref(),
                &status,
                &ui,
            )?;
            dirty = false;
        }
        if !event::poll(std::time::Duration::from_millis(50))? {
            continue;
        }
        dirty = true;
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Ok(());
        }
        if let Some(result) = &mut ui.route_result {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => ui.route_result = None,
                KeyCode::Up => result.line = result.line.saturating_sub(1),
                KeyCode::Down => result.line = (result.line + 1).min(result.last_line),
                KeyCode::Left => result.column = result.column.saturating_sub(8),
                KeyCode::Right => result.column = (result.column + 8).min(result.last_column),
                _ => {}
            }
            continue;
        }
        let action = if let Some(input) = &mut prompt {
            match key.code {
                KeyCode::Esc => {
                    prompt = None;
                    None
                }
                KeyCode::Enter => {
                    let input = prompt.take().expect("active prompt");
                    match input.submit() {
                        Ok(Submission::Edit(action)) => Some(action),
                        Ok(Submission::Route(name, args)) => {
                            match mixer.call_route(&name, args) {
                                Ok(result) => {
                                    ui.route_result = Some(RouteResult::new(name, result)?)
                                }
                                Err(error) => status = error.to_string(),
                            }
                            None
                        }
                        Err(error) => {
                            status = error.into();
                            None
                        }
                    }
                }
                KeyCode::Backspace => {
                    input.text.pop();
                    None
                }
                KeyCode::Char(ch) if !ch.is_control() && input.accepts(ch) => {
                    input.text.push(ch);
                    None
                }
                _ => None,
            }
        } else {
            if key.code == KeyCode::Esc {
                if ui.help {
                    ui.help = false;
                    continue;
                }
                return Ok(());
            }
            if key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
            {
                continue;
            }
            let action_id = ui.keys.action(key.code);
            if action_id == Some("help") {
                ui.help = !ui.help;
                continue;
            }
            if ui.help && action_id != Some("quit") {
                match action_id {
                    Some("select.up") => ui.help_offset = ui.help_offset.saturating_sub(1),
                    Some("select.down") => {
                        ui.help_offset =
                            (ui.help_offset + 1).min(xyn_protocol::TERMINAL_ACTIONS.len() - 1)
                    }
                    _ => {}
                }
                continue;
            }
            if action_id == Some("panel") {
                ui.editor.cycle();
                status.clear();
                continue;
            }
            if ui.editor.panel != Panel::Mixer && action_id == Some("route.call") {
                continue;
            }
            if ui.editor.panel != Panel::Mixer
                && let Some(result) = editor_input(&mut ui.editor, &mut mixer, action_id)
            {
                status = result
                    .err()
                    .map_or_else(String::new, |error| error.to_string());
                continue;
            }
            match action_id {
                Some("quit") => return Ok(()),
                Some("select.up") => {
                    mixer.select(-1);
                    insert_page = 0;
                    None
                }
                Some("select.down") => {
                    mixer.select(1);
                    insert_page = 0;
                    None
                }
                Some("inserts.next") => {
                    insert_page += 1;
                    None
                }
                Some("inserts.previous") => {
                    insert_page = insert_page.saturating_sub(1);
                    None
                }
                Some("gain.up") => Some(Action::Gain(1.0)),
                Some("gain.down") => Some(Action::Gain(-1.0)),
                Some("mute") => Some(Action::ToggleMute),
                Some("mixer.solo") => Some(Action::ToggleSolo),
                Some("mixer.pan.left") => Some(Action::Pan(-0.1)),
                Some("mixer.pan.right") => Some(Action::Pan(0.1)),
                Some("mixer.phase") => Some(Action::TogglePhase),
                Some("mixer.swap") => Some(Action::ToggleSwap),
                Some("mixer.separation.down") => Some(Action::Separation(-0.1)),
                Some("mixer.separation.up") => Some(Action::Separation(0.1)),
                Some("mixer.fx") => Some(Action::ToggleFx),
                Some("arm") => Some(Action::ToggleArm),
                Some("project.undo") => Some(Action::Undo),
                Some("project.redo") => Some(Action::Redo),
                Some("track.reorder.up") => Some(Action::ReorderTrack(-1)),
                Some("track.reorder.down") => Some(Action::ReorderTrack(1)),
                Some(
                    id @ ("insert" | "remove" | "track.create" | "track.setInput" | "route.call"),
                ) => {
                    let kind = match id {
                        "insert" => PromptKind::Insert,
                        "remove" => PromptKind::Remove,
                        "track.create" => PromptKind::CreateTrack,
                        "route.call" => PromptKind::CallRoute,
                        _ => PromptKind::SetTrackInput,
                    };
                    let target = mixer
                        .selected_track()
                        .map(|(id, track)| (id.clone(), track.effect_ids().to_vec()));
                    prompt = Some(Prompt {
                        kind,
                        text: String::new(),
                        target,
                    });
                    None
                }
                Some("refresh") => {
                    status = mixer
                        .refresh()
                        .err()
                        .map_or_else(String::new, |error| error.to_string());
                    None
                }
                _ => None,
            }
        };
        if let Some(action) = action {
            status = mixer
                .apply(action)
                .err()
                .map_or_else(String::new, |error| error.to_string());
        }
    }
}

struct Ui {
    keys: Keys,
    help: bool,
    help_offset: usize,
    editor: Editor,
    transport: TransportBar,
    route_result: Option<RouteResult>,
}

struct RouteResult {
    name: String,
    body: String,
    line: usize,
    column: usize,
    last_line: usize,
    last_column: usize,
}

impl RouteResult {
    /// O(result bytes) to prepare the view and its scroll bounds.
    fn new(name: String, result: Option<Value>) -> Result<Self> {
        let body = match result {
            Some(result) => serde_json::to_string_pretty(&result)?,
            None => "Applied".into(),
        };
        let last_line = body.lines().count().saturating_sub(1);
        let last_column = body
            .lines()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0);
        Ok(Self {
            name,
            body,
            line: 0,
            column: 0,
            last_line,
            last_column,
        })
    }
}

fn editor_input(editor: &mut Editor, mixer: &mut Mixer, id: Option<&str>) -> Option<Result<()>> {
    let edit = match (editor.panel, id?) {
        (_, "pattern.previous") => {
            editor.select_pattern(&mixer.patterns, -1);
            return Some(Ok(()));
        }
        (_, "pattern.next") => {
            editor.select_pattern(&mixer.patterns, 1);
            return Some(Ok(()));
        }
        (Panel::Steps, "editor.left") | (Panel::Notes, "select.up") => {
            editor.select_item(&mixer.patterns, -1);
            return Some(Ok(()));
        }
        (Panel::Steps, "editor.right") | (Panel::Notes, "select.down") => {
            editor.select_item(&mixer.patterns, 1);
            return Some(Ok(()));
        }
        (Panel::Steps, "step.toggle") => Edit::ToggleStep,
        (Panel::Steps, "step.velocity.down") => Edit::StepVelocity(-1),
        (Panel::Steps, "step.velocity.up") => Edit::StepVelocity(1),
        (Panel::Steps, "step.length.down") => Edit::StepLength(-1),
        (Panel::Steps, "step.length.up") => Edit::StepLength(1),
        (Panel::Notes, "editor.left") => Edit::MoveNote(-1),
        (Panel::Notes, "editor.right") => Edit::MoveNote(1),
        (Panel::Notes, "note.shorten") => Edit::ResizeNote(-1),
        (Panel::Notes, "note.lengthen") => Edit::ResizeNote(1),
        (Panel::Notes, "note.lower") => Edit::Transpose(-1),
        (Panel::Notes, "note.raise") => Edit::Transpose(1),
        (Panel::Notes, "note.quantize") => Edit::Quantize,
        (_, "quit" | "project.undo" | "project.redo" | "refresh") => return None,
        _ => return Some(Ok(())),
    };
    Some(editor.apply(mixer, edit))
}

struct Prompt {
    kind: PromptKind,
    text: String,
    /// Track ID and effect chain shown when a removal prompt opened.
    target: Option<(String, Vec<String>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PromptKind {
    Insert,
    Remove,
    CreateTrack,
    SetTrackInput,
    CallRoute,
}

enum Submission {
    Edit(Action),
    Route(String, Value),
}

impl Prompt {
    /// Keep a removal bound to its captured track and effect chain.
    fn shows(&self, current: Option<(&String, &Track)>) -> bool {
        if self.kind != PromptKind::Remove {
            return true;
        }
        match (&self.target, current) {
            (Some((id, chain)), Some((current, track))) => {
                id == current && chain.as_slice() == track.effect_ids()
            }
            (None, None) => true,
            _ => false,
        }
    }

    fn label(&self) -> &str {
        match self.kind {
            PromptKind::Insert => "Plugin descriptor ID",
            PromptKind::Remove => "Effect slot",
            PromptKind::CreateTrack => "Track JSON (name, kind, colour, displayOrder)",
            PromptKind::SetTrackInput => "Hardware channels (left right or null)",
            PromptKind::CallRoute => "Native route and optional JSON object",
        }
    }

    fn accepts(&self, ch: char) -> bool {
        match self.kind {
            PromptKind::CallRoute => {
                self.text.len() + ch.len_utf8() <= xyn_protocol::MAX_MESSAGE_BYTES
            }
            PromptKind::CreateTrack => self.text.chars().count() < 512,
            _ => self.text.chars().count() < 128,
        }
    }

    fn submit(self) -> std::result::Result<Submission, &'static str> {
        let text = self.text.trim();
        match self.kind {
            PromptKind::CallRoute => {
                let (name, json) = text.split_once(char::is_whitespace).unwrap_or((text, "{}"));
                if xyn_protocol::required_capability(name).is_none() {
                    return Err("enter a native route from xyn --help");
                }
                xyn_protocol::check_json_limits(json.as_bytes())
                    .map_err(|_| "route arguments exceed the JSON limits")?;
                let args: Value = serde_json::from_str(json)
                    .map_err(|_| "enter a JSON object after the route")?;
                if !args.is_object() {
                    return Err("enter a JSON object after the route");
                }
                return Ok(Submission::Route(name.into(), args));
            }
            PromptKind::Insert if !text.is_empty() => Ok(Action::Insert(text.into())),
            PromptKind::Insert => Err("enter a plugin descriptor ID"),
            PromptKind::Remove => {
                let slot = text.parse().map_err(|_| "enter an effect slot number")?;
                let (track, chain) = self.target.as_ref().ok_or("select a track first")?;
                xyn_tui::removal(track, chain, slot).map_err(|_| "effect slot is out of range")
            }
            PromptKind::CreateTrack => {
                let args =
                    serde_json::from_str(text).map_err(|_| "enter a track creation JSON object")?;
                Ok(Action::CreateTrack(args))
            }
            PromptKind::SetTrackInput => {
                let (track_id, _) = self.target.ok_or("select an audio track first")?;
                let input = if text == "null" {
                    None
                } else {
                    let channels = text.split_whitespace().collect::<Vec<_>>();
                    let [left, right] = channels.as_slice() else {
                        return Err("enter two hardware channel indices or null");
                    };
                    let parse = |channel: &str| {
                        channel
                            .parse::<u16>()
                            .map_err(|_| "hardware channel must be between 0 and 65535")
                    };
                    Some(xyn_protocol::TrackInput::Hardware {
                        channels: [parse(left)?, parse(right)?],
                    })
                };
                Ok(Action::SetTrackInput { track_id, input })
            }
        }
        .map(Submission::Edit)
    }
}

struct Terminal(Stdout);

impl Terminal {
    fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let mut terminal = Self(io::stdout());
        execute!(terminal.0, EnterAlternateScreen, Hide)?;
        Ok(terminal)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = execute!(self.0, Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

fn draw(
    out: &mut Stdout,
    mixer: &Mixer,
    page: &mut usize,
    prompt: Option<&Prompt>,
    status: &str,
    ui: &Ui,
) -> io::Result<()> {
    let (width, height) = terminal::size()?;
    queue!(out, Clear(ClearType::All))?;
    if width == 0 || height == 0 {
        return out.flush();
    }
    if let Some(result) = &ui.route_result {
        row(out, width, 0, &result.name)?;
        for (y, line) in (1..height.saturating_sub(1)).zip(result.body.lines().skip(result.line)) {
            let line = line.chars().skip(result.column).collect::<String>();
            row(out, width, y, &line)?;
        }
        if height > 1 {
            row(out, width, height - 1, "Arrow keys scroll · Esc closes")?;
        }
        return out.flush();
    }
    let keys = &ui.keys;
    if ui.help {
        row(out, width, 0, "Keyboard help · Esc to close")?;
        for (line, action) in
            (1..height).zip(xyn_protocol::TERMINAL_ACTIONS.iter().skip(ui.help_offset))
        {
            row(
                out,
                width,
                line,
                &format!("{} · {}", keys.label(action.id), action.help),
            )?;
        }
        return out.flush();
    }
    if ui.editor.panel != Panel::Mixer {
        return draw_editor(out, (width, height), mixer, ui, status);
    }
    row(out, width, 0, "Xyn Mixer · Gain / Mute / Arm")?;
    if height > 1 {
        row(out, width, 1, &ui.transport.label())?;
    }
    if height > 2 {
        row(out, width, 2, &mixer.engine_label())?;
    }
    let mut y = 3;
    let available = height.saturating_sub(7);
    let track_rows = if available > 2 {
        available / 2
    } else {
        available
    };
    let start = mixer
        .selected
        .saturating_sub(usize::from(track_rows.saturating_sub(1)));
    for (index, (id, track)) in mixer
        .ordered_tracks()
        .enumerate()
        .skip(start)
        .take(usize::from(track_rows))
    {
        let marker = if index == mixer.selected { ">" } else { " " };
        let display = match mixer.meter_peaks.get(id) {
            Some(peak) if width >= 56 => {
                let peak = peak_label(*peak);
                let remaining =
                    width - unicode_width::UnicodeWidthStr::width(peak.as_str()) as u16 - 2;
                format!("{}  {peak}", track_row(track, marker, remaining))
            }
            _ => track_row(track, marker, width),
        };
        row(out, width, y, &display)?;
        y += 1;
    }
    if available > track_rows
        && let Some((_, track)) = mixer.selected_track()
    {
        let capacity = usize::from(available - track_rows - 1);
        let last = last_insert_page(track, capacity);
        *page = (*page).min(last);
        row(
            out,
            width,
            y,
            &format!(
                "Inserts {}/{} · {} · {}",
                *page + 1,
                last + 1,
                keys.label("inserts.previous"),
                keys.label("inserts.next")
            ),
        )?;
        y += 1;
        for (slot, effect) in insert_rows(track, *page, capacity) {
            let state = if track.fx_off {
                "held"
            } else if effect.bypass {
                "bypassed"
            } else {
                "active"
            };
            row(
                out,
                width,
                y,
                &format!(
                    "{slot}  {}  {state}",
                    effect.display_name.as_deref().unwrap_or(&effect.plugin_id)
                ),
            )?;
            y += 1;
        }
    } else {
        *page = 0;
    }
    if height >= 7
        && let Some((id, track)) = mixer.selected_track()
    {
        let on = |value| if value { "on" } else { "off" };
        row(
            out,
            width,
            height - 4,
            &format!(
                "Solo {} · Pan {:+.1} · Phase {} · Swap {}",
                on(track.solo),
                track.pan,
                on(track.phase_invert),
                on(track.swap_lr)
            ),
        )?;
        let peak = mixer
            .meter_peaks
            .get(id)
            .map_or_else(|| "—".into(), |peak| peak_label(*peak));
        let input = match track.input {
            Some(xyn_protocol::TrackInput::Hardware {
                channels: [left, right],
            }) => format!("{left}/{right}"),
            None => "—".into(),
        };
        row(
            out,
            width,
            height - 3,
            &format!(
                "Separation {:+.1} · FX {} · Peak {peak} · Input {input}",
                track.stereo_separation,
                on(!track.fx_off)
            ),
        )?;
    }
    if height >= 3 {
        row(
            out,
            width,
            height - 2,
            &[
                "select.up",
                "select.down",
                "gain.up",
                "gain.down",
                "mute",
                "arm",
                "insert",
                "remove",
            ]
            .map(|id| keys.label(id))
            .join("   "),
        )?;
    }
    if height >= 2 {
        let footer = match prompt {
            Some(input) => format!(
                "{}: {} · Enter apply / Esc cancel",
                input.label(),
                input.text
            ),
            None if !status.is_empty() => status.into(),
            None => [
                "panel",
                "route.call",
                "project.undo",
                "project.redo",
                "refresh",
                "help",
                "quit",
            ]
            .map(|id| keys.label(id))
            .join("   "),
        };
        row(out, width, height - 1, &footer)?;
    }
    out.flush()
}

fn draw_editor(
    out: &mut Stdout,
    (width, height): (u16, u16),
    mixer: &Mixer,
    ui: &Ui,
    status: &str,
) -> io::Result<()> {
    let steps = ui.editor.panel == Panel::Steps;
    let title = if steps { "Step grid" } else { "Notes" };
    let pattern = ui.editor.pattern(&mixer.patterns);
    let name = pattern.map_or("No pattern", |pattern| pattern.name.as_str());
    row(out, width, 0, &format!("{title} · {name}"))?;
    if height > 1 {
        row(out, width, 1, &ui.transport.label())?;
    }
    let visible = usize::from(height.saturating_sub(5));
    if let Some(pattern) = pattern {
        if steps {
            let columns = (usize::from(width) / 6).max(1);
            let selected = ui.editor.step_index();
            let start = (selected / columns)
                .saturating_add(1)
                .saturating_sub(visible)
                * columns;
            for (y, (line, items)) in (2..).zip(
                pattern
                    .steps
                    .chunks(columns)
                    .enumerate()
                    .skip(start / columns)
                    .take(visible),
            ) {
                let text = items
                    .iter()
                    .enumerate()
                    .map(|(i, velocity)| {
                        let marker = if line * columns + i == selected {
                            '>'
                        } else {
                            ' '
                        };
                        format!("{marker}{velocity:03} ")
                    })
                    .collect::<String>();
                row(out, width, y, &text)?;
            }
        } else {
            let selected = ui.editor.note_index(pattern);
            let start = selected
                .unwrap_or(0)
                .saturating_add(1)
                .saturating_sub(visible);
            for (y, (i, note)) in
                (2..).zip(pattern.notes.iter().enumerate().skip(start).take(visible))
            {
                let marker = if selected == Some(i) { '>' } else { ' ' };
                row(
                    out,
                    width,
                    y,
                    &format!(
                        "{marker} Tick {:5}  Length {:5}  Pitch {:3}  Velocity {:3}",
                        note.start_tick, note.length_ticks, note.pitch, note.velocity
                    ),
                )?;
            }
        }
    }
    let hints = |ids: &[&str]| {
        ids.iter()
            .map(|id| ui.keys.label(id))
            .collect::<Vec<_>>()
            .join("   ")
    };
    if height >= 5 {
        let actions: &[&str] = if steps {
            &[
                "editor.left",
                "editor.right",
                "step.toggle",
                "step.velocity.down",
                "step.velocity.up",
            ]
        } else {
            &[
                "select.up",
                "select.down",
                "editor.left",
                "editor.right",
                "note.quantize",
            ]
        };
        row(out, width, height - 3, &hints(actions))?;
        let actions: &[&str] = if steps {
            &["step.length.down", "step.length.up"]
        } else {
            &["note.shorten", "note.lengthen", "note.lower", "note.raise"]
        };
        row(out, width, height - 2, &hints(actions))?;
        let footer = if status.is_empty() {
            hints(&["pattern.previous", "pattern.next", "panel", "help"])
        } else {
            status.to_owned()
        };
        row(out, width, height - 1, &footer)?;
    }
    out.flush()
}

fn peak_label(peak: f64) -> String {
    if peak <= 0.0 {
        "−∞ dBFS".into()
    } else {
        format!("{:+.1} dBFS", 20.0 * peak.log10())
    }
}

fn track_row(track: &Track, marker: &str, width: u16) -> String {
    let mute = if track.muted { "muted" } else { "live" };
    let arm = if track.armed {
        "armed"
    } else if matches!(track.kind.as_str(), "master" | "bus") {
        "—"
    } else {
        "disarmed"
    };
    let mut state = format!("{:+.1} dB  {mute}  {arm}", track.gain_db);
    if width >= 54 {
        use std::fmt::Write as _;
        let colour = track.colour.as_deref().unwrap_or("—");
        let _ = write!(state, "  Order {}  Colour {colour}", track.display_order);
    }
    let width = usize::from(width);
    let state_width = state
        .chars()
        .filter_map(UnicodeWidthChar::width)
        .sum::<usize>();
    if width < state_width + 4 {
        return clip_cells(&format!("{marker} {}  {state}", track.name), width);
    }
    let name = clip_cells(&track.name, width - state_width - 4);
    format!("{marker} {name}  {state}")
}

/// O(inserts) over the bounded selected track.
fn last_insert_page(track: &Track, capacity: usize) -> usize {
    track.effects().count().saturating_sub(1) / capacity.max(1)
}

fn insert_rows(
    track: &Track,
    page: usize,
    height: usize,
) -> impl Iterator<Item = (usize, &Effect)> {
    track
        .effects()
        .enumerate()
        .skip(page * height)
        .take(height)
        .map(|(index, effect)| (index + 1, effect))
}

fn clip_cells(text: &str, width: usize) -> String {
    let mut columns = 0;
    text.chars()
        .filter(|ch| !ch.is_control())
        .take_while(|ch| {
            columns += ch.width().unwrap_or_default();
            columns <= width
        })
        .collect()
}

/// Clip by terminal cell width and discard control characters from server data.
fn row(out: &mut Stdout, width: u16, y: u16, text: &str) -> io::Result<()> {
    let text = clip_cells(text, usize::from(width));
    queue!(out, MoveTo(0, y), Print(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn native_route_prompt_accepts_default_and_explicit_arguments() {
        let submit = |text: &str| {
            Prompt {
                kind: PromptKind::CallRoute,
                text: text.into(),
                target: None,
            }
            .submit()
        };
        assert!(
            matches!(submit("service.paths"), Ok(Submission::Route(name, args))
            if name == "service.paths" && args == json!({}))
        );
        assert!(matches!(submit(r#"plugin.scan {"candidateId":"fixture"}"#),
            Ok(Submission::Route(name, args))
            if name == "plugin.scan" && args == json!({"candidateId":"fixture"})));
        assert!(submit("service.paths []").is_err());
    }

    fn track(name: &str) -> Track {
        chained(name, (1..=12).map(|slot| slot.to_string()).collect())
    }

    fn chained(name: &str, chain: Vec<String>) -> Track {
        let effects: serde_json::Map<_, _> = (1..=12)
            .map(|slot| {
                (
                    slot.to_string(),
                    json!({"pluginId":format!("effect-{slot}"),"bypass":false}),
                )
            })
            .collect();
        serde_json::from_value(json!({
            "name":name,"kind":"audio","gainDb":-4.0,"armed":true,"muted":true,
            "effects":effects,"effectChain":chain
        }))
        .unwrap()
    }

    #[test]
    fn insert_page_exposes_the_absolute_slot_for_removal() {
        let track = track("Track");
        let (slot, effect) = insert_rows(&track, 1, 9).last().unwrap();
        assert_eq!(effect.plugin_id, "effect-12");
        let prompt = Prompt {
            kind: PromptKind::Remove,
            text: slot.to_string(),
            target: Some(("track".into(), track.effect_ids().to_vec())),
        };
        assert!(matches!(
            prompt.submit().unwrap(),
            Submission::Edit(Action::Remove { instance_id, .. }) if instance_id == "12"
        ));
    }

    #[test]
    fn a_removal_prompt_closes_when_the_effect_order_on_screen_changes() {
        let id = "track".to_string();
        let before = track("Track");
        let prompt = Prompt {
            kind: PromptKind::Remove,
            text: "1".into(),
            target: Some((id.clone(), before.effect_ids().to_vec())),
        };
        assert!(prompt.shows(Some((&id, &before))));
        let mut chain = before.effect_ids().to_vec();
        chain.swap(0, 1);
        let reordered = chained("Track", chain);
        assert!(!prompt.shows(Some((&id, &reordered))));
        assert!(!prompt.shows(Some((&"other".to_string(), &before))));
        assert!(!prompt.shows(None));
        let insert = Prompt {
            kind: PromptKind::Insert,
            text: String::new(),
            target: None,
        };
        assert!(insert.shows(Some((&id, &reordered))));
    }

    #[test]
    fn narrow_track_rows_keep_selection_and_name() {
        let mut kick = track("Kick");
        kick.gain_db = 0.0;
        kick.muted = false;
        kick.armed = false;
        let mut snare = track("Snare");
        snare.gain_db = 0.0;
        snare.muted = false;
        snare.armed = false;
        let selected = track_row(&kick, ">", 12);
        let other = track_row(&snare, " ", 12);
        assert!(selected.starts_with("> Kick"));
        assert!(other.starts_with("  Snare"));
        assert_ne!(selected, other);
        assert!(selected.width() <= 12 && other.width() <= 12);
        assert_eq!(track_row(&kick, ">", 1), ">");
    }

    #[test]
    fn track_status_fits_with_long_ascii_and_wide_names() {
        for name in ["Long name".repeat(14), "界".repeat(128)] {
            let line = track_row(&track(&name), ">", 34);
            assert!(line.ends_with("-4.0 dB  muted  armed"), "{line:?}");
            assert!(line.width() <= 34);
            assert!(line.starts_with("> "));
        }
    }
}
