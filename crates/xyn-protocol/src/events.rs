use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Model,
    Transport,
    History,
    Project,
    Engine,
    Render,
    Meters,
    #[serde(rename = "record.take")]
    RecordTake,
    #[serde(rename = "record.warning")]
    RecordWarning,
    Resync,
    Shutdown,
}

pub const SUBSCRIBABLE_EVENT_KINDS: &[EventKind] = &[
    EventKind::Model,
    EventKind::Transport,
    EventKind::History,
    EventKind::Project,
    EventKind::Engine,
    EventKind::Render,
    EventKind::Meters,
    EventKind::RecordTake,
    EventKind::RecordWarning,
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Subscribe {
    pub from_sequence: Option<u64>,
    pub kinds: Option<Vec<EventKind>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meters_hz: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub sequence: u64,
    pub revision: u64,
    #[serde(rename = "type")]
    pub kind: EventKind,
    pub payload: Value,
}
