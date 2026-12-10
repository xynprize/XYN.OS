use std::collections::BTreeSet;

use rustyline::{
    Context, Editor, Helper,
    completion::{Completer, Pair},
    error::ReadlineError,
    highlight::Highlighter,
    hint::Hinter,
    history::MemHistory,
    validate::Validator,
};
use xyn_protocol::Response;
use xyn_script::{TokenKind, lex};

use crate::{Client, Result, print_script};

const COMMANDS: &[&str] = &[
    ":get", ":latency", ":preview", ":undo", ":redo", ":quit", ":call", ":help",
];
const UNITS: &[&str] = &[
    "db", "hz", "khz", "ms", "s", "st", "%", ":", "bars", "beats", "samples",
];

pub(super) fn run(client: &Client) -> Result<()> {
    let mut editor = Editor::<Completions, MemHistory>::new()?;
    editor.set_helper(Some(Completions::new(client)));
    loop {
        // Refresh before reading, while the terminal is in its normal mode.
        if let Some(completions) = editor.helper_mut() {
            completions.update_tracks(client.project_snapshot().ok().as_ref());
        }
        let line = match editor.readline("xyn> ") {
            Ok(line) => line,
            Err(ReadlineError::Interrupted | ReadlineError::Eof) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let command = line.trim();
        if command == ":quit" {
            return Ok(());
        }
        if command.is_empty() {
            continue;
        }
        editor.add_history_entry(&line)?;
        if let Some(script) = command.strip_prefix(":preview ") {
            if let Err(error) = print_script(client, script, "<preview>", true) {
                eprintln!("xyn: {error}");
            }
            continue;
        }
        if command == ":preview" {
            eprintln!("xyn: usage: :preview <script>");
            continue;
        }
        if command == ":latency" {
            match client.query("mixer.latency").and_then(|response| {
                format_latency(response.result.as_ref().ok_or("missing mixer latency")?)
            }) {
                Ok(text) => print!("{text}"),
                Err(error) => eprintln!("xyn: {error}"),
            }
            continue;
        }
        if command == ":help" {
            print!("{}", crate::action_help());
            continue;
        }
        if let Some(call) = command.strip_prefix(":call ") {
            let result = call
                .split_once(char::is_whitespace)
                .ok_or_else(|| "usage: :call ROUTE JSON".into())
                .and_then(|(route, args)| crate::call_action(client, route, args));
            match result {
                Ok(response) => client.print_response(&response)?,
                Err(error) => eprintln!("xyn: {error}"),
            }
            continue;
        }
        let result = match command {
            ":get" => client.query("project.get"),
            ":undo" => client.query("project.undo"),
            ":redo" => client.query("project.redo"),
            _ => client.script(&line, "<repl>"),
        };
        match result {
            Ok(response) => client.print_response(&response)?,
            Err(error) => eprintln!("xyn: {error}"),
        }
    }
}

/// O(tracks + graph edges) to present the mixer report in sample units.
fn format_latency(value: &serde_json::Value) -> Result<String> {
    use std::fmt::Write;
    let tracks = value["tracks"]
        .as_object()
        .ok_or("invalid latency report")?;
    let samples = |count: &serde_json::Value| count.as_u64().map_or("-".into(), |n| n.to_string());
    let mut text = String::from(
        "Latency and compensation (samples)\nTrack  Path  Output  Input delay  Master delay  Bus delay\n",
    );
    for (track, data) in tracks {
        writeln!(
            text,
            "{}  {}  {}  {}  {}  {}",
            track,
            samples(&data["pathLatencySamples"]),
            samples(&data["outputLatencySamples"]),
            samples(&data["inputDelaySamples"]),
            samples(&data["masterDelaySamples"]),
            samples(&data["mainOutputDelaySamples"])
        )?;
    }
    for (label, field) in [("Route", "routeDelaySamples"), ("Send", "sendDelaySamples")] {
        let edges = value[field]
            .as_object()
            .ok_or("invalid edge latency report")?;
        for (edge, delay) in edges {
            writeln!(text, "{label} {edge}  {}", samples(delay))?;
        }
    }
    Ok(text)
}

struct Completions {
    bindings: BTreeSet<String>,
    tracks: BTreeSet<String>,
    buses: BTreeSet<String>,
}

impl Completions {
    fn new(client: &Client) -> Self {
        let mut bindings = BTreeSet::new();
        bindings.extend(
            [
                "bus",
                "send",
                "sample",
                "clip",
                "automate",
                "clearAutomation",
            ]
            .map(str::to_owned),
        );
        bindings.extend(COMMANDS.iter().map(|word| (*word).into()));
        for (alias, plugin) in &client.bindings.plugins {
            if is_identifier(alias) {
                bindings.insert(alias.clone());
            }
            if !plugin.plugin_id.chars().any(char::is_control) {
                bindings.insert(quoted(&plugin.plugin_id));
            }
            if let Some(manifest) = &plugin.manifest {
                bindings.extend(
                    manifest
                        .parameters
                        .keys()
                        .filter(|id| is_identifier(id))
                        .cloned(),
                );
            }
        }
        Self {
            bindings,
            tracks: BTreeSet::new(),
            buses: BTreeSet::new(),
        }
    }

    /// Rebuild suggestions in O(snapshot size + number of candidates log candidates).
    fn update_tracks(&mut self, response: Option<&Response>) {
        self.tracks.clear();
        self.buses.clear();
        let Some(tracks) = response
            .and_then(|reply| reply.result.as_ref())
            .and_then(|result| result.get("tracks"))
            .and_then(serde_json::Value::as_object)
        else {
            return;
        };
        for track in tracks.values() {
            if track["kind"] == "master" {
                self.tracks.insert("master".into());
            } else if let Some(name) = track["name"].as_str() {
                self.tracks.insert(quoted(name));
                if track["kind"] == "bus" {
                    self.buses.insert(quoted(name));
                }
            }
        }
    }
}

impl Completer for Completions {
    type Candidate = Pair;

    /// O(line prefix + candidate bytes). Completion reads cached metadata only.
    fn complete(
        &self,
        line: &str,
        pos: usize,
        _: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        let input = &line[..pos];
        if let Some(part) = input
            .strip_prefix(":call ")
            .filter(|part| !part.contains(char::is_whitespace))
        {
            let candidates = xyn_protocol::ROUTES
                .iter()
                // A subscription streams until interrupted, so it runs from
                // `xyn call`, not the REPL.
                .filter(|id| {
                    id.starts_with(part)
                        && **id != "events.subscribe"
                        && xyn_protocol::action(id).is_some()
                })
                .map(|id| Pair {
                    display: (*id).into(),
                    replacement: (*id).into(),
                })
                .collect();
            return Ok((6, candidates));
        }
        let (start, inside_quote) = completion_start(input);
        let prefix = &input[start..];
        let unit_start = start + prefix.bytes().take_while(u8::is_ascii_digit).count();
        let leading = input[..start].trim_end();
        let send_target =
            leading.ends_with(".send(") || leading.split_whitespace().next_back() == Some("send");
        let (start, candidates) = if send_target {
            (start, self.buses.clone())
        } else if unit_start > start && !inside_quote {
            (
                unit_start,
                UNITS.iter().map(|unit| (*unit).to_owned()).collect(),
            )
        } else {
            let candidates: BTreeSet<_> = self.bindings.union(&self.tracks).cloned().collect();
            (start, candidates)
        };
        let matching = candidates.iter().filter(|candidate| {
            let searchable = if inside_quote {
                candidate.as_str()
            } else {
                candidate.trim_start_matches('"')
            };
            searchable.starts_with(&input[start..])
        });
        let mut pairs = Vec::new();
        for candidate in matching {
            if inside_quote && !candidate.starts_with('"') {
                continue;
            }
            pairs.push(Pair {
                display: candidate.clone(),
                replacement: candidate.clone(),
            });
        }
        Ok((start, pairs))
    }
}

impl Helper for Completions {}
impl Hinter for Completions {
    type Hint = String;
}
impl Highlighter for Completions {}
impl Validator for Completions {}

/// Find the current word or open string in O(input bytes).
fn completion_start(input: &str) -> (usize, bool) {
    let mut start = 0;
    let mut inside_quote = false;
    let mut escaped = false;
    for (index, ch) in input.char_indices() {
        if inside_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                inside_quote = false;
                start = index + 1;
            }
        } else if ch == '"' {
            inside_quote = true;
            start = index;
        } else if !(ch.is_alphanumeric() || ch == '_' || (ch == ':' && index == 0)) {
            start = index + ch.len_utf8();
        }
    }
    (start, inside_quote)
}

fn is_identifier(word: &str) -> bool {
    lex(word).is_ok_and(|tokens| {
        matches!(tokens.as_slice(), [token, _] if matches!(token.kind, TokenKind::Identifier(name) if name == word))
    })
}

fn quoted(value: &str) -> String {
    serde_json::to_string(value).expect("serializing a string cannot fail")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;
    use xyn_protocol::Status;

    #[test]
    fn latency_output_matches_golden_report() {
        let output = format_latency(&json!({
            "tracks": {"kick": {"pathLatencySamples":64, "outputLatencySamples":64,
                "inputDelaySamples":0, "masterDelaySamples":null, "mainOutputDelaySamples":24}},
            "routeDelaySamples":{"output":32}, "sendDelaySamples":{"room":16}
        }))
        .unwrap();
        assert_eq!(
            output,
            concat!(
                "Latency and compensation (samples)\n",
                "Track  Path  Output  Input delay  Master delay  Bus delay\n",
                "kick  64  64  0  -  24\nRoute output  32\nSend room  16\n"
            )
        );
    }

    #[test]
    fn completes_live_tracks_aliases_manifest_parameter_ids_and_typed_units() {
        let client = Client {
            transport: xyn_cli::SocketClient::new(PathBuf::new()),
            last_journal_warning: Default::default(),
            bindings: serde_json::from_value(json!({"plugins": {
                "egg": {
                    "pluginId": "fixture:prism-eq",
                    "manifest": serde_json::from_str::<serde_json::Value>(include_str!(
                        "../../xyn-control/tests/manifests/prism-eq.json"
                    )).unwrap()
                }
            }}))
            .unwrap(),
        };
        let mut helper = Completions::new(&client);
        helper.update_tracks(Some(&Response {
            request_id: String::new(),
            status: Status::Applied,
            revision: 1,
            result: Some(json!({"tracks": {"id": {"name": "Dusty snare"}, "bus": {"name": "Room bus", "kind": "bus"}}})),
            error: None,
        }));
        let history = MemHistory::new();
        let context = Context::new(&history);
        let parameter = client.bindings.plugins["egg"]
            .manifest
            .as_ref()
            .unwrap()
            .parameters
            .keys()
            .next()
            .unwrap();
        for (line, start, expected) in [
            ("\"Dusty s", 0, "\"Dusty snare\""),
            ("ch2 add eg", 8, "egg"),
            (parameter.as_str(), 0, parameter.as_str()),
            ("ch2 vol -6d", 10, "db"),
            (":un", 0, ":undo"),
            (":call project.ge", 6, "project.get"),
            ("ch2 send \"Room", 9, "\"Room bus\""),
            ("ch2 send Roo", 9, "\"Room bus\""),
            ("ch2.fx[1].automate(fre", 19, "frequency"),
        ] {
            let (actual_start, candidates) = helper.complete(line, line.len(), &context).unwrap();
            assert_eq!(actual_start, start);
            assert!(
                candidates.iter().any(|pair| pair.replacement == expected),
                "{line}"
            );
        }
    }
}
