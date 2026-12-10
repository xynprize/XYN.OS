//! Read-only recording input selection from a live or replayed graph.

use std::collections::BTreeMap;

use crate::{Direction, Graph, Media, NodeKey, Port, PortKey, patch::SourceKind};

/// The port keys identify the source across PipeWire global ID changes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum InputSourceId {
    Mono(PortKey),
    StereoPair { left: PortKey, right: PortKey },
    StereoPort(PortKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecallConsent {
    OptIn,
    ExplicitGrant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputSource {
    pub id: InputSourceId,
    pub device_name: String,
    pub recall_consent: RecallConsent,
}

fn channels(port: &Port) -> usize {
    port.channels
        .map(|count| count as usize)
        .or_else(|| port.positions.as_ref().map(Vec::len))
        .unwrap_or(1)
}

fn unique_channel<'a>(ports: &[(&'a PortKey, &Port)], channel: &str) -> Option<&'a PortKey> {
    let mut matches = ports.iter().filter(|(_, port)| {
        channels(port) == 1
            && port
                .positions
                .as_ref()
                .and_then(|positions| positions.first())
                .map(String::as_str)
                .or(port.channel.as_deref())
                .is_some_and(|position| position.eq_ignore_ascii_case(channel))
    });
    let (first, _) = matches.next()?;
    matches.next().is_none().then_some(*first)
}

/// O(ports × (log nodes + log sources)), with O(ports) working space.
/// Returns uniquely addressable mono or stereo capture sources in stable
/// node and port order. This describes the applicable consent rule, without
/// collecting audio or looking up or issuing grants.
pub fn input_sources(graph: &Graph) -> Vec<InputSource> {
    let mut groups: BTreeMap<&NodeKey, Vec<_>> = BTreeMap::new();
    for (key, port) in graph.ports() {
        if key.direction != Direction::Output || port.media != Media::Audio || port.monitor {
            continue;
        }
        let class = graph.nodes()[&key.node].media_class.as_deref();
        if class.is_some_and(|class| {
            matches!(class, "Audio/Source" | "Audio/Duplex") || class.starts_with("Audio/Source/")
        }) {
            groups.entry(&key.node).or_default().push((key, port));
        }
    }
    let mut sources = Vec::new();
    for (node_key, ports) in groups {
        let node = &graph.nodes()[node_key];
        let device_name = node
            .description
            .as_deref()
            .or(node_key.name.as_deref())
            .or(node_key.object_path.as_deref())
            .expect("parsed NodeKey has a name or object path");
        let recall_consent = match node.source_kind {
            SourceKind::Known => RecallConsent::OptIn,
            SourceKind::Microphone | SourceKind::Communication | SourceKind::Unknown => {
                RecallConsent::ExplicitGrant
            }
        };
        let pair = unique_channel(&ports, "FL").zip(unique_channel(&ports, "FR"));
        for (key, port) in ports {
            let id = if let Some((left, right)) = pair
                && key == left
            {
                InputSourceId::StereoPair {
                    left: left.clone(),
                    right: right.clone(),
                }
            } else if pair.is_some_and(|(_, right)| key == right) {
                continue;
            } else {
                match channels(port) {
                    1 => InputSourceId::Mono(key.clone()),
                    2 => InputSourceId::StereoPort(key.clone()),
                    _ => continue,
                }
            };
            sources.push(InputSource {
                id,
                device_name: device_name.into(),
                recall_consent,
            });
        }
    }
    sources
}
