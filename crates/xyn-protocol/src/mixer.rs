use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BusKind {
    #[default]
    Bus,
    Return,
}

impl BusKind {
    pub fn is_default(&self) -> bool {
        *self == Self::Bus
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputMonitor {
    #[default]
    Off,
    Auto,
    On,
}

impl InputMonitor {
    pub fn is_default(&self) -> bool {
        *self == Self::Off
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MeterTap {
    PreFader,
    #[default]
    PostFader,
}

impl MeterTap {
    pub fn is_default(&self) -> bool {
        *self == Self::PostFader
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum TrackInput {
    Hardware { channels: [u16; 2] },
}

pub(crate) fn nullable_field<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(deserializer).map(Some)
}
