use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RenderRange {
    #[default]
    Song,
    Loop,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderRequest {
    pub path: String,
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub range: RenderRange,
    #[serde(default)]
    pub tail_until_silent: bool,
    #[serde(default)]
    pub bypass_plugins: bool,
    #[serde(default)]
    pub allow_clip: bool,
    #[serde(default)]
    pub track_ids: Vec<String>,
    #[serde(default)]
    pub sampler_assets: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderCancel {
    pub job_id: u64,
}
