//! Incremental registry index and JSON-lines replay. A global ID is scoped to its
//! connection and may be reused after removal. Info events carry full info snapshots.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use serde_json::Value;

use crate::{DumpError, Graph, GraphDiff, MAX_DUMP_BYTES, NodeKey, Object, numeric, text};

#[derive(Debug, Clone)]
pub enum Event {
    Add(Value),
    Remove(u32),
    Info {
        id: u32,
        info: Value,
    },
    Param {
        id: u32,
        name: String,
        values: Value,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum EventError {
    TooLarge,
    Json { line: usize, column: usize },
    Shape { line: usize },
    Duplicate(u32),
    Missing(u32),
    Graph(DumpError),
}

impl Event {
    fn from_json(value: Value) -> Option<Self> {
        let id = || numeric(&value["id"]);
        Some(match text(&value["event"])? {
            "add" if value["object"].is_object() => Self::Add(value["object"].clone()),
            "remove" => Self::Remove(id()?),
            "info" if value["info"].is_object() => Self::Info {
                id: id()?,
                info: value["info"].clone(),
            },
            "param" => Self::Param {
                id: id()?,
                name: text(&value["name"])?.into(),
                values: value["values"].clone(),
            },
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Warning {
    PendingFull { id: u32 },
    ParentRemoved { id: u32 },
    DiscardedUpdate { id: u32 },
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Update {
    pub activated: Vec<u32>,
    pub changed: Vec<u32>,
    pub removed: Vec<u32>,
    pub warnings: Vec<Warning>,
}

#[derive(Debug, Clone)]
struct Record {
    value: Value,
    parents: Vec<u32>,
    optional: Vec<u32>,
    identity: Option<NodeKey>,
    missing: usize,
}

impl Record {
    fn new(value: Value) -> Result<(u32, Self), EventError> {
        let invalid = || EventError::Shape { line: 0 };
        let id = numeric(&value["id"]).ok_or_else(invalid)?;
        let info = &value["info"];
        let props = &info["props"];
        let mut parents = Vec::new();
        let mut optional = Vec::new();
        let mut identity = None;
        match text(&value["type"]).ok_or_else(invalid)? {
            "PipeWire:Interface:Node" => {
                optional.extend(numeric(&props["client.id"]));
                optional.extend(numeric(&props["device.id"]));
                let object = Object {
                    index: 0,
                    value: &value,
                };
                let field = |name| object.identity_property(name).map_err(EventError::Graph);
                let key = NodeKey {
                    name: field("node.name")?,
                    object_path: field("object.path")?,
                    application_name: field("application.name")?,
                };
                if key.name.is_none() && key.object_path.is_none() {
                    return Err(invalid());
                }
                identity = Some(key);
            }
            "PipeWire:Interface:Port" => {
                parents.push(numeric(&props["node.id"]).ok_or_else(invalid)?);
                let object = Object {
                    index: 0,
                    value: &value,
                };
                object
                    .name(&["port.alias", "object.path", "port.name"], "port.name")
                    .map_err(EventError::Graph)?;
                if !matches!(
                    text(&info["direction"]).or_else(|| text(&props["port.direction"])),
                    Some("input" | "output" | "in" | "out")
                ) {
                    return Err(invalid());
                }
            }
            "PipeWire:Interface:Link" => {
                for (key, fallback) in [
                    ("output-port-id", "link.output.port"),
                    ("input-port-id", "link.input.port"),
                ] {
                    parents.push(
                        numeric(&info[key])
                            .or_else(|| numeric(&props[fallback]))
                            .ok_or_else(invalid)?,
                    );
                }
            }
            _ => {}
        }
        parents.sort_unstable();
        parents.dedup();
        optional.sort_unstable();
        optional.dedup();
        Ok((
            id,
            Self {
                value,
                parents,
                optional,
                identity,
                missing: 0,
            },
        ))
    }

    fn references(&self) -> impl Iterator<Item = u32> + '_ {
        self.parents.iter().chain(&self.optional).copied()
    }
}

#[derive(Debug)]
pub struct Registry {
    records: HashMap<u32, Record>,
    children: HashMap<u32, HashSet<u32>>,
    related: HashMap<u32, HashSet<u32>>,
    identities: HashMap<NodeKey, HashSet<u32>>,
    pending: usize,
    pending_limit: usize,
    overflowed: u64,
    parent_removed: u64,
    discarded: BTreeSet<u32>,
}

impl Registry {
    pub fn new(pending_limit: usize) -> Self {
        Self {
            records: HashMap::new(),
            children: HashMap::new(),
            related: HashMap::new(),
            identities: HashMap::new(),
            pending: 0,
            pending_limit,
            overflowed: 0,
            parent_removed: 0,
            discarded: BTreeSet::new(),
        }
    }

    pub fn dropped(&self) -> u64 {
        self.overflowed.saturating_add(self.parent_removed)
    }
    pub fn overflowed(&self) -> u64 {
        self.overflowed
    }
    pub fn parent_removed(&self) -> u64 {
        self.parent_removed
    }

    fn discarded_update(&self, event: &Event) -> Option<Update> {
        match event {
            Event::Info { id, .. } | Event::Param { id, .. } if self.discarded.contains(id) => {
                Some(Update {
                    warnings: vec![Warning::DiscardedUpdate { id: *id }],
                    ..Update::default()
                })
            }
            _ => None,
        }
    }

    fn discard(&mut self, id: u32) {
        // Bound retained tombstones independently of the live object count.
        if self.discarded.len() >= 16_384 {
            self.discarded.pop_first();
        }
        self.discarded.insert(id);
    }

    pub fn pending(&self) -> usize {
        self.pending
    }

    pub fn object(&self, id: u32) -> Option<&Value> {
        self.records
            .get(&id)
            .filter(|r| r.missing == 0)
            .map(|r| &r.value)
    }

    /// Expected O(1). Stable identity of an active node.
    pub fn node_key(&self, id: u32) -> Option<&NodeKey> {
        self.records
            .get(&id)
            .filter(|record| record.missing == 0)?
            .identity
            .as_ref()
    }

    pub fn objects(&self) -> impl Iterator<Item = (u32, &Value)> {
        self.records
            .iter()
            .filter(|(_, r)| r.missing == 0)
            .map(|(&id, r)| (id, &r.value))
    }

    pub(crate) fn monitor_update(&mut self, value: Value) -> Result<(), EventError> {
        let id = numeric(&value["id"]).ok_or(EventError::Shape { line: 0 })?;
        let removal = ["info", "props"]
            .into_iter()
            .any(|key| value.get(key).is_some_and(Value::is_null));
        if removal {
            self.apply(Event::Remove(id))?;
        } else if self.records.contains_key(&id) {
            let (id, record, replace) = self.replacement(id, value)?;
            self.apply_prepared(id, record, replace);
        } else {
            self.apply(Event::Add(value))?;
        }
        Ok(())
    }

    pub(crate) fn monitor_within(&self, max_objects: usize) -> bool {
        if self.records.len() + self.discarded.len() > max_objects {
            return false;
        }
        let mut bytes = 0;
        self.records.values().all(|record| {
            bytes += record.value.to_string().len();
            bytes <= MAX_DUMP_BYTES
        })
    }

    /// O(1) amortized indexing per object, plus O(degree) across affected descendants
    /// when activating pending objects or removing a parent. Object metadata costs O(bytes).
    pub fn apply(&mut self, event: Event) -> Result<Update, EventError> {
        if let Some(update) = self.discarded_update(&event) {
            return Ok(update);
        }
        let (id, record, replace) = self.prepare(event)?;
        Ok(self.apply_prepared(id, record, replace))
    }

    /// Emit a stable-key diff over the affected registry components, rather than
    /// re-diffing unrelated components. Cost is O(S log S + metadata bytes), where
    /// S is the size of components connected by references or shared stable identity.
    pub fn apply_with_diff(&mut self, event: Event) -> Result<(Update, GraphDiff), EventError> {
        if let Some(update) = self.discarded_update(&event) {
            return Ok((update, Graph::default().diff(&Graph::default())));
        }
        let (id, record, replace) = self.prepare(event)?;
        let mut seeds = vec![id];
        if let Some(next) = &record {
            seeds.extend(next.references());
            if let Some(members) = next
                .identity
                .as_ref()
                .and_then(|key| self.identities.get(key))
            {
                seeds.extend(members);
            }
        }
        let before_ids = self.component(seeds);
        let before = self.project(before_ids.iter().copied())?;
        let backup: Vec<_> = before_ids
            .iter()
            .filter_map(|id| self.records.get(id).map(|record| (*id, record.clone())))
            .collect();
        let counts = (
            self.pending,
            self.overflowed,
            self.parent_removed,
            self.discarded.clone(),
        );
        let change = self.apply_prepared(id, record, replace);
        let after_ids = self.component(before_ids);
        match self.project(after_ids.iter().copied()) {
            Ok(after) => Ok((change, before.diff(&after))),
            Err(error) => {
                for id in after_ids {
                    if let Some(record) = self.records.remove(&id) {
                        self.unindex(id, &record);
                    }
                }
                for (id, record) in backup {
                    self.index(id, &record);
                    self.records.insert(id, record);
                }
                (
                    self.pending,
                    self.overflowed,
                    self.parent_removed,
                    self.discarded,
                ) = counts;
                Err(error)
            }
        }
    }

    fn prepare(&self, event: Event) -> Result<(u32, Option<Record>, bool), EventError> {
        match event {
            Event::Add(value) => {
                let (id, rec) = Record::new(value)?;
                if self.records.contains_key(&id) {
                    return Err(EventError::Duplicate(id));
                }
                Ok((id, Some(rec), false))
            }
            Event::Remove(id) => Ok((id, None, false)),
            Event::Info { id, info } => {
                let mut value = self
                    .records
                    .get(&id)
                    .ok_or(EventError::Missing(id))?
                    .value
                    .clone();
                if !info.is_object() {
                    return Err(EventError::Shape { line: 0 });
                }
                value["info"] = info;
                self.replacement(id, value)
            }
            Event::Param { id, name, values } => {
                let mut value = self
                    .records
                    .get(&id)
                    .ok_or(EventError::Missing(id))?
                    .value
                    .clone();
                if !value["info"].is_object() {
                    value["info"] = serde_json::json!({});
                }
                if !value["info"]["params"].is_object() {
                    value["info"]["params"] = serde_json::json!({});
                }
                value["info"]["params"][name] = values;
                self.replacement(id, value)
            }
        }
    }

    fn replacement(
        &self,
        id: u32,
        value: Value,
    ) -> Result<(u32, Option<Record>, bool), EventError> {
        let (_, next) = Record::new(value)?;
        if next.parents != self.records[&id].parents {
            return Err(EventError::Shape { line: 0 });
        }
        Ok((id, Some(next), true))
    }

    fn index(&mut self, id: u32, record: &Record) {
        for &p in &record.parents {
            self.children.entry(p).or_default().insert(id);
        }
        for p in record.references() {
            self.related.entry(p).or_default().insert(id);
        }
        if let Some(key) = &record.identity {
            self.identities.entry(key.clone()).or_default().insert(id);
        }
    }

    fn unindex(&mut self, id: u32, record: &Record) {
        for &p in &record.parents {
            remove_member(&mut self.children, &p, id);
        }
        for p in record.references() {
            remove_member(&mut self.related, &p, id);
        }
        if let Some(key) = &record.identity {
            remove_member(&mut self.identities, key, id);
        }
    }

    fn apply_prepared(&mut self, id: u32, record: Option<Record>, replace: bool) -> Update {
        self.discarded.remove(&id);
        let mut out = Update::default();
        if let Some(mut record) = record {
            if replace {
                let old = self.records.remove(&id).expect("checked replacement");
                self.unindex(id, &old);
                record.missing = old.missing;
                if old.missing == 0 && old.value != record.value {
                    out.changed.push(id);
                }
            } else {
                record.missing = record
                    .parents
                    .iter()
                    .filter(|&&parent| self.object(parent).is_none())
                    .count();
                if record.missing != 0 && self.pending == self.pending_limit {
                    self.overflowed = self.overflowed.saturating_add(1);
                    self.discard(id);
                    out.warnings.push(Warning::PendingFull { id });
                    return out;
                }
                self.pending += usize::from(record.missing != 0);
            }
            self.index(id, &record);
            let ready = record.missing == 0;
            self.records.insert(id, record);
            if ready && !replace {
                let mut activate = VecDeque::from([id]);
                while let Some(parent) = activate.pop_front() {
                    out.activated.push(parent);
                    for child in self.children.get(&parent).into_iter().flatten() {
                        let rec = self.records.get_mut(child).expect("indexed dependent");
                        if rec.missing != 0 {
                            rec.missing -= 1;
                            if rec.missing == 0 {
                                self.pending -= 1;
                                activate.push_back(*child);
                            }
                        }
                    }
                }
            }
        } else {
            let mut removed = vec![id];
            while let Some(target) = removed.pop() {
                if let Some(children) = self.children.remove(&target) {
                    removed.extend(children);
                }
                if let Some(rec) = self.records.remove(&target) {
                    self.unindex(target, &rec);
                    if rec.missing == 0 {
                        out.removed.push(target);
                    } else {
                        self.pending -= 1;
                        self.parent_removed = self.parent_removed.saturating_add(1);
                        self.discard(target);
                        out.warnings.push(Warning::ParentRemoved { id: target });
                    }
                }
            }
        }
        out
    }

    fn component(&self, roots: impl IntoIterator<Item = u32>) -> HashSet<u32> {
        let mut seen = HashSet::new();
        let mut todo: Vec<_> = roots.into_iter().collect();
        let mut identities = HashSet::new();
        while let Some(id) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(record) = self.records.get(&id) {
                todo.extend(record.references());
                if let Some(key) = &record.identity
                    && identities.insert(key)
                {
                    todo.extend(&self.identities[key]);
                }
            }
            todo.extend(self.related.get(&id).into_iter().flatten());
        }
        seen
    }

    fn project(&self, ids: impl Iterator<Item = u32>) -> Result<Graph, EventError> {
        let values: Vec<_> = ids.filter_map(|id| self.object(id).cloned()).collect();
        Graph::from_objects(&values).map_err(EventError::Graph)
    }

    /// Materialize a stable Trace snapshot from the active registry. O(S log S).
    pub fn snapshot(&self) -> Result<Graph, EventError> {
        self.project(self.records.keys().copied())
    }

    /// Read a complete JSON-lines log within the same byte bound as a pw-dump.
    pub fn replay(bytes: &[u8], pending_limit: usize) -> Result<Self, EventError> {
        let mut registry = Self::new(pending_limit);
        registry.apply_log(bytes)?;
        Ok(registry)
    }

    /// Apply a bounded JSON-lines log to the currently indexed objects.
    pub fn apply_log(&mut self, bytes: &[u8]) -> Result<(), EventError> {
        if bytes.len() > MAX_DUMP_BYTES {
            return Err(EventError::TooLarge);
        }
        for (i, bytes) in bytes.split(|&b| b == b'\n').enumerate() {
            if bytes.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let value = serde_json::from_slice(bytes).map_err(|e| EventError::Json {
                line: i + 1,
                column: e.column(),
            })?;
            let event = Event::from_json(value).ok_or(EventError::Shape { line: i + 1 })?;
            self.apply(event).map_err(|error| match error {
                EventError::Shape { .. } => EventError::Shape { line: i + 1 },
                error => error,
            })?;
        }
        Ok(())
    }
}

fn remove_member<K: std::hash::Hash + Eq>(map: &mut HashMap<K, HashSet<u32>>, key: &K, id: u32) {
    if let Some(ids) = map.get_mut(key) {
        ids.remove(&id);
        if ids.is_empty() {
            map.remove(key);
        }
    }
}
