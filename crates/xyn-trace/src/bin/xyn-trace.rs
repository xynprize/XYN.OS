//! Report live PipeWire graph snapshots through the supervised monitor.
use std::{
    env,
    io::{self, Write},
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use serde_json::{Value, json};
use xyn_trace::{
    Direction, Graph, Node, NodeKey, Port, PortKey,
    live::{Monitor, Snapshot},
};

const USAGE: &str = "Usage: xyn-trace [--once | --follow]\nPrint the live PipeWire graph as JSON lines. The default is --once.";

fn node_key(key: &NodeKey) -> Value {
    json!({"name":key.name,"object_path":key.object_path,"application_name":key.application_name})
}
fn port_key(key: &PortKey) -> Value {
    json!({"node":node_key(&key.node),"direction":format!("{:?}",key.direction),"name":key.name})
}
fn node_value(key: &NodeKey, node: &Node) -> Value {
    json!({
        "key":node_key(key),"description":node.description,"media_name":node.media_name,
        "media_class":node.media_class,"sample_rate":node.sample_rate,"owner":node.owner.as_deref(),
        "source_kind":format!("{:?}",node.source_kind),"recall_capture":node.recall_capture
    })
}
fn port_value(key: &PortKey, port: &Port) -> Value {
    json!({
        "key":port_key(key),"media":format!("{:?}",port.media),"channel":port.channel,"monitor":port.monitor,
        "sample_rate":port.sample_rate,"channels":port.channels,"positions":port.positions
    })
}
// O(nodes + ports + links + ambiguous observations), in graph key/member order.
fn graph_value(graph: &Graph) -> Value {
    let nodes: Vec<_> = graph
        .nodes()
        .iter()
        .map(|(key, node)| node_value(key, node))
        .collect();
    let ports: Vec<_> = graph
        .ports()
        .iter()
        .map(|(key, port)| port_value(key, port))
        .collect();
    let links: Vec<_> = graph.links().iter().map(|(key, link)| {
        json!({"output":port_key(&key.output),"input":port_key(&key.input),"state":link.state})
    }).collect();
    let ambiguous_nodes: Vec<_> = graph.ambiguous_nodes().iter().map(|(key, members)| {
        let observations: Vec<_> = members.iter().map(|member| {
            let ports: Vec<_> = member.ports.iter().map(|(key, port)| port_value(key, port)).collect();
            let connections: Vec<_> = member.connections.iter().map(|(own, peer, state)| {
                let (output, input) = match own.direction {
                    Direction::Output => (own, peer),
                    Direction::Input => (peer, own),
                };
                json!({"output":port_key(output),"input":port_key(input),"state":state})
            }).collect();
            json!({"node":node_value(key, &member.node),"ports":ports,"connections":connections})
        }).collect();
        json!({"key":node_key(key),"members":members.len(),"observations":observations})
    }).collect();
    let ambiguous_links: Vec<_> = graph.ambiguous_links().iter().map(|(key, members)| {
        let observations: Vec<_> = members.iter().map(|member| {
            json!({"state":member.link.state,"output_member":member.output_member,"input_member":member.input_member})
        }).collect();
        json!({"output":port_key(&key.output),"input":port_key(&key.input),"members":members.len(),"observations":observations})
    }).collect();
    json!({"nodes":nodes,"ports":ports,"links":links,"ambiguous_nodes":ambiguous_nodes,"ambiguous_links":ambiguous_links})
}

fn line(output: &mut impl Write, snapshot: &Snapshot, stale: bool) -> io::Result<()> {
    let value = json!({"source":"live","stale":stale,"graph":graph_value(&snapshot.graph)});
    serde_json::to_writer(&mut *output, &value)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn run(follow: bool) -> Result<(), String> {
    let mut monitor = Monitor::new();
    let mut output = io::stdout().lock();
    let start = Instant::now();
    loop {
        let mut wrote = false;
        let mut failed = None;
        let previous_stale = monitor.is_stale();
        let observed = monitor.poll_with(|snapshot, _| {
            if failed.is_none() && (follow || !wrote) {
                match line(&mut output, snapshot, false) {
                    Ok(()) => wrote = true,
                    Err(error) => failed = Some(error),
                }
            }
        });
        if !follow && wrote {
            return Ok(());
        }
        if let Err(error) = observed {
            if !follow || monitor.snapshot().is_none() {
                return Err(format!("PipeWire monitor: {error:?}"));
            }
            if failed.is_none() && (!previous_stale || wrote) {
                failed = line(&mut output, monitor.snapshot().expect("last graph"), true).err();
            }
        }
        if let Some(error) = failed {
            return if error.kind() == io::ErrorKind::BrokenPipe {
                Ok(())
            } else {
                Err(error.to_string())
            };
        }
        if monitor.snapshot().is_none() && start.elapsed() >= Duration::from_secs(5) {
            return Err("timed out awaiting the initial PipeWire graph".into());
        }
        #[cfg(target_os = "linux")]
        if follow {
            // Linux reports a pipe with no readers as ERR even with no events requested.
            // Waiting for write readiness would return immediately on an idle pipe.
            let mut stdout = [PollFd::new(&output, PollFlags::empty())];
            let interval = Timespec {
                tv_sec: 0,
                tv_nsec: 5_000_000,
            };
            match poll(&mut stdout, Some(&interval)) {
                Ok(_)
                    if stdout[0]
                        .revents()
                        .intersects(PollFlags::ERR | PollFlags::HUP) =>
                {
                    return Ok(());
                }
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(format!("poll stdout: {error}")),
            }
            continue;
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [] => run(false),
        [arg] if arg == "--once" => run(false),
        [arg] if arg == "--follow" => run(true),
        [arg] if arg == "--help" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}
