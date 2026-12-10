//! Read-only PipeWire graph snapshots. Numeric IDs are used only to resolve a single dump.

pub mod device;
pub mod events;
pub mod input;
pub mod live;
pub mod patch;
pub mod patch_apply;
pub mod stats;
mod topology;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    num::NonZeroU32,
    sync::Arc,
};

use serde_json::Value;

pub const MAX_DUMP_BYTES: usize = 1024 * 1024;
const MAX_KEY_BYTES: usize = 512;

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeKey {
    pub name: Option<String>,
    pub object_path: Option<String>,
    pub application_name: Option<String>,
}

impl NodeKey {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..Self::default()
        }
    }

    pub fn at_path(path: impl Into<String>) -> Self {
        Self {
            object_path: Some(path.into()),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Direction {
    Input,
    Output,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Media {
    Audio,
    Midi,
    Control,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PortKey {
    pub node: NodeKey,
    pub direction: Direction,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkKey {
    pub output: PortKey,
    pub input: PortKey,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Node {
    pub description: Option<String>,
    pub media_name: Option<String>,
    pub media_class: Option<String>,
    pub sample_rate: Option<u32>,
    pub owner: Option<Arc<str>>,
    pub source_kind: patch::SourceKind,
    pub recall_capture: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Port {
    pub media: Media,
    pub monitor: bool,
    pub channel: Option<String>,
    pub positions: Option<Vec<String>>,
    pub channels: Option<u32>,
    pub sample_rate: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Link {
    pub state: Option<String>,
    pub delay_frames: Option<NonZeroU32>,
    pub channel_map: Option<patch::ChannelMap>,
}

/// A node observation that cannot be addressed uniquely by stable properties.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AmbiguousNode {
    pub node: Node,
    pub ports: BTreeMap<PortKey, Port>,
    pub connections: Vec<(PortKey, PortKey, Option<String>)>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AmbiguousLink {
    pub link: Link,
    pub output_member: Option<usize>,
    pub input_member: Option<usize>,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct Vertex<'a>(&'a NodeKey, Option<u32>);

#[derive(Debug, Clone, Default)]
pub struct Graph {
    nodes: BTreeMap<NodeKey, Node>,
    ports: BTreeMap<PortKey, Port>,
    links: BTreeMap<LinkKey, Link>,
    ambiguous_nodes: BTreeMap<NodeKey, Vec<AmbiguousNode>>,
    ambiguous_links: BTreeMap<LinkKey, Vec<AmbiguousLink>>,
    member_edges: Vec<(LinkKey, Option<u32>, Option<u32>)>,
}

impl PartialEq for Graph {
    fn eq(&self, other: &Self) -> bool {
        self.nodes == other.nodes
            && self.ports == other.ports
            && self.links == other.links
            && self.ambiguous_nodes == other.ambiguous_nodes
            && self.ambiguous_links == other.ambiguous_links
    }
}
impl Eq for Graph {}

#[derive(Debug, PartialEq, Eq)]
pub enum DumpError {
    TooLarge {
        limit: usize,
    },
    Json {
        line: usize,
        column: usize,
        message: String,
    },
    /// For semantic errors, this is the zero-based array position and field path.
    Object {
        index: usize,
        field: &'static str,
        reason: ObjectError,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum ObjectError {
    Invalid,
    Duplicate,
    MissingReference,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LinkError {
    UnknownPort,
    AmbiguousNode,
    WrongDirection,
    UnknownMedia,
    MediaMismatch,
    AlreadyLinked,
    FeedbackCycle,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Changes<K> {
    pub added: Vec<K>,
    pub removed: Vec<K>,
    pub changed: Vec<K>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct GraphDiff {
    pub nodes: Changes<NodeKey>,
    pub ports: Changes<PortKey>,
    pub links: Changes<LinkKey>,
    pub ambiguous_nodes: Changes<NodeKey>,
    pub ambiguous_links: Changes<LinkKey>,
}

struct Object<'a> {
    index: usize,
    value: &'a Value,
}

impl Object<'_> {
    fn error(&self, field: &'static str, reason: ObjectError) -> DumpError {
        DumpError::Object {
            index: self.index,
            field,
            reason,
        }
    }

    fn id(&self, field: &'static str, value: &Value) -> Result<u32, DumpError> {
        numeric(value).ok_or_else(|| self.error(field, ObjectError::Invalid))
    }

    fn props(&self) -> &Value {
        &self.value["info"]["props"]
    }

    fn identity_property(&self, field: &'static str) -> Result<Option<String>, DumpError> {
        text(&self.props()[field])
            .map(|value| {
                if value.len() > MAX_KEY_BYTES {
                    return Err(self.error(field, ObjectError::Invalid));
                }
                Ok(value.to_owned())
            })
            .transpose()
    }

    fn format(&self) -> &Value {
        let format = &self.value["info"]["params"]["Format"];
        format.as_array().map_or(format, |formats| {
            formats
                .iter()
                .find(|entry| entry.get("position").is_some())
                .or_else(|| formats.iter().find(|entry| entry.get("channels").is_some()))
                .unwrap_or(&Value::Null)
        })
    }

    fn channels(&self) -> Option<u32> {
        numeric(&self.format()["channels"])
            .filter(|&count| count > 0)
            .or_else(|| numeric(&self.props()["audio.channels"]).filter(|&count| count > 0))
    }

    fn rate(&self) -> Option<u32> {
        let format = &self.value["info"]["params"]["Format"];
        let rate = |entry: &Value| numeric(&entry["rate"]).filter(|&rate| rate != 0);
        format
            .as_array()
            .and_then(|formats| formats.iter().find_map(rate))
            .or_else(|| rate(format))
            .or_else(|| numeric(&self.props()["audio.rate"]).filter(|&rate| rate != 0))
    }

    fn positions(&self) -> Option<Vec<String>> {
        let props = self.props();
        let format = self.format();
        let active = format.get("position");
        let positions = active.or_else(|| props.get("audio.position"));
        let channel = text(&props["audio.channel"]).or_else(|| {
            text(&props["format.dsp"])
                .filter(|dsp| dsp.contains("mono audio"))
                .map(|_| "MONO")
        });
        let names: Vec<_> = match positions {
            Some(Value::Array(values)) => values.iter().map(text).collect::<Option<_>>()?,
            Some(Value::String(value)) => value
                .split(|c: char| c.is_ascii_whitespace() || matches!(c, '[' | ']' | ',' | '"'))
                .filter(|value| !value.is_empty())
                .collect(),
            Some(_) => return None,
            None => vec![channel?],
        };
        let count = format.get("channels").or_else(|| {
            if active.is_none() {
                props.get("audio.channels")
            } else {
                None
            }
        });
        if count.is_some_and(|value| numeric(value).map(|n| n as usize) != Some(names.len()))
            || names.is_empty()
            || names.len() > 64
        {
            return None;
        }
        let positions: Vec<_> = names.into_iter().map(str::to_ascii_uppercase).collect();
        let mut seen = HashSet::new();
        positions
            .iter()
            .all(|name| {
                name.len() <= 32
                    && !matches!(name.as_str(), "UNKNOWN" | "UNK" | "NA")
                    && seen.insert(name)
            })
            .then_some(positions)
    }

    fn name(&self, candidates: &[&str], fallback: &'static str) -> Result<String, DumpError> {
        candidates
            .iter()
            .find_map(|&key| text(&self.props()[key]))
            .filter(|key| key.len() <= MAX_KEY_BYTES)
            .map(str::to_owned)
            .ok_or_else(|| self.error(fallback, ObjectError::Invalid))
    }
}

fn numeric(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .or_else(|| value.as_str()?.parse().ok())
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn media(props: &Value) -> Media {
    match text(&props["media.type"]).or_else(|| text(&props["format.dsp"])) {
        Some(value) if value.eq_ignore_ascii_case("audio") || value.contains(" audio") => {
            Media::Audio
        }
        Some(value) if value.eq_ignore_ascii_case("midi") || value.contains("midi") => Media::Midi,
        Some(value) if value.eq_ignore_ascii_case("control") || value.contains("control") => {
            Media::Control
        }
        _ => Media::Unknown,
    }
}

impl Graph {
    /// Parse one bounded dump in O(input bytes + objects log objects) time and O(input bytes)
    /// space, counting map-key comparisons separately. Unknown object types and fields are ignored.
    pub fn parse(bytes: &[u8]) -> Result<Self, DumpError> {
        if bytes.len() > MAX_DUMP_BYTES {
            return Err(DumpError::TooLarge {
                limit: MAX_DUMP_BYTES,
            });
        }
        let values: Vec<Value> = serde_json::from_slice(bytes).map_err(|e| DumpError::Json {
            line: e.line(),
            column: e.column(),
            message: e.to_string(),
        })?;
        Self::from_objects(&values)
    }

    fn from_objects(values: &[Value]) -> Result<Self, DumpError> {
        for (index, value) in values.iter().enumerate() {
            let object = Object { index, value };
            if text(&value["type"]).is_none() {
                return Err(object.error("type", ObjectError::Invalid));
            }
        }
        let objects = |kind: &'static str| {
            values.iter().enumerate().filter_map(move |(index, value)| {
                (value["type"].as_str() == Some(kind)).then_some(Object { index, value })
            })
        };
        let mut graph = Self::default();
        let mut ids = HashSet::new();
        let mut node_ids = HashMap::new();
        let mut port_ids = HashMap::new();
        let mut check_id = |object: &Object<'_>| {
            let id = object.id("id", &object.value["id"])?;
            if !ids.insert(id) {
                return Err(object.error("id", ObjectError::Duplicate));
            }
            Ok(id)
        };
        let mut clients: HashMap<u32, Arc<str>> = HashMap::new();
        for object in objects("PipeWire:Interface:Client") {
            let id = check_id(&object)?;
            if let Some(name) = text(&object.props()["application.name"]) {
                clients.insert(id, Arc::from(name));
            }
        }

        let mut resolved = BTreeMap::<NodeKey, Vec<_>>::new();
        for object in objects("PipeWire:Interface:Node") {
            let id = check_id(&object)?;
            let key = NodeKey {
                name: object.identity_property("node.name")?,
                object_path: object.identity_property("object.path")?,
                application_name: object.identity_property("application.name")?,
            };
            if key.name.is_none() && key.object_path.is_none() {
                return Err(object.error("node.name", ObjectError::Invalid));
            }
            let props = object.props();
            let node = Node {
                description: text(&props["node.description"]).map(str::to_owned),
                media_name: text(&props["media.name"]).map(str::to_owned),
                media_class: text(&props["media.class"]).map(str::to_owned),
                sample_rate: object.rate(),
                owner: text(&props["application.name"])
                    .or_else(|| text(&props["node.owner"]))
                    .map(Arc::from)
                    .or_else(|| clients.get(&numeric(&props["client.id"])?).cloned()),
                source_kind: patch::SourceKind::from_props(props, &key),
                recall_capture: props["xyn.recall.capture"].as_bool() == Some(true)
                    || text(&props["xyn.recall.capture"]) == Some("true")
                    || key.name.as_deref().is_some_and(|name| {
                        name == "xyn.recall" || name.starts_with("xyn.recall.")
                    }),
            };
            resolved.entry(key).or_default().push((id, node));
        }
        let mut ambiguous_members = HashMap::new();
        for (key, members) in resolved {
            let ambiguous = members.len() > 1;
            for (id, node) in members {
                node_ids.insert(id, key.clone());
                if ambiguous {
                    ambiguous_members.insert(
                        id,
                        AmbiguousNode {
                            node,
                            ports: BTreeMap::new(),
                            connections: Vec::new(),
                        },
                    );
                } else {
                    graph.nodes.insert(key.clone(), node);
                }
            }
        }
        for object in objects("PipeWire:Interface:Port") {
            let id = check_id(&object)?;
            let props = object.props();
            let node_id = object.id("node.id", &props["node.id"])?;
            let node = node_ids
                .get(&node_id)
                .ok_or_else(|| object.error("node.id", ObjectError::MissingReference))?;
            let direction = match text(&object.value["info"]["direction"])
                .or_else(|| text(&props["port.direction"]))
            {
                Some("input" | "in") => Direction::Input,
                Some("output" | "out") => Direction::Output,
                _ => return Err(object.error("info.direction", ObjectError::Invalid)),
            };
            let key = PortKey {
                node: node.clone(),
                direction,
                name: object.name(&["port.alias", "object.path", "port.name"], "port.name")?,
            };
            let member = ambiguous_members.get_mut(&node_id);
            let parent = member
                .as_ref()
                .map_or_else(|| &graph.nodes[node], |member| &member.node);
            let port = Port {
                media: media(props),
                monitor: props["port.monitor"].as_bool() == Some(true)
                    || text(&props["port.monitor"]) == Some("true"),
                positions: object.positions(),
                channels: object.channels(),
                channel: text(&props["audio.channel"]).map(str::to_owned),
                sample_rate: object.rate().or(parent.sample_rate),
            };
            let ports = match member {
                Some(member) => &mut member.ports,
                None => &mut graph.ports,
            };
            if ports.insert(key.clone(), port).is_some() {
                return Err(object.error("port.name", ObjectError::Duplicate));
            }
            port_ids.insert(id, (key, node_id));
        }
        let mut observed = Vec::new();
        for object in objects("PipeWire:Interface:Link") {
            check_id(&object)?;
            let info = &object.value["info"];
            let endpoint = |field: &'static str, prop: &str, direction| {
                let raw = if info[field].is_null() {
                    &object.props()[prop]
                } else {
                    &info[field]
                };
                let id = object.id(field, raw)?;
                let key = port_ids
                    .get(&id)
                    .ok_or_else(|| object.error(field, ObjectError::MissingReference))?;
                if key.0.direction != direction {
                    return Err(object.error(field, ObjectError::Invalid));
                }
                Ok(key.clone())
            };
            let (output, output_id) =
                endpoint("output-port-id", "link.output.port", Direction::Output)?;
            let (input, input_id) = endpoint("input-port-id", "link.input.port", Direction::Input)?;
            let link = Link {
                state: text(&info["state"]).map(str::to_owned),
                delay_frames: None,
                channel_map: None,
            };
            let key = LinkKey { output, input };
            let out = ambiguous_members
                .contains_key(&output_id)
                .then_some(output_id);
            let input = ambiguous_members
                .contains_key(&input_id)
                .then_some(input_id);
            if out.is_some() || input.is_some() {
                for (member, own, peer) in [
                    (out, &key.output, &key.input),
                    (input, &key.input, &key.output),
                ] {
                    if let Some(member) = member {
                        ambiguous_members
                            .get_mut(&member)
                            .unwrap()
                            .connections
                            .push((own.clone(), peer.clone(), link.state.clone()));
                    }
                }
                observed.push((key, link, out, input));
            } else if graph.links.insert(key, link).is_some() {
                return Err(object.error("link endpoints", ObjectError::Duplicate));
            }
        }
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for (id, mut member) in ambiguous_members {
            member.connections.sort();
            groups
                .entry(node_ids[&id].clone())
                .or_default()
                .push((id, member));
        }
        let mut ranks = HashMap::new();
        for (key, mut members) in groups {
            members.sort_by(|a, b| a.1.cmp(&b.1));
            let mut canonical = Vec::new();
            let mut rank = 0;
            for (id, member) in members {
                if canonical.last().is_some_and(|other| other != &member) {
                    rank = canonical.len();
                }
                ranks.insert(id, rank);
                canonical.push(member);
            }
            graph.ambiguous_nodes.insert(key, canonical);
        }
        for (key, link, out, input) in observed {
            graph.member_edges.push((key.clone(), out, input));
            graph
                .ambiguous_links
                .entry(key)
                .or_default()
                .push(AmbiguousLink {
                    link,
                    output_member: out.map(|id| ranks[&id]),
                    input_member: input.map(|id| ranks[&id]),
                });
        }
        for observations in graph.ambiguous_links.values_mut() {
            observations.sort();
        }
        Ok(graph)
    }

    pub fn nodes(&self) -> &BTreeMap<NodeKey, Node> {
        &self.nodes
    }
    pub fn ports(&self) -> &BTreeMap<PortKey, Port> {
        &self.ports
    }
    pub fn links(&self) -> &BTreeMap<LinkKey, Link> {
        &self.links
    }

    pub fn ambiguous_nodes(&self) -> &BTreeMap<NodeKey, Vec<AmbiguousNode>> {
        &self.ambiguous_nodes
    }

    pub fn ambiguous_links(&self) -> &BTreeMap<LinkKey, Vec<AmbiguousLink>> {
        &self.ambiguous_links
    }

    /// O((old + new) log(old + new)) map comparisons. Results are sorted by stable key.
    pub fn diff(&self, next: &Self) -> GraphDiff {
        GraphDiff {
            nodes: changes(&self.nodes, &next.nodes),
            ports: changes(&self.ports, &next.ports),
            links: changes(&self.links, &next.links),
            ambiguous_nodes: changes(&self.ambiguous_nodes, &next.ambiguous_nodes),
            ambiguous_links: changes(&self.ambiguous_links, &next.ambiguous_links),
        }
    }

    fn typed_ports(&self, link: &LinkKey) -> Result<(&Port, &Port), LinkError> {
        if self.ambiguous_nodes.contains_key(&link.output.node)
            || self.ambiguous_nodes.contains_key(&link.input.node)
        {
            return Err(LinkError::AmbiguousNode);
        }
        let output = self.ports.get(&link.output).ok_or(LinkError::UnknownPort)?;
        let input = self.ports.get(&link.input).ok_or(LinkError::UnknownPort)?;
        if link.output.direction != Direction::Output || link.input.direction != Direction::Input {
            return Err(LinkError::WrongDirection);
        }
        if output.media == Media::Unknown || input.media == Media::Unknown {
            return Err(LinkError::UnknownMedia);
        }
        if output.media != input.media {
            return Err(LinkError::MediaMismatch);
        }
        Ok((output, input))
    }

    fn instantaneous_links(&self) -> impl Iterator<Item = (&LinkKey, Vertex<'_>, Vertex<'_>)> {
        self.links
            .iter()
            .filter_map(|(key, link)| {
                link.delay_frames.is_none().then_some((
                    key,
                    Vertex(&key.output.node, None),
                    Vertex(&key.input.node, None),
                ))
            })
            .chain(self.member_edges.iter().map(|(key, out, input)| {
                (
                    key,
                    Vertex(&key.output.node, *out),
                    Vertex(&key.input.node, *input),
                )
            }))
    }

    /// Validate a proposal without altering the graph. Cycle detection uses iterative
    /// node-level reachability, O(nodes + links) expected time and auxiliary space.
    pub fn validate_link(&self, link: &LinkKey) -> Result<(), LinkError> {
        self.typed_ports(link)?;
        if self.links.contains_key(link) {
            return Err(LinkError::AlreadyLinked);
        }

        let mut downstream = HashMap::<Vertex<'_>, Vec<Vertex<'_>>>::new();
        for (_, source, target) in self.instantaneous_links() {
            downstream.entry(source).or_default().push(target);
        }
        let mut visited = HashSet::new();
        let mut pending = vec![Vertex(&link.input.node, None)];
        while let Some(node) = pending.pop() {
            if node == Vertex(&link.output.node, None) {
                return Err(LinkError::FeedbackCycle);
            }
            if visited.insert(node)
                && let Some(edges) = downstream.get(&node)
            {
                pending.extend(edges.iter().copied());
            }
        }
        Ok(())
    }
}

fn changes<K: Ord + Clone, V: PartialEq>(old: &BTreeMap<K, V>, new: &BTreeMap<K, V>) -> Changes<K> {
    let added = new
        .keys()
        .filter(|key| !old.contains_key(*key))
        .cloned()
        .collect();
    let removed = old
        .keys()
        .filter(|key| !new.contains_key(*key))
        .cloned()
        .collect();
    let changed = new
        .iter()
        .filter(|(key, value)| old.get(*key).is_some_and(|before| before != *value))
        .map(|(key, _)| key.clone())
        .collect();
    Changes {
        added,
        removed,
        changed,
    }
}
