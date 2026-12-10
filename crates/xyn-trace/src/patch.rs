//! Validate Patch edits against a Trace snapshot without touching PipeWire.

use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
};

use serde_json::Value;

use crate::{
    Direction, Graph, Link, LinkError, LinkKey, Media, NodeKey, Port, PortKey,
    topology::{Topology, reaches_source},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SourceKind {
    Known,
    Microphone,
    Communication,
    Unknown,
}

impl SourceKind {
    pub(crate) fn from_props(props: &Value, key: &NodeKey) -> Self {
        let is = |property: &str, value: &str| {
            props[property]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(value))
        };
        if is("media.role", "Communication")
            || is("media.role", "Phone")
            || is("xyn.source.kind", "Communication")
        {
            Self::Communication
        } else if is("device.form-factor", "microphone")
            || is("media.role", "Microphone")
            || is("xyn.source.kind", "Microphone")
            || key.name.as_deref().is_some_and(|name| {
                name.split(['.', '-', '_']).any(|part| {
                    part.eq_ignore_ascii_case("mic") || part.eq_ignore_ascii_case("microphone")
                })
            })
        {
            Self::Microphone
        } else if is("xyn.source.kind", "System")
            || is("xyn.source.kind", "Instrument")
            || ["Music", "Movie", "Game", "Notification"]
                .iter()
                .any(|role| is("media.role", role))
        {
            Self::Known
        } else {
            Self::Unknown
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChannelMap {
    /// Each input position selects the corresponding zero-based output index.
    Direct(Vec<usize>),
    DuplicateMono,
    /// Average the two stereo samples into one mono sample.
    AverageStereo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelError {
    UnknownOutputLayout,
    UnknownInputLayout,
    CountMismatch { output: usize, input: usize },
    PositionMismatch { missing_at_output: String },
    DownmixRequired,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkOptions {
    pub allow_downmix: bool,
    /// A positive frame delay the applying adapter must actually provide.
    pub delay_frames: Option<NonZeroU32>,
    /// Consent for this exact stable source into the Recall destination.
    pub consent: Option<NodeKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    Remove(LinkKey),
    Add { link: LinkKey, options: LinkOptions },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    Remove(LinkKey),
    Add { link: LinkKey, route: Link },
}

#[derive(Debug, PartialEq, Eq)]
pub enum PlanError {
    Route {
        link: Box<LinkKey>,
        reason: LinkError,
    },
    Channels {
        link: Box<LinkKey>,
        reason: ChannelError,
    },
    ConsentRequired {
        link: Box<LinkKey>,
        source: SourceKind,
    },
    ConflictingAdd {
        link: Box<LinkKey>,
    },
    /// Ordered output-to-input edges forming a closed path, including the closing edge.
    InstantaneousCycle {
        path: Vec<LinkKey>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum DestinationRefusal {
    Route(LinkError),
    Channels(ChannelError),
}

#[derive(Debug, PartialEq, Eq)]
pub enum DestinationStatus {
    Allowed,
    NeedsConsent(SourceKind),
    NeedsDelay,
    Refused(DestinationRefusal),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Destination {
    pub port: PortKey,
    pub status: DestinationStatus,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DestinationError {
    Source(LinkError),
    ExistingCycle { path: Vec<LinkKey> },
}

enum RouteProblem {
    Refused(DestinationRefusal),
    Consent(SourceKind),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Plan<'a> {
    base: &'a Graph,
    operations: Vec<Operation>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StaleSnapshot;

impl Plan<'_> {
    pub fn operations(&self) -> &[Operation] {
        &self.operations
    }

    /// O(snapshot size + operations log links). When ambiguous member edges
    /// exist, also recheck their actual topology in O(vertices + edges + operations log operations).
    /// Apply only to a matching snapshot with a valid instantaneous topology.
    pub fn apply_to(&self, graph: &mut Graph) -> Result<(), StaleSnapshot> {
        if graph != self.base {
            return Err(StaleSnapshot);
        }
        if !graph.member_edges.is_empty() {
            let removals = self
                .operations
                .iter()
                .filter_map(|operation| match operation {
                    Operation::Remove(link) => Some(link),
                    Operation::Add { .. } => None,
                })
                .collect();
            check_topology(graph, &self.operations, &removals).map_err(|_| StaleSnapshot)?;
        }
        for operation in &self.operations {
            match operation {
                Operation::Remove(link) => {
                    graph.links.remove(link);
                }
                Operation::Add { link, route } => {
                    graph.links.insert(link.clone(), route.clone());
                }
            }
        }
        Ok(())
    }
}

impl Graph {
    /// Validate a batch atomically. For B edits, V nodes and E existing links, setup
    /// takes O((B + E) log(B + E + V + 2) + V) expected time including map lookups
    /// and port checks (at most 64 channels each). One edit has O(V + E) cycle work
    /// in the worst case, including construction of the initial order. A forward edge
    /// costs O(1) for cycle checking. A backward edge costs O(interval length +
    /// outgoing edges of reached nodes) expected time, at worst
    /// O(V + E + B). The interval is updated in place between edits. Space is O(V + E + B).
    pub fn plan_patch(&self, edits: &[Edit]) -> Result<Plan<'_>, PlanError> {
        let mut removals = BTreeSet::new();
        let mut proposals = BTreeMap::new();
        for edit in edits {
            match edit {
                Edit::Remove(link) => {
                    if self.ambiguous_nodes.contains_key(&link.output.node)
                        || self.ambiguous_nodes.contains_key(&link.input.node)
                    {
                        return Err(PlanError::Route {
                            link: Box::new(link.clone()),
                            reason: LinkError::AmbiguousNode,
                        });
                    }
                    if self.links.contains_key(link) {
                        removals.insert(link);
                    }
                }
                Edit::Add { link, options } => {
                    proposals.entry(link).or_insert_with(Vec::new).push(options);
                }
            }
        }

        let mut operations = Vec::new();
        for link in &removals {
            operations.push(Operation::Remove((*link).clone()));
        }
        for (link, proposals) in proposals {
            if self.links.contains_key(link) && !removals.contains(link) {
                continue;
            }
            let options = proposals[0];
            if proposals.iter().any(|&other| other != options) {
                return Err(PlanError::ConflictingAdd {
                    link: Box::new(link.clone()),
                });
            }
            let channel_map = self.check_route(link, options).map_err(|error| {
                let link = Box::new(link.clone());
                match error {
                    RouteProblem::Refused(DestinationRefusal::Route(reason)) => {
                        PlanError::Route { link, reason }
                    }
                    RouteProblem::Refused(DestinationRefusal::Channels(reason)) => {
                        PlanError::Channels { link, reason }
                    }
                    RouteProblem::Consent(source) => PlanError::ConsentRequired { link, source },
                }
            })?;
            operations.push(Operation::Add {
                link: link.clone(),
                route: Link {
                    state: None,
                    delay_frames: options.delay_frames,
                    channel_map,
                },
            });
        }

        check_topology(self, &operations, &removals)?;
        Ok(Plan {
            base: self,
            operations,
        })
    }
    fn check_route(
        &self,
        link: &LinkKey,
        options: &LinkOptions,
    ) -> Result<Option<ChannelMap>, RouteProblem> {
        let (output, input) = self
            .typed_ports(link)
            .map_err(|reason| RouteProblem::Refused(DestinationRefusal::Route(reason)))?;
        let source = self.nodes[&link.output.node].source_kind;
        if self.nodes[&link.input.node].recall_capture
            && source != SourceKind::Known
            && options.consent.as_ref() != Some(&link.output.node)
        {
            return Err(RouteProblem::Consent(source));
        }
        if output.media == Media::Audio {
            channel_map(output, input, options.allow_downmix)
                .map(Some)
                .map_err(|reason| RouteProblem::Refused(DestinationRefusal::Channels(reason)))
        } else {
            Ok(None)
        }
    }

    /// O(V + E + P log(V + E + P + 2)) expected time and O(V + E + P) space for V vertices,
    /// E instantaneous links and P port observations. One graph traversal, then
    /// one bounded channel-layout check per stable candidate. Results use port-key order.
    pub fn patch_destinations(
        &self,
        output: &PortKey,
        options: &LinkOptions,
    ) -> Result<Vec<Destination>, DestinationError> {
        let error = DestinationError::Source;
        if self.ambiguous_nodes.contains_key(&output.node) {
            return Err(error(LinkError::AmbiguousNode));
        }
        let port = self
            .ports
            .get(output)
            .ok_or_else(|| error(LinkError::UnknownPort))?;
        if output.direction != Direction::Output {
            return Err(error(LinkError::WrongDirection));
        }
        if port.media == Media::Unknown {
            return Err(error(LinkError::UnknownMedia));
        }
        let reaches = reaches_source(self.nodes.keys(), self.instantaneous_links(), &output.node)
            .map_err(|err| match err {
            PlanError::InstantaneousCycle { path } => DestinationError::ExistingCycle { path },
            _ => unreachable!("topology initialization only reports existing cycles"),
        })?;
        let candidates: BTreeSet<_> = self
            .ports
            .keys()
            .chain(
                self.ambiguous_nodes
                    .values()
                    .flatten()
                    .flat_map(|node| node.ports.keys()),
            )
            .collect();
        Ok(candidates
            .into_iter()
            .map(|input| {
                let link = LinkKey {
                    output: output.clone(),
                    input: input.clone(),
                };
                let status = if self.links.contains_key(&link) {
                    DestinationStatus::Refused(DestinationRefusal::Route(LinkError::AlreadyLinked))
                } else {
                    match self.check_route(&link, options) {
                        Err(RouteProblem::Refused(reason)) => DestinationStatus::Refused(reason),
                        Err(RouteProblem::Consent(source)) => {
                            DestinationStatus::NeedsConsent(source)
                        }
                        Ok(_)
                            if options.delay_frames.is_none() && reaches.contains(&input.node) =>
                        {
                            DestinationStatus::NeedsDelay
                        }
                        Ok(_) => DestinationStatus::Allowed,
                    }
                };
                Destination {
                    port: link.input,
                    status,
                }
            })
            .collect())
    }
}

fn check_topology(
    graph: &Graph,
    operations: &[Operation],
    removals: &BTreeSet<&LinkKey>,
) -> Result<(), PlanError> {
    let mut topology = Topology::new(
        graph.nodes.keys(),
        graph
            .instantaneous_links()
            .filter(|(link, _, _)| !removals.contains(link)),
    )?;
    for operation in operations {
        if let Operation::Add { link, route } = operation
            && route.delay_frames.is_none()
        {
            topology.insert(link)?;
        }
    }
    Ok(())
}

fn channel_map(
    output: &Port,
    input: &Port,
    allow_downmix: bool,
) -> Result<ChannelMap, ChannelError> {
    let output = output
        .positions
        .as_deref()
        .ok_or(ChannelError::UnknownOutputLayout)?;
    let input = input
        .positions
        .as_deref()
        .ok_or(ChannelError::UnknownInputLayout)?;
    let mono = |positions: &[String]| positions == ["MONO"];
    let stereo = |positions: &[String]| positions == ["FL", "FR"] || positions == ["FR", "FL"];
    if mono(output) && stereo(input) {
        return Ok(ChannelMap::DuplicateMono);
    }
    if stereo(output) && mono(input) {
        return if allow_downmix {
            Ok(ChannelMap::AverageStereo)
        } else {
            Err(ChannelError::DownmixRequired)
        };
    }
    if output.len() != input.len() {
        return Err(ChannelError::CountMismatch {
            output: output.len(),
            input: input.len(),
        });
    }
    let indices = input
        .iter()
        .map(|position| {
            output
                .iter()
                .position(|candidate| candidate == position)
                .ok_or_else(|| ChannelError::PositionMismatch {
                    missing_at_output: position.clone(),
                })
        })
        .collect::<Result<_, _>>()?;
    Ok(ChannelMap::Direct(indices))
}
