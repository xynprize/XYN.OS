mod repl;

use std::{
    cell::RefCell,
    env,
    ffi::OsString,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    process::ExitCode,
};

use serde_json::{Value, json};
use xyn_cli::{Result, SocketClient, fresh_id, socket_path};
use xyn_protocol::Response;
use xyn_script::{Bindings, MAX_SOURCE_BYTES, lower};

const USAGE: &str = "Usage: xyn [--socket PATH] [--bindings FILE] [--dry-run] [get | ROUTE [JSON] | call ROUTE JSON | clip move|resize|remove CLIP [ARGS] | audio-clip move CLIP SAMPLE [TRACK] | run FILE | -c SCRIPT | repl]";

fn main() -> ExitCode {
    if let Err(error) = run() {
        eprintln!("xyn: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mut socket = None;
    let mut bindings = None;
    let mut dry_run = false;
    let command = loop {
        match args.next() {
            Some(arg) if arg == "--socket" => {
                socket = Some(PathBuf::from(args.next().ok_or(USAGE)?))
            }
            Some(arg) if arg == "--bindings" => {
                bindings = Some(PathBuf::from(args.next().ok_or(USAGE)?))
            }
            Some(arg) if arg == "--dry-run" && !dry_run => dry_run = true,
            arg => break arg,
        }
    };
    if matches!(
        command.as_deref().and_then(|arg| arg.to_str()),
        Some("-h" | "--help")
    ) && args.next().is_none()
    {
        println!("{USAGE}\n\n{}", action_help());
        return Ok(());
    }
    let mut argument = args.next();
    if !dry_run && argument.as_deref().is_some_and(|arg| arg == "--dry-run") {
        dry_run = true;
        argument = args.next();
    }
    let mut extra = args.next();
    if !dry_run && extra.as_deref().is_some_and(|arg| arg == "--dry-run") {
        dry_run = true;
        extra = args.next();
    }
    let mode = match (
        command.as_deref().and_then(|arg| arg.to_str()),
        argument,
        extra,
    ) {
        (None, None, None) if command.is_none() => Mode::Repl,
        (Some("repl"), None, None) => Mode::Repl,
        (Some("get"), None, None) => Mode::Get,
        (Some("call"), Some(route), Some(json)) if args.next().is_none() => Mode::Call(
            route.into_string().map_err(|_| "route must be UTF-8")?,
            json.into_string().map_err(|_| "arguments must be UTF-8")?,
        ),
        (Some(group @ ("clip" | "audio-clip")), Some(operation), Some(clip)) => {
            clip_mode(group, operation, clip, args)?
        }
        (Some("run"), Some(file), None) => Mode::Run(PathBuf::from(file)),
        (Some("-c"), Some(source), None) => {
            Mode::Inline(source.into_string().map_err(|_| "script must be UTF-8")?)
        }
        (Some(route), args_value, None) if xyn_protocol::required_capability(route).is_some() => {
            let args_value = args_value
                .map(|value| value.into_string().map_err(|_| "arguments must be UTF-8"))
                .transpose()?
                .unwrap_or_else(|| "{}".into());
            Mode::Call(route.into(), args_value)
        }
        _ => return Err(USAGE.into()),
    };
    if dry_run && matches!(mode, Mode::Repl | Mode::Get | Mode::Call(..)) {
        return Err("--dry-run requires run or -c".into());
    }
    let socket = socket_path(socket)?;
    let bindings = bindings
        .map(|path| -> Result<Bindings> {
            let input = read_text(&path, xyn_protocol::MAX_MESSAGE_BYTES)?;
            xyn_protocol::check_json_limits(input.as_bytes())?;
            serde_json::from_str(&input)
                .map_err(|error| format!("{}: {error}", path.display()).into())
        })
        .transpose()?
        .unwrap_or_default();
    let client = Client {
        transport: SocketClient::new(socket),
        bindings,
        last_journal_warning: RefCell::default(),
    };

    match mode {
        Mode::Repl => repl::run(&client),
        Mode::Get => client.print_response(&client.query("project.get")?),
        Mode::Call(route, args) if route == "events.subscribe" => stream_events(&client, &args),
        Mode::Call(route, args) => client.print_response(&call_action(&client, &route, &args)?),
        Mode::Run(path) => {
            let source = read_text(&path, MAX_SOURCE_BYTES)?;
            print_script(&client, &source, &path.display().to_string(), dry_run)
        }
        Mode::Inline(source) => print_script(&client, &source, "-c", dry_run),
    }
}

enum Mode {
    Repl,
    Get,
    Call(String, String),
    Run(PathBuf),
    Inline(String),
}

fn clip_mode(
    group: &str,
    operation: OsString,
    clip: OsString,
    rest: impl Iterator<Item = OsString>,
) -> Result<Mode> {
    let clip = clip.into_string().map_err(|_| "clip ID must be UTF-8")?;
    let rest = rest
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "clip arguments must be UTF-8")
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let (route, payload) = match (group, operation.to_str(), rest.as_slice()) {
        ("clip", Some("move"), [start, rest @ ..]) if rest.len() <= 1 => (
            "clip.move",
            json!({"clipId":clip, "startTick":start.parse::<u32>()?, "trackId":rest.first()}),
        ),
        ("audio-clip", Some("move"), [start, rest @ ..]) if rest.len() <= 1 => (
            "audioClip.move",
            json!({"clipId":clip, "startSample":start.parse::<u64>()?, "trackId":rest.first()}),
        ),
        ("clip", Some("remove"), []) => ("clip.remove", json!({"clipId":clip})),
        ("clip", Some("resize"), options) if matches!(options.len(), 2 | 4) => {
            let mut payload = json!({"clipId":clip});
            for [flag, input] in options.as_chunks::<2>().0 {
                let (key, value) = match flag.as_str() {
                    "--offset" => ("offsetTicks", json!(input.parse::<u32>()?)),
                    "--length" if input == "null" => ("lengthTicks", Value::Null),
                    "--length" => ("lengthTicks", json!(input.parse::<u32>()?)),
                    _ => {
                        return Err("clip resize uses --offset TICKS or --length TICKS|null".into());
                    }
                };
                if payload.get(key).is_some() {
                    return Err("clip resize options can appear only once".into());
                }
                payload[key] = value;
            }
            ("clip.resize", payload)
        }
        _ => return Err(USAGE.into()),
    };
    Ok(Mode::Call(route.into(), payload.to_string()))
}

fn action_help() -> String {
    use std::fmt::Write;
    let mut text = String::from("Control actions\n");
    for &route in xyn_protocol::ROUTES {
        if let Some(action) = xyn_protocol::action(route) {
            writeln!(text, "  {:28} {}", action.id, action.help).unwrap();
        }
    }
    text
}

/// Request fields that travel in the native envelope, not the route arguments.
struct Envelope {
    args: Value,
    request_id: Option<String>,
    revision: Option<u64>,
    transaction: Option<String>,
}

fn envelope(route: &str, args: &str) -> Result<Envelope> {
    if xyn_protocol::action(route).is_none() {
        return Err(format!("unknown action {route}").into());
    }
    xyn_protocol::check_json_limits(args.as_bytes())?;
    let args: Value = serde_json::from_str(args)?;
    if !args.is_object() {
        return Err("action arguments must be a JSON object".into());
    }
    let mut args = args;
    let request_id = args
        .as_object_mut()
        .unwrap()
        .remove("requestId")
        .map(|value| {
            value
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .ok_or("requestId must be a non-empty string")
        })
        .transpose()?;
    let revision = args
        .as_object_mut()
        .unwrap()
        .remove("expectedRevision")
        .map(|value| {
            value
                .as_u64()
                .ok_or("expectedRevision must be an unsigned integer")
        })
        .transpose()?;
    let transaction = args
        .as_object_mut()
        .unwrap()
        .remove("transactionId")
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or("transactionId must be a string")
        })
        .transpose()?;
    Ok(Envelope {
        args,
        request_id,
        revision,
        transaction,
    })
}

fn call_action(client: &Client, route: &str, args: &str) -> Result<Response> {
    if route == "events.subscribe" {
        return Err(
            "events.subscribe streams until interrupted; run `xyn call events.subscribe JSON`"
                .into(),
        );
    }
    let Envelope {
        args,
        request_id,
        revision,
        transaction,
    } = envelope(route, args)?;
    // Only a plain read with no caller-chosen ID takes the paging shortcut,
    // which mints its own request IDs.
    if route == "project.get"
        && args.as_object().is_some_and(|args| args.is_empty())
        && revision.is_none()
        && request_id.is_none()
        && transaction.is_none()
    {
        return client.transport.query(route);
    }
    let id = match request_id {
        Some(id) => id,
        None => fresh_id()?,
    };
    let mut request = xyn_protocol::tool_request(id, route.into(), args, revision);
    request.transaction_id = transaction;
    client.transport.send(&request)
}

/// Print the acknowledgment, then one JSON event per line (replay first,
/// then live) until the service closes the stream. Interrupt to stop.
fn stream_events(client: &Client, args: &str) -> Result<()> {
    let Envelope {
        args,
        request_id,
        revision,
        transaction,
    } = envelope("events.subscribe", args)?;
    if transaction.is_some() {
        return Err("events.subscribe takes no transactionId".into());
    }
    print_event_stream(client, args, request_id, revision)
}

fn print_event_stream(
    client: &Client,
    args: Value,
    request_id: Option<String>,
    revision: Option<u64>,
) -> Result<()> {
    let (response, mut stream) = client
        .transport
        .subscribe_with(args, request_id, revision)?;
    let mut stdout = io::stdout().lock();
    use io::Write;
    serde_json::to_writer(&mut stdout, &response)?;
    writeln!(stdout)?;
    stdout.flush()?;
    while let Some(event) = stream.read_event()? {
        serde_json::to_writer(&mut stdout, &event)?;
        writeln!(stdout)?;
        stdout.flush()?;
    }
    Ok(())
}

#[test]
fn action_help_golden_entry() {
    assert!(action_help().lines().any(|line| line
        == "  project.get                  Read the active project or a continuation page"));
}

/// Read at most O(limit) bytes from an explicitly selected input file.
fn read_text(path: &Path, limit: usize) -> Result<String> {
    let mut text = String::new();
    File::open(path)
        .and_then(|file| file.take(limit as u64 + 1).read_to_string(&mut text))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if text.len() > limit {
        return Err(format!("{}: input exceeds {limit} bytes", path.display()).into());
    }
    Ok(text)
}

struct Client {
    transport: SocketClient,
    bindings: Bindings,
    last_journal_warning: RefCell<Option<String>>,
}

impl Client {
    fn query(&self, route: &str) -> Result<Response> {
        self.transport.query(route)
    }

    /// O(source + snapshot + planner edit costs). Send against a fresh revision once.
    fn script(&self, source: &str, label: &str) -> Result<Response> {
        let request = self.plan_script(source, label, false)?;
        if request.command == "events.subscribe" {
            return Err("use xyn -c or xyn run to stream events".into());
        }
        self.transport.send(&request)
    }

    fn plan_script(
        &self,
        source: &str,
        label: &str,
        dry_run: bool,
    ) -> Result<xyn_protocol::Request> {
        let snapshot = self.project_snapshot()?;
        let mut id_error = None;
        let planned = lower(source, &snapshot, &self.bindings, fresh_id()?, || {
            fresh_id().unwrap_or_else(|error| {
                id_error = Some(error);
                String::new()
            })
        });
        if let Some(error) = id_error {
            return Err(error.into());
        }
        let mut request = planned.map_err(|error| {
            let prefix = &source[..error.span.start];
            let line = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
            let column = prefix
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .chars()
                .count()
                + 1;
            format!("{label}:{line}:{column}: {error}")
        })?;
        if dry_run {
            if request.command != "project.transaction" {
                return Err("preview requires reversible model edits".into());
            }
            request.command = "project.preview".into();
        }
        Ok(request)
    }

    fn project_snapshot(&self) -> Result<Response> {
        let response = self.query("project.get")?;
        self.print_journal_warning(&response);
        Ok(response)
    }

    fn print_response(&self, response: &Response) -> Result<()> {
        self.print_journal_warning(response);
        let mut stdout = io::stdout().lock();
        serde_json::to_writer_pretty(&mut stdout, response)?;
        use io::Write;
        writeln!(stdout)?;
        Ok(())
    }

    fn print_journal_warning(&self, response: &Response) {
        if let Some(warning) = response
            .result
            .as_ref()
            .and_then(|result| result["journalWarning"].as_str())
        {
            let mut last = self.last_journal_warning.borrow_mut();
            if last.as_deref() != Some(warning) {
                eprintln!("xyn: warning: {}", warning.escape_debug());
                *last = Some(warning.into());
            }
        }
    }
}

fn print_script(client: &Client, source: &str, label: &str, dry_run: bool) -> Result<()> {
    let request = client.plan_script(source, label, dry_run)?;
    if request.command == "events.subscribe" {
        if request.transaction_id.is_some() {
            return Err("events.subscribe takes no transactionId".into());
        }
        return print_event_stream(
            client,
            request.args,
            Some(request.request_id),
            request.expected_revision,
        );
    }
    let response = client.transport.send(&request)?;
    if !dry_run {
        return client.print_response(&response);
    }
    let result = response.result.as_ref().ok_or("missing preview result")?;
    print!("{}", format_preview(result)?);
    if result["wouldApply"] == false {
        return Err("preview rejected".into());
    }
    Ok(())
}

fn format_preview(result: &Value) -> Result<String> {
    let revision = result["revision"]
        .as_u64()
        .ok_or("invalid preview revision")?;
    let diff = serde_json::to_string_pretty(result.get("diff").ok_or("missing preview diff")?)?;
    if result["wouldApply"] == true {
        Ok(format!("Would apply at revision {revision}\n{diff}\n"))
    } else {
        let error = result.get("error").ok_or("missing preview error")?;
        Ok(format!(
            "Would fail at revision {revision} ({})\n{diff}\n",
            error
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_diff_matches_golden_output() {
        let preview = serde_json::json!({"wouldApply":true,"revision":5,"diff":{
            "added": [], "removed": [], "changed": [
                {"collection":"tracks","id":"track","fields":["gainDb"]}
            ], "total":1,"truncated":false
        }});
        assert_eq!(
            format_preview(&preview).unwrap(),
            concat!(
                "Would apply at revision 5\n",
                "{\n",
                "  \"added\": [],\n",
                "  \"changed\": [\n",
                "    {\n",
                "      \"collection\": \"tracks\",\n",
                "      \"fields\": [\n",
                "        \"gainDb\"\n",
                "      ],\n",
                "      \"id\": \"track\"\n",
                "    }\n",
                "  ],\n",
                "  \"removed\": [],\n",
                "  \"total\": 1,\n",
                "  \"truncated\": false\n",
                "}\n",
            )
        );
    }
}

#[test]
fn help_lists_a_cli_command_for_every_native_route() {
    let text = action_help();
    let parsed = text
        .lines()
        .skip(1)
        .map(|line| line.split_whitespace().next().unwrap());
    assert!(parsed.eq(xyn_protocol::ROUTES.iter().copied()));
}

#[test]
fn cli_clip_subcommands_preserve_coordinates_and_explicit_implicit_length() {
    for (group, action, arguments, expected_route, expected) in [
        (
            "clip",
            "move",
            vec!["960", "Keys"],
            "clip.move",
            json!({"clipId":"Pattern clip","startTick":960,"trackId":"Keys"}),
        ),
        (
            "clip",
            "resize",
            vec!["--offset", "5", "--length", "null"],
            "clip.resize",
            json!({"clipId":"Pattern clip","offsetTicks":5,"lengthTicks":null}),
        ),
        (
            "clip",
            "remove",
            vec![],
            "clip.remove",
            json!({"clipId":"Pattern clip"}),
        ),
        (
            "audio-clip",
            "move",
            vec!["4800"],
            "audioClip.move",
            json!({"clipId":"Pattern clip","startSample":4800,"trackId":null}),
        ),
    ] {
        let mode = clip_mode(
            group,
            action.into(),
            "Pattern clip".into(),
            arguments.into_iter().map(OsString::from),
        )
        .unwrap();
        let Mode::Call(route, args) = mode else {
            panic!("expected a native route");
        };
        assert_eq!(route, expected_route);
        assert_eq!(serde_json::from_str::<Value>(&args).unwrap(), expected);
    }
}
