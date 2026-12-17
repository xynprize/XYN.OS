use std::collections::{BTreeMap, VecDeque};

use serde::Serialize;
use serde_json::{Value, json};
use xyn_model::GainDb;
use xyn_protocol::{Error, ErrorCode, InputPort, OutputPort, PluginInstance, SendAdd, SendSet};

use super::{
    Project, Track, TrackKind, destination_track, error, invalid, require_space, validate_id,
};

pub(crate) const DEFAULT_MASTER_ID: &str = "00000000-0000-0000-0000-000000000000";
const MAX_SENDS: usize = 512;

#[derive(Clone, Copy)]
enum EdgeKind<'a> {
    Main,
    Route(&'a str),
    Send(&'a str),
}

#[derive(Clone, Copy)]
struct Edge<'a> {
    from: &'a str,
    to: &'a str,
    inlet: Option<&'a str>,
    kind: EdgeKind<'a>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct TrackLatency {
    path_latency_samples: Option<u64>,
    output_latency_samples: u64,
    input_delay_samples: u64,
    master_delay_samples: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    main_output_delay_samples: Option<u64>,
}

#[derive(Default)]
struct Chain {
    samples: u64,
    inlets: BTreeMap<String, u64>,
    plugins: BTreeMap<String, u32>,
}

impl Project {
    pub(super) fn validate_source(&self, id: &str) -> Result<(), Error> {
        let track = self
            .tracks
            .get(id)
            .ok_or_else(|| error(ErrorCode::NotFound, "source track not found"))?;
        if track.kind == TrackKind::Master {
            return Err(invalid("the master track is the final output"));
        }
        Ok(())
    }

    /// O((tracks + routes + sends) log tracks) time and linear temporary space.
    pub(super) fn reject_cycle(
        &self,
        from: &str,
        to: &str,
        replaced_send: Option<&str>,
    ) -> Result<(), Error> {
        let mut adjacency = BTreeMap::<&str, Vec<&str>>::new();
        for edge in self.explicit_edges().chain(self.chosen_main_edges()) {
            if matches!(edge.kind, EdgeKind::Send(id) if Some(id) == replaced_send) {
                continue;
            }
            adjacency.entry(edge.from).or_default().push(edge.to);
        }
        let mut parent = BTreeMap::from([(to, None)]);
        let mut queue = VecDeque::from([to]);
        while let Some(track) = queue.pop_front() {
            if track == from {
                let mut cycle_path = Vec::new();
                let mut cursor = Some(track);
                while let Some(id) = cursor {
                    cycle_path.push(id.to_owned());
                    cursor = parent[id];
                }
                cycle_path.push(from.to_owned());
                cycle_path.reverse();
                let mut failure = invalid("mixer edge would introduce a track cycle");
                failure.cycle_path = cycle_path;
                return Err(failure);
            }
            for &next in adjacency.get(track).into_iter().flatten() {
                if let std::collections::btree_map::Entry::Vacant(entry) = parent.entry(next) {
                    entry.insert(Some(track));
                    queue.push_back(next);
                }
            }
        }
        Ok(())
    }

    fn validate_send(&self, send: &SendAdd, replace: bool) -> Result<(), Error> {
        self.validate_source(&send.source_track_id)?;
        let target = self
            .tracks
            .get(&send.target_bus_id)
            .ok_or_else(|| error(ErrorCode::NotFound, "send target not found"))?;
        if target.kind != TrackKind::Bus {
            return Err(invalid("send target must be a bus"));
        }
        GainDb::new(send.gain_db).map_err(|err| invalid(&err.to_string()))?;
        self.reject_cycle(
            &send.source_track_id,
            &send.target_bus_id,
            replace.then_some(send.send_id.as_str()),
        )
    }

    /// O((tracks + routes + sends) log tracks), dominated by cycle validation.
    pub(super) fn add_send(&mut self, send: &SendAdd) -> Result<(), Error> {
        validate_id(&send.send_id)?;
        require_space(self.sends.len(), MAX_SENDS)?;
        if self.sends.contains_key(&send.send_id) {
            return Err(invalid("send ID already exists"));
        }
        self.validate_send(send, false)?;
        self.sends.insert(send.send_id.clone(), send.clone());
        Ok(())
    }

    /// O(log sends), plus graph validation when the destination changes.
    pub(super) fn set_send(&mut self, args: &SendSet) -> Result<(), Error> {
        if args.target_bus_id.is_none() && args.tap.is_none() && args.gain_db.is_none() {
            return Err(invalid("supply targetBusId, tap or gainDb"));
        }
        let mut send = self
            .sends
            .get(&args.send_id)
            .ok_or_else(|| error(ErrorCode::NotFound, "send not found"))?
            .clone();
        if let Some(bus) = &args.target_bus_id {
            send.target_bus_id.clone_from(bus);
            self.validate_send(&send, true)?;
        }
        if let Some(tap) = args.tap {
            send.tap = tap;
        }
        if let Some(gain) = args.gain_db {
            send.gain_db = GainDb::new(gain)
                .map_err(|err| invalid(&err.to_string()))?
                .db();
        }
        self.sends.insert(args.send_id.clone(), send);
        Ok(())
    }

    fn explicit_edges(&self) -> impl Iterator<Item = Edge<'_>> {
        self.routes
            .values()
            .filter_map(|route| {
                let OutputPort::Track { track_id, .. } = &route.source else {
                    return None;
                };
                Some(Edge {
                    from: track_id,
                    to: destination_track(&route.destination),
                    inlet: inlet(&route.destination),
                    kind: EdgeKind::Route(&route.route_id),
                })
            })
            .chain(self.sends.values().map(|send| Edge {
                from: &send.source_track_id,
                to: &send.target_bus_id,
                inlet: None,
                kind: EdgeKind::Send(&send.send_id),
            }))
    }

    /// O(tracks). An explicit main-output choice is independent of channel routes.
    fn chosen_main_edges(&self) -> impl Iterator<Item = Edge<'_>> {
        let master = self.master_track_id();
        self.tracks.iter().filter_map(move |(id, track)| {
            self.main_target(track, master).map(|target| Edge {
                from: id,
                to: target,
                inlet: None,
                kind: EdgeKind::Main,
            })
        })
    }

    /// Compute the critical path and per-edge alignment in O((tracks + edges)
    /// log tracks + (effects + edges) log effects) time and linear space.
    /// The caller supplies engine latency from the control thread only.
    pub(crate) fn mixer_latency(&self, mut latency: impl FnMut(&PluginInstance) -> u32) -> Value {
        let master = self.master_track_id();
        let chains: BTreeMap<_, _> = self
            .tracks
            .iter()
            .map(|(id, track)| (id.as_str(), chain(id, track, &mut latency)))
            .collect();
        let mut edges: Vec<_> = self
            .explicit_edges()
            .chain(self.chosen_main_edges())
            .collect();
        let main_outputs: std::collections::BTreeSet<_> = self
            .routes
            .values()
            .filter_map(|route| match (&route.source, &route.destination) {
                (
                    OutputPort::Track { track_id, .. },
                    InputPort::Track { .. } | InputPort::Plugin { .. },
                ) => Some(track_id.as_str()),
                _ => None,
            })
            .collect();
        edges.extend(
            chains
                .keys()
                .copied()
                .filter(|&id| {
                    id != master
                        && self.tracks[id].main_output.is_none()
                        && !main_outputs.contains(id)
                })
                .map(|id| Edge {
                    from: id,
                    to: master,
                    inlet: None,
                    kind: EdgeKind::Main,
                }),
        );
        let mut inputs: BTreeMap<_, Vec<_>> = chains.keys().map(|&id| (id, Vec::new())).collect();
        let mut outputs = inputs.clone();
        for edge in &edges {
            inputs.get_mut(edge.to).unwrap().push(*edge);
            outputs.get_mut(edge.from).unwrap().push(*edge);
        }
        let mut remaining: BTreeMap<_, _> = inputs
            .iter()
            .map(|(&id, edges)| (id, edges.len()))
            .collect();
        let mut ready: VecDeque<_> = remaining
            .iter()
            .filter_map(|(&id, &n)| (n == 0).then_some(id))
            .collect();
        let mut order = Vec::with_capacity(chains.len());
        let mut tracks = BTreeMap::<&str, TrackLatency>::new();
        let mut route_delays = BTreeMap::new();
        let mut send_delays = BTreeMap::new();
        while let Some(id) = ready.pop_front() {
            order.push(id);
            let chain = &chains[id];
            let input_delay = inputs[id]
                .iter()
                .map(|edge| {
                    tracks[edge.from]
                        .output_latency_samples
                        .saturating_sub(offset(chain, edge.inlet))
                })
                .max()
                .unwrap_or(0);
            for edge in &inputs[id] {
                let delay = input_delay + offset(chain, edge.inlet)
                    - tracks[edge.from].output_latency_samples;
                match edge.kind {
                    EdgeKind::Main => {
                        let track = tracks.get_mut(edge.from).unwrap();
                        if edge.to == master {
                            track.master_delay_samples = Some(delay);
                        } else {
                            track.main_output_delay_samples = Some(delay);
                        }
                    }
                    EdgeKind::Route(route) => {
                        route_delays.insert(route, delay);
                    }
                    EdgeKind::Send(send) => {
                        send_delays.insert(send, delay);
                    }
                }
            }
            tracks.insert(
                id,
                TrackLatency {
                    input_delay_samples: input_delay,
                    output_latency_samples: input_delay + chain.samples,
                    ..TrackLatency::default()
                },
            );
            for edge in &outputs[id] {
                let count = remaining.get_mut(edge.to).unwrap();
                *count -= 1;
                if *count == 0 {
                    ready.push_back(edge.to);
                }
            }
        }
        debug_assert_eq!(order.len(), chains.len());
        let solo_audible = self.solo_audible(&order, &outputs);
        for id in order.into_iter().rev() {
            let tail = if id == master {
                Some(0)
            } else {
                outputs[id]
                    .iter()
                    .filter_map(|edge| {
                        tracks[edge.to]
                            .path_latency_samples
                            .map(|path| path - offset(&chains[edge.to], edge.inlet))
                    })
                    .max()
            };
            tracks.get_mut(id).unwrap().path_latency_samples =
                tail.map(|samples| samples + chains[id].samples);
        }
        for route in self.routes.values() {
            if matches!(route.source, OutputPort::Device { .. }) {
                let to = destination_track(&route.destination);
                let delay =
                    tracks[to].input_delay_samples + offset(&chains[to], inlet(&route.destination));
                route_delays.insert(&route.route_id, delay);
            }
        }
        let plugins: BTreeMap<_, _> = chains
            .into_values()
            .flat_map(|chain| chain.plugins)
            .collect();
        let mut result = json!({"masterTrackId":master,"tracks":tracks,"pluginLatencySamples":plugins,
            "routeDelaySamples":route_delays,"sendDelaySamples":send_delays});
        if let Some(audible) = solo_audible {
            result["soloAudible"] = json!(audible);
        }
        result
    }

    /// O((tracks + edges) log tracks). Soloed buses open upstream
    /// contributors. Solo-safe buses keep their downstream path open
    /// without opening unrelated upstream sources.
    fn solo_audible<'a>(
        &'a self,
        order: &[&'a str],
        outputs: &BTreeMap<&str, Vec<Edge<'a>>>,
    ) -> Option<Vec<&'a str>> {
        use std::collections::BTreeSet;
        let mut upstream: BTreeSet<_> = self
            .tracks
            .iter()
            .filter_map(|(id, track)| track.solo.then_some(id.as_str()))
            .collect();
        if upstream.is_empty() {
            return None;
        }
        let mut downstream = upstream.clone();
        downstream.extend(
            self.tracks
                .iter()
                .filter_map(|(id, track)| track.solo_safe.then_some(id.as_str())),
        );
        for &id in order {
            if downstream.contains(id) && !self.tracks[id].muted {
                downstream.extend(outputs[id].iter().map(|edge| edge.to));
            }
        }
        for &id in order.iter().rev() {
            if outputs[id]
                .iter()
                .any(|edge| upstream.contains(edge.to) && !self.tracks[edge.to].muted)
            {
                upstream.insert(id);
            }
        }
        Some(
            self.tracks
                .iter()
                .filter_map(|(id, track)| {
                    (!track.muted
                        && (upstream.contains(id.as_str()) || downstream.contains(id.as_str())))
                    .then_some(id.as_str())
                })
                .collect(),
        )
    }
}

fn chain(id: &str, track: &Track, latency: &mut impl FnMut(&PluginInstance) -> u32) -> Chain {
    let mut chain = Chain::default();
    for instance in &track.effect_chain {
        chain.inlets.insert(instance.clone(), chain.samples);
        let samples =
            if track.fx_off || track.effects[instance].bypass || track.effects[instance].mix == 0.0
            {
                0
            } else {
                latency(&PluginInstance {
                    track_id: id.into(),
                    instance_id: instance.clone(),
                })
            };
        chain.plugins.insert(instance.clone(), samples);
        chain.samples += u64::from(samples);
    }
    chain
}

fn inlet(port: &InputPort) -> Option<&str> {
    match port {
        InputPort::Track { .. } => None,
        InputPort::Plugin { instance_id, .. } | InputPort::Sidechain { instance_id, .. } => {
            Some(instance_id)
        }
    }
}

fn offset(chain: &Chain, inlet: Option<&str>) -> u64 {
    inlet.map_or(0, |id| chain.inlets[id])
}
