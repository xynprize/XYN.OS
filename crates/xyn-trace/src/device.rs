//! Device hotplug decisions derived from the registry and its stable Trace graph.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    Graph, LinkKey, NodeKey,
    events::Registry,
    numeric,
    patch::{Operation, Plan, StaleSnapshot},
    text,
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum HardwareId {
    Serial(String),
    BusPath(String),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeviceKey {
    pub hardware: HardwareId,
    pub vendor: Option<String>,
    pub product: Option<String>,
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Idle,
    Playing,
    Recording,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisruptiveChange {
    SampleRate(u32),
    BufferFrames(u32),
    ReconfigureRoutes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Recording,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    HoldOutput {
        device: DeviceKey,
        streams: BTreeSet<NodeKey>,
        outputs: BTreeSet<LinkKey>,
    },
    Restore {
        device: DeviceKey,
        routes: BTreeSet<LinkKey>,
    },
    ConsentRequired {
        device: DeviceKey,
        previous: DeviceKey,
        routes: BTreeSet<LinkKey>,
    },
    Deferred {
        device: DeviceKey,
        change: DisruptiveChange,
        reason: Reason,
    },
    Configure {
        device: DeviceKey,
        change: DisruptiveChange,
    },
}

#[derive(Debug, Clone, Default)]
struct Routes {
    streams: BTreeSet<NodeKey>,
    all: BTreeSet<LinkKey>,
    feeding: BTreeSet<LinkKey>,
}

#[derive(Debug, Clone)]
struct Device {
    name: Option<String>,
    routes: Routes,
}

#[derive(Debug, Default)]
pub struct DevicePolicy {
    present: BTreeMap<DeviceKey, Device>,
    saved: BTreeMap<DeviceKey, Device>,
    auto_restore: BTreeSet<DeviceKey>,
    deferred_restore: BTreeSet<DeviceKey>,
    offered: BTreeSet<(DeviceKey, DeviceKey, LinkKey)>,
}

impl DevicePolicy {
    /// O(log configured devices). The default requires consent.
    pub fn set_auto_restore(&mut self, key: DeviceKey, enabled: bool) {
        if enabled {
            self.auto_restore.insert(key);
        } else {
            self.auto_restore.remove(&key);
        }
    }

    /// Forget an explicitly disconnected route rather than remembering it at unplug.
    pub fn forget_route(&mut self, link: &LinkKey) {
        for device in self.present.values_mut().chain(self.saved.values_mut()) {
            device.routes.all.remove(link);
            device.routes.feeding.remove(link);
            device.routes.streams = device
                .routes
                .all
                .iter()
                .flat_map(|link| [link.output.node.clone(), link.input.node.clone()])
                .collect();
        }
        self.offered.retain(|(_, _, route)| route != link);
    }

    /// Apply an explicit user patch and remove any deleted routes from hotplug
    /// history. Costs one plan application plus O(removed routes × remembered routes).
    /// Hardware and registry teardown should continue through observe.
    pub fn apply_user_patch(
        &mut self,
        plan: &Plan<'_>,
        graph: &mut Graph,
    ) -> Result<(), StaleSnapshot> {
        plan.apply_to(graph)?;
        for operation in plan.operations() {
            if let Operation::Remove(link) = operation
                && !graph.links().contains_key(link)
            {
                self.forget_route(link);
            }
        }
        Ok(())
    }

    /// Decide a disruptive change without touching the device. O(1).
    pub fn configure(
        device: DeviceKey,
        change: DisruptiveChange,
        transport: Transport,
    ) -> Decision {
        if transport == Transport::Recording {
            Decision::Deferred {
                device,
                change,
                reason: Reason::Recording,
            }
        } else {
            Decision::Configure { device, change }
        }
    }

    /// Call after a registry event. O((objects + routes + remembered routes) log total)
    /// using ordered identity and route sets. Consecutive observations are idempotent.
    pub fn observe(
        &mut self,
        registry: &Registry,
        graph: &Graph,
        transport: Transport,
    ) -> Vec<Decision> {
        let mut by_id = BTreeMap::new();
        let mut current = BTreeMap::new();
        for (id, raw) in registry.objects() {
            if raw["type"] != "PipeWire:Interface:Device" {
                continue;
            }
            let props = &raw["info"]["props"];
            let read = |name: &str| text(&props[name]).map(str::to_owned);
            let serial =
                read("device.serial").filter(|serial| serial != "0" && serial != "unknown");
            let bus = read("device.bus-path").or_else(|| read("device.bus_path"));
            let Some(hardware) = serial
                .map(HardwareId::Serial)
                .or_else(|| bus.map(HardwareId::BusPath))
            else {
                continue;
            };
            let key = DeviceKey {
                hardware,
                vendor: read("device.vendor.id"),
                product: read("device.product.id"),
                profile: read("device.profile.name").or_else(|| read("card.profile.device")),
            };
            by_id.insert(id, key.clone());
            current.insert(
                key,
                Device {
                    name: read("device.name"),
                    routes: Routes::default(),
                },
            );
        }
        let node_devices: BTreeMap<_, _> = registry
            .objects()
            .filter_map(|(id, raw)| {
                let node = registry.node_key(id)?;
                if !graph.nodes().contains_key(node) {
                    return None;
                }
                let device = numeric(&raw["info"]["props"]["device.id"])?;
                Some((node, by_id.get(&device)?))
            })
            .collect();
        for link in graph.links().keys() {
            for node in [&link.output.node, &link.input.node] {
                if let Some(key) = node_devices.get(node) {
                    let routes = &mut current.get_mut(*key).expect("observed device").routes;
                    routes.all.insert(link.clone());
                    routes
                        .streams
                        .extend([link.output.node.clone(), link.input.node.clone()]);
                    if node == &link.input.node {
                        routes.feeding.insert(link.clone());
                    }
                }
            }
        }

        let mut decisions = Vec::new();
        for (key, device) in &self.present {
            if current.contains_key(key) {
                continue;
            }
            self.deferred_restore.remove(key);
            let saved = self
                .saved
                .entry(key.clone())
                .or_insert_with(|| device.clone());
            saved.routes.all.extend(device.routes.all.iter().cloned());
            saved
                .routes
                .streams
                .extend(device.routes.streams.iter().cloned());
            saved
                .routes
                .feeding
                .extend(device.routes.feeding.iter().cloned());
            decisions.push(Decision::HoldOutput {
                device: key.clone(),
                streams: saved.routes.streams.clone(),
                outputs: saved.routes.feeding.clone(),
            });
            if transport == Transport::Recording {
                decisions.push(Self::configure(
                    key.clone(),
                    DisruptiveChange::ReconfigureRoutes,
                    transport,
                ));
            }
        }
        self.offered
            .retain(|(device, _, _)| current.contains_key(device));
        for (key, device) in &current {
            for (previous, saved) in &self.saved {
                let same = previous == key;
                if !same
                    && (device.name.is_none()
                        || device.name != saved.name
                        || current.contains_key(previous))
                {
                    continue;
                }
                let routes: BTreeSet<_> = saved
                    .routes
                    .all
                    .iter()
                    .filter(|link| {
                        let device_end = if saved.routes.feeding.contains(*link) {
                            &link.input
                        } else {
                            &link.output
                        };
                        graph.ports().contains_key(&link.output)
                            && graph.ports().contains_key(&link.input)
                            && node_devices
                                .get(&device_end.node)
                                .is_some_and(|bound| *bound == key)
                            && !graph.links().contains_key(*link)
                            && !self.offered.contains(&(
                                key.clone(),
                                previous.clone(),
                                (*link).clone(),
                            ))
                    })
                    .cloned()
                    .collect();
                if routes.is_empty() {
                    continue;
                }
                if same && self.auto_restore.contains(key) && transport == Transport::Recording {
                    if self.deferred_restore.insert(key.clone()) {
                        decisions.push(Self::configure(
                            key.clone(),
                            DisruptiveChange::ReconfigureRoutes,
                            transport,
                        ));
                    }
                    continue;
                }
                self.deferred_restore.remove(key);
                self.offered.extend(
                    routes
                        .iter()
                        .cloned()
                        .map(|link| (key.clone(), previous.clone(), link)),
                );
                if same && self.auto_restore.contains(key) {
                    decisions.push(Decision::Restore {
                        device: key.clone(),
                        routes,
                    });
                } else {
                    decisions.push(Decision::ConsentRequired {
                        device: key.clone(),
                        previous: previous.clone(),
                        routes,
                    });
                }
            }
        }
        self.saved.retain(|key, saved| {
            !current
                .get(key)
                .is_some_and(|device| saved.routes.all.is_subset(&device.routes.all))
        });
        for (key, device) in &mut current {
            if let Some(previous) = self.present.get(key) {
                device
                    .routes
                    .all
                    .extend(previous.routes.all.iter().cloned());
                device
                    .routes
                    .feeding
                    .extend(previous.routes.feeding.iter().cloned());
                device
                    .routes
                    .streams
                    .extend(previous.routes.streams.iter().cloned());
            }
        }
        self.present = current;
        decisions
    }
}
