//! Sanitized diagnostic export. Graph labels are invocation-local aliases.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    num::NonZeroU32,
    path::{Path, PathBuf},
    process::ExitCode,
};

use serde_json::{Value, json};
use xyn_trace::{
    Direction, Graph, LinkKey, MAX_DUMP_BYTES, NodeKey, PortKey,
    events::{Event, Registry},
    patch::{ChannelMap, Edit, LinkOptions, Operation, PlanError},
};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Default)]
struct Options {
    files: Vec<PathBuf>,
    events: Option<PathBuf>,
    plan: Option<PathBuf>,
    diff: bool,
    json: bool,
}

fn options() -> Result<Options> {
    let mut args = std::env::args_os().skip(1);
    let mut opt = Options::default();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--json") if !opt.json => opt.json = true,
            Some("--diff") if !opt.diff => opt.diff = true,
            Some("--events") if opt.events.is_none() => {
                opt.events = Some(args.next().ok_or("missing event log")?.into())
            }
            Some("--plan") if opt.plan.is_none() => {
                opt.plan = Some(args.next().ok_or("missing patch edits")?.into())
            }
            Some(arg) if arg.starts_with('-') => return Err("unknown or repeated option"),
            _ => opt.files.push(arg.into()),
        }
    }
    if opt.files.len() != if opt.diff { 2 } else { 1 }
        || (opt.diff && (opt.events.is_some() || opt.plan.is_some()))
    {
        return Err(
            "usage: xyn-trace-dump <dump> [--events log] [--plan edits] [--json], or xyn-trace-dump --diff <first> <second> [--json]",
        );
    }
    Ok(opt)
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(|_| "unable to open input")?;
    let mut bytes = Vec::new();
    file.take(MAX_DUMP_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "unable to read input")?;
    if bytes.len() > MAX_DUMP_BYTES {
        return Err("input exceeds the diagnostic size limit");
    }
    Ok(bytes)
}

fn snapshot(path: &Path) -> Result<Graph> {
    Graph::parse(&read(path)?).map_err(|_| "invalid PipeWire snapshot")
}

struct Aliases {
    nodes: BTreeMap<NodeKey, String>,
    ports: BTreeMap<PortKey, String>,
}

impl Aliases {
    fn new(graphs: &[&Graph]) -> Self {
        let mut nodes = BTreeSet::new();
        let mut ports = BTreeSet::new();
        for graph in graphs {
            nodes.extend(graph.nodes().keys().cloned());
            nodes.extend(graph.ambiguous_nodes().keys().cloned());
            ports.extend(graph.ports().keys().cloned());
            for members in graph.ambiguous_nodes().values() {
                ports.extend(members.iter().flat_map(|m| m.ports.keys()).cloned());
            }
        }
        Self {
            nodes: nodes
                .into_iter()
                .enumerate()
                .map(|(i, key)| (key, format!("n{i}")))
                .collect(),
            ports: ports
                .into_iter()
                .enumerate()
                .map(|(i, key)| (key, format!("p{i}")))
                .collect(),
        }
    }

    fn link(&self, key: &LinkKey) -> Value {
        json!({"output":self.ports.get(&key.output), "input":self.ports.get(&key.input)})
    }
}

fn kind(class: Option<&str>) -> &'static str {
    match class {
        Some("Audio/Source" | "Midi/Source") => "source",
        Some("Audio/Sink" | "Midi/Sink") => "sink",
        Some(
            "Stream/Output/Audio"
            | "Stream/Input/Audio"
            | "Stream/Output/Midi"
            | "Stream/Input/Midi",
        ) => "stream",
        _ => "node",
    }
}

fn describe(graph: &Graph, labels: &Aliases) -> Value {
    let nodes: Vec<_> = graph.nodes().iter().map(|(key,node)| {
        json!({"id": labels.nodes[key], "kind": kind(node.media_class.as_deref()), "rate": node.sample_rate})
    }).collect();
    let ports: Vec<_> = graph.ports().iter().map(|(key,port)| json!({
        "id":labels.ports[key], "node": labels.nodes[&key.node], "direction":format!("{:?}",key.direction),
        "media":format!("{:?}",port.media), "rate":port.sample_rate,
        "channels":port.positions.as_ref().map(|p|p.len() as u32).or(port.channels)
    })).collect();
    let links: Vec<_> = graph.links().keys().map(|key| labels.link(key)).collect();
    let linked_inputs: BTreeSet<_> = graph
        .links()
        .keys()
        .chain(graph.ambiguous_links().keys())
        .map(|key| &key.input)
        .collect();
    let mut warnings = Vec::new();
    for key in graph.ports().keys() {
        if key.direction == Direction::Input && !linked_inputs.contains(key) {
            warnings.push(format!("unlinked input {}", labels.ports[key]));
        }
    }
    for key in graph.links().keys() {
        let a = graph.ports()[&key.output].sample_rate;
        let b = graph.ports()[&key.input].sample_rate;
        if let (Some(a), Some(b)) = (a, b)
            && a != b
        {
            warnings.push(format!(
                "rate mismatch {} -> {} ({a} vs {b})",
                labels.ports[&key.output], labels.ports[&key.input]
            ));
        }
    }
    for (key, observations) in graph.ambiguous_nodes() {
        warnings.push(format!(
            "ambiguous node {} ({} observations)",
            labels.nodes[key],
            observations.len()
        ));
    }
    let mut report = json!({"nodes":nodes, "ports":ports, "links":links, "warnings":warnings});
    if !graph.ambiguous_nodes().is_empty() {
        report["ambiguous_ports"] = json!(graph.ambiguous_nodes().values().flat_map(|members|
            members.iter().enumerate().flat_map(|(member,data)| data.ports.iter().map(move |(key,port)|
                json!({"id":labels.ports[key],"node":labels.nodes[&key.node],"member":member,
                    "patchable":false,"channels":port.positions.as_ref().map(|p|p.len() as u32).or(port.channels)}))))
            .collect::<Vec<_>>());
        report["ambiguous_links"] = json!(
            graph
                .ambiguous_links()
                .iter()
                .flat_map(|(key, links)| links
                    .iter()
                    .map(move |link| json!({"endpoints":labels.link(key),
                "output_member":link.output_member,"input_member":link.input_member,"count":1})))
                .collect::<Vec<_>>()
        );
    }
    report
}

fn diff(first: &Graph, second: &Graph, aliases: &Aliases) -> Value {
    fn map<K>(changes: xyn_trace::Changes<K>, label: impl Fn(&K) -> Value) -> Value {
        json!({"added":changes.added.iter().map(&label).collect::<Vec<_>>(),
            "removed":changes.removed.iter().map(&label).collect::<Vec<_>>(),
            "changed":changes.changed.iter().map(&label).collect::<Vec<_>>()})
    }
    let changes = first.diff(second);
    json!({
        "nodes":map(changes.nodes, |key| json!(aliases.nodes[key])),
        "ports":map(changes.ports, |key| json!(aliases.ports[key])),
        "links":map(changes.links, |key| aliases.link(key)),
        "ambiguous_nodes":map(changes.ambiguous_nodes, |key| json!(aliases.nodes[key])),
        "ambiguous_links":map(changes.ambiguous_links, |key| aliases.link(key))
    })
}

fn patch(bytes: &[u8], graph: &Graph, aliases: &Aliases) -> Result<Value> {
    let values: Vec<Value> = serde_json::from_slice(bytes).map_err(|_| "invalid patch edits")?;
    let ports: BTreeMap<_, _> = aliases
        .ports
        .iter()
        .map(|(key, label)| (label.as_str(), key))
        .collect();
    let nodes: BTreeMap<_, _> = aliases
        .nodes
        .iter()
        .map(|(key, label)| (label.as_str(), key))
        .collect();
    let edits = values
        .iter()
        .map(|value| {
            let port = |field| {
                ports
                    .get(value[field].as_str().unwrap_or_default())
                    .map(|k| (*k).clone())
                    .ok_or("unknown patch port alias")
            };
            let link = LinkKey {
                output: port("output")?,
                input: port("input")?,
            };
            match value["op"].as_str() {
                Some("remove") => Ok(Edit::Remove(link)),
                Some("add") => {
                    let delay_frames = match value.get("delay_frames") {
                        Some(delay) => Some(
                            delay
                                .as_u64()
                                .and_then(|n| u32::try_from(n).ok())
                                .and_then(NonZeroU32::new)
                                .ok_or("invalid patch delay")?,
                        ),
                        None => None,
                    };
                    let consent = match value.get("consent") {
                        Some(n) => Some(
                            (*nodes
                                .get(n.as_str().unwrap_or_default())
                                .ok_or("unknown consent alias")?)
                            .clone(),
                        ),
                        None => None,
                    };
                    let allow_downmix = value
                        .get("allow_downmix")
                        .map_or(Ok(false), |v| v.as_bool().ok_or("invalid downmix flag"))?;
                    Ok(Edit::Add {
                        link,
                        options: LinkOptions {
                            allow_downmix,
                            delay_frames,
                            consent,
                        },
                    })
                }
                _ => Err("unknown patch operation"),
            }
        })
        .collect::<Result<Vec<_>>>()?;
    match graph.plan_patch(&edits) {
        Ok(plan) => {
            let operations: Vec<_> = plan.operations().iter().map(|operation| match operation {
                Operation::Remove(link) => json!({"op":"remove","link":aliases.link(link)}),
                Operation::Add {link,route} => {
                    let mapping = route.channel_map.as_ref().map(|map| match map {
                        ChannelMap::Direct(indices) => json!(indices),
                        ChannelMap::DuplicateMono => json!("duplicate mono"),
                        ChannelMap::AverageStereo => json!("average stereo"),
                    });
                    json!({"op":"add","link":aliases.link(link),"delay_frames":route.delay_frames,"channels":mapping})
                }
            }).collect();
            Ok(json!({"operations":operations}))
        }
        Err(error) => {
            let result = match error {
                PlanError::InstantaneousCycle { path } => {
                    json!({"reason":"instantaneous cycle","path":path.iter().map(|link|aliases.link(link)).collect::<Vec<_>>()})
                }
                PlanError::Route { link, reason } => {
                    json!({"reason":format!("{reason:?}"),"link":aliases.link(&link)})
                }
                PlanError::Channels { link, .. } => {
                    json!({"reason":"channel layout mismatch","link":aliases.link(&link)})
                }
                PlanError::ConsentRequired { link, source } => {
                    json!({"reason":"consent required","source":format!("{source:?}"),"link":aliases.link(&link)})
                }
                PlanError::ConflictingAdd { link } => {
                    json!({"reason":"conflicting add","link":aliases.link(&link)})
                }
            };
            Ok(json!({"error":result}))
        }
    }
}

fn run() -> Result<(Value, bool)> {
    let options = options()?;
    if options.diff {
        let first = snapshot(&options.files[0])?;
        let second = snapshot(&options.files[1])?;
        return Ok((
            diff(&first, &second, &Aliases::new(&[&first, &second])),
            options.json,
        ));
    }
    let dump = read(&options.files[0])?;
    let mut graph = Graph::parse(&dump).map_err(|_| "invalid PipeWire snapshot")?;
    let mut replay_warnings = Vec::new();
    if let Some(log) = options.events {
        let objects: Vec<Value> =
            serde_json::from_slice(&dump).map_err(|_| "invalid PipeWire snapshot")?;
        let mut registry = Registry::new(16_384);
        for object in objects {
            registry
                .apply(Event::Add(object))
                .map_err(|_| "invalid registry object")?;
        }
        registry
            .apply_log(&read(&log)?)
            .map_err(|_| "invalid event log")?;
        if registry.overflowed() != 0 {
            return Err("registry pending limit reached");
        }
        if registry.parent_removed() != 0 {
            replay_warnings.push(json!(format!(
                "{} pending objects discarded after parent removal",
                registry.parent_removed()
            )));
        }
        if registry.pending() != 0 {
            replay_warnings.push(json!(format!(
                "{} objects pending at end of log",
                registry.pending()
            )));
        }
        graph = registry.snapshot().map_err(|_| "invalid event result")?;
    }
    let aliases = Aliases::new(&[&graph]);
    let mut result = describe(&graph, &aliases);
    result["warnings"]
        .as_array_mut()
        .unwrap()
        .extend(replay_warnings);
    if let Some(edits) = options.plan {
        result["plan"] = patch(&read(&edits)?, &graph, &aliases)?;
    }
    Ok((result, options.json))
}

fn print_text(value: &Value) {
    for (section, rows) in value.as_object().expect("diagnostic object") {
        println!("{section}");
        if let Some(records) = rows.as_array() {
            for record in records {
                if let Some(row) = record.as_object() {
                    let fields: Vec<_> = row
                        .iter()
                        .map(|(field, value)| {
                            format!(
                                "{field}={}",
                                value
                                    .as_str()
                                    .map_or_else(|| value.to_string(), str::to_owned)
                            )
                        })
                        .collect();
                    println!("  {}", fields.join(" "));
                } else {
                    println!(
                        "  {}",
                        record
                            .as_str()
                            .map_or_else(|| record.to_string(), str::to_owned)
                    );
                }
            }
        } else if section == "plan" {
            println!("  {rows}");
        } else {
            for key in ["added", "removed", "changed"] {
                println!("  {key}: {}", rows[key]);
            }
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok((report, json)) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).expect("diagnostic JSON")
                );
            } else {
                print_text(&report);
            }
            if report["plan"].get("error").is_some() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(error) => {
            eprintln!("xyn-trace-dump: {error}");
            ExitCode::FAILURE
        }
    }
}
