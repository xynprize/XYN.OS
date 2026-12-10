//! Control-plane execution of a validated Patch plan via pw-link.

use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::{
    Direction, Graph, LinkKey, Object, PortKey,
    device::{DevicePolicy, Transport},
    events::Registry,
    live::{Monitor, Snapshot},
    numeric,
    patch::{ChannelMap, LinkOptions, Operation, Plan},
    text,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub program: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Preview {
    pub commands: Vec<Invocation>,
    pub expected: Graph,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Recording,
    Stale,
    SnapshotChanged,
    MonitorBusy,
    Unresolved(Box<LinkKey>),
    UnsupportedRoute(Box<LinkKey>),
    Io(io::ErrorKind),
    CommandFailed(Option<i32>),
    TimedOut,
    Unconfirmed,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub failure: Option<Error>,
    pub rollback_failures: Vec<(LinkKey, Error)>,
    pub snapshot: Option<Snapshot>,
    pub stale: bool,
}

#[derive(Debug)]
pub struct Applier {
    program: PathBuf,
    timeout: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Endpoint {
    id: u32,
    serial: Option<u64>,
}

fn unique<T>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

fn endpoint(registry: &Registry, port: &PortKey) -> Option<Endpoint> {
    unique(registry.objects().filter_map(|(id, value)| {
        let props = &value["info"]["props"];
        if value["type"] != "PipeWire:Interface:Port"
            || registry.node_key(numeric(&props["node.id"])?)? != &port.node
        {
            return None;
        }
        let direction =
            match text(&value["info"]["direction"]).or_else(|| text(&props["port.direction"])) {
                Some("input" | "in") => Direction::Input,
                Some("output" | "out") => Direction::Output,
                _ => return None,
            };
        let object = Object { index: 0, value };
        let name = object
            .name(&["port.alias", "object.path", "port.name"], "port.name")
            .ok()?;
        if port.direction != direction || port.name != name || id == 0 {
            return None;
        }
        let serial = props["object.serial"]
            .as_u64()
            .or_else(|| props["object.serial"].as_str()?.parse().ok());
        Some(Endpoint { id, serial })
    }))
}

fn bindings(registry: &Registry, link: &LinkKey) -> Result<[Endpoint; 2], Error> {
    endpoint(registry, &link.output)
        .zip(endpoint(registry, &link.input))
        .map(|(out, input)| [out, input])
        .ok_or_else(|| Error::Unresolved(Box::new(link.clone())))
}

fn link_identity(registry: &Registry, [out, input]: [Endpoint; 2]) -> Option<Endpoint> {
    unique(registry.objects().filter_map(|(id, value)| {
        let info = &value["info"];
        let props = &info["props"];
        (value["type"] == "PipeWire:Interface:Link"
            && numeric(&info["output-port-id"]).or_else(|| numeric(&props["link.output.port"]))
                == Some(out.id)
            && numeric(&info["input-port-id"]).or_else(|| numeric(&props["link.input.port"]))
                == Some(input.id))
        .then(|| Endpoint {
            id,
            serial: props["object.serial"]
                .as_u64()
                .or_else(|| props["object.serial"].as_str()?.parse().ok()),
        })
    }))
}

// Compare the inputs used to validate routes. Display strings, observed
// sample rates and link state do not affect eligibility or feedback.
fn same_route_inputs(base: &Graph, current: &Graph) -> bool {
    base.nodes()
        .iter()
        .map(|(key, node)| (key, node.source_kind, node.recall_capture))
        .eq(current
            .nodes()
            .iter()
            .map(|(key, node)| (key, node.source_kind, node.recall_capture)))
        && base
            .ports()
            .iter()
            .map(|(key, port)| (key, port.media, &port.positions))
            .eq(current
                .ports()
                .iter()
                .map(|(key, port)| (key, port.media, &port.positions)))
        && base
            .ambiguous_nodes()
            .keys()
            .eq(current.ambiguous_nodes().keys())
        && base.member_edges == current.member_edges
}

impl Applier {
    pub fn new(timeout: Duration) -> Self {
        Self::with_program("pw-link".into(), timeout)
    }

    pub fn with_program(program: PathBuf, timeout: Duration) -> Self {
        Self { program, timeout }
    }

    /// O(operations × registry size + validated plan application). Prints
    /// exact argv as structured data without running pw-link.
    pub fn dry_run(
        &self,
        plan: &Plan<'_>,
        monitor: &Monitor,
        transport: Transport,
    ) -> Result<Preview, Error> {
        if transport == Transport::Recording {
            return Err(Error::Recording);
        }
        let registry = monitor.registry().ok_or(Error::Stale)?;
        let mut expected = monitor.snapshot().ok_or(Error::Stale)?.graph.clone();
        plan.apply_to(&mut expected)
            .map_err(|_| Error::SnapshotChanged)?;
        let mut commands = Vec::new();
        for operation in plan.operations() {
            let (link, add) = match operation {
                Operation::Add { link, route } => {
                    let direct = match &route.channel_map {
                        None => true,
                        Some(ChannelMap::Direct(positions)) => {
                            positions.iter().copied().eq(0..positions.len())
                        }
                        _ => false,
                    };
                    if !direct || route.delay_frames.is_some() {
                        return Err(Error::UnsupportedRoute(Box::new(link.clone())));
                    }
                    (link, true)
                }
                Operation::Remove(link) => (link, false),
            };
            commands.push(self.command(registry, link, bindings(registry, link)?, add)?);
        }
        Ok(Preview { commands, expected })
    }

    fn command(
        &self,
        registry: &Registry,
        link: &LinkKey,
        ends: [Endpoint; 2],
        add: bool,
    ) -> Result<Invocation, Error> {
        let args = if add {
            vec![
                "--linger".into(),
                ends[0].id.to_string(),
                ends[1].id.to_string(),
            ]
        } else {
            let id = link_identity(registry, ends)
                .ok_or_else(|| Error::Unresolved(Box::new(link.clone())))?;
            vec!["--disconnect".into(), id.id.to_string()]
        };
        Ok(Invocation {
            program: self.program.clone(),
            args,
        })
    }

    /// Each operation and attempted rollback has a bounded child wait and
    /// a bounded monitor observation wait. The returned graph is the observed
    /// state. A stale or changed endpoint is never used for rollback.
    pub fn apply(
        &self,
        plan: &Plan<'_>,
        monitor: &mut Monitor,
        transport: Transport,
        policy: &mut DevicePolicy,
    ) -> Report {
        let mut journal = Vec::new();
        let mut rollback_failures = Vec::new();
        let generation = monitor.generation();
        let result = (|| {
            let preview = self.dry_run(plan, monitor, transport)?;
            let base = monitor.snapshot().ok_or(Error::Stale)?.graph.clone();
            let initial = monitor.registry().ok_or(Error::Stale)?;
            let operations: Vec<_> = plan
                .operations()
                .iter()
                .map(|op| {
                    let (link, add) = match op {
                        Operation::Add { link, .. } => (link, true),
                        Operation::Remove(link) => (link, false),
                    };
                    let ends = bindings(initial, link)?;
                    let old_link = if add {
                        None
                    } else {
                        link_identity(initial, ends)
                    };
                    Ok((link, add, ends, old_link))
                })
                .collect::<Result<_, Error>>()?;
            let mut expected_links: BTreeSet<_> = base.links().keys().cloned().collect();
            for ((link, add, ends, old_link), planned) in
                operations.into_iter().zip(preview.commands)
            {
                drain(monitor, generation, self.timeout)?;
                let current = &monitor.snapshot().ok_or(Error::Stale)?.graph;
                if !same_route_inputs(&base, current)
                    || !current.links().keys().eq(expected_links.iter())
                    || current.links().contains_key(link) == add
                {
                    return Err(Error::SnapshotChanged);
                }
                let registry = monitor.registry().ok_or(Error::Stale)?;
                if bindings(registry, link)? != ends
                    || link_identity(registry, ends) != old_link
                    || self.command(registry, link, ends, add)? != planned
                {
                    return Err(Error::SnapshotChanged);
                }
                let command = run(&planned.program, &planned.args, self.timeout);
                let observed = await_link(monitor, generation, self.timeout, link, ends, add);
                if let Ok(id) = observed {
                    journal.push((link, add, ends, id));
                }
                command?;
                observed?;
                if add {
                    expected_links.insert(link.clone());
                } else {
                    expected_links.remove(link);
                }
            }
            for (link, add, _, _) in &journal {
                if !add && !expected_links.contains(link) {
                    policy.forget_route(link);
                }
            }
            Ok(())
        })();
        if result.is_err() {
            for (link, added, ends, observed_id) in journal.into_iter().rev() {
                let rollback = (|| {
                    drain(monitor, generation, self.timeout)?;
                    let registry = monitor.registry().ok_or(Error::Stale)?;
                    if bindings(registry, link)? != ends
                        || link_identity(registry, ends) != observed_id
                    {
                        return Err(Error::SnapshotChanged);
                    }
                    if !added {
                        let graph = &monitor.snapshot().ok_or(Error::Stale)?.graph;
                        graph
                            .plan_patch(&[crate::patch::Edit::Add {
                                link: link.clone(),
                                options: LinkOptions::default(),
                            }])
                            .map_err(|_| Error::UnsupportedRoute(Box::new(link.clone())))?;
                    }
                    let command = self.command(registry, link, ends, !added)?;
                    run(&command.program, &command.args, self.timeout)?;
                    await_link(monitor, generation, self.timeout, link, ends, !added)?;
                    Ok(())
                })();
                if let Err(error) = rollback {
                    rollback_failures.push((link.clone(), error));
                }
            }
        }
        Report {
            failure: result.err(),
            rollback_failures,
            snapshot: monitor.snapshot().cloned(),
            stale: monitor.is_stale(),
        }
    }
}

fn drain(monitor: &mut Monitor, generation: u64, budget: Duration) -> Result<(), Error> {
    monitor.drain(budget).map_err(|error| match error {
        crate::live::Error::DrainBudget => Error::MonitorBusy,
        _ => Error::Stale,
    })?;
    if monitor.is_stale() || monitor.generation() != generation {
        return Err(Error::Stale);
    }
    Ok(())
}

fn refresh(monitor: &mut Monitor, generation: u64) -> Result<(), Error> {
    monitor.poll().map_err(|_| Error::Stale)?;
    if monitor.is_stale() || monitor.generation() != generation {
        return Err(Error::Stale);
    }
    Ok(())
}

fn await_link(
    monitor: &mut Monitor,
    generation: u64,
    timeout: Duration,
    link: &LinkKey,
    ends: [Endpoint; 2],
    present: bool,
) -> Result<Option<Endpoint>, Error> {
    let start = Instant::now();
    loop {
        refresh(monitor, generation)?;
        let registry = monitor.registry().ok_or(Error::Stale)?;
        if bindings(registry, link)? != ends {
            return Err(Error::SnapshotChanged);
        }
        let graph = &monitor.snapshot().ok_or(Error::Stale)?.graph;
        if graph.links().contains_key(link) == present {
            let observed = link_identity(registry, ends);
            if observed.is_some() == present {
                return Ok(observed);
            }
        }
        if start.elapsed() >= timeout {
            return Err(Error::Unconfirmed);
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn run(program: &Path, args: &[String], timeout: Duration) -> Result<(), Error> {
    let error = |error: io::Error| Error::Io(error.kind());
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(error)?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(Error::CommandFailed(status.code())),
            Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(5)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return result.map_or_else(|e| Err(error(e)), |_| Err(Error::TimedOut));
            }
        }
    }
}
