use std::{collections::BTreeSet, fmt, str::FromStr};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Read,
    Edit,
    Transport,
    Project,
}

impl fmt::Display for Capability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Read => "read",
            Self::Edit => "edit",
            Self::Transport => "transport",
            Self::Project => "project",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Capabilities(BTreeSet<Capability>);

impl Capabilities {
    pub fn full() -> Self {
        Self(BTreeSet::from([
            Capability::Read,
            Capability::Edit,
            Capability::Transport,
            Capability::Project,
        ]))
    }

    pub fn agent() -> Self {
        Self(BTreeSet::from([Capability::Read, Capability::Edit]))
    }

    pub fn allows(&self, capability: Capability) -> bool {
        self.0.contains(&capability)
    }

    pub fn first_addition(&self, current: &Self) -> Option<Capability> {
        self.0.difference(&current.0).next().copied()
    }
}

impl FromStr for Capabilities {
    type Err = String;

    fn from_str(source: &str) -> Result<Self, Self::Err> {
        let mut capabilities = BTreeSet::new();
        for name in source.split(',').filter(|_| !source.is_empty()) {
            let capability = match name {
                "read" => Capability::Read,
                "edit" => Capability::Edit,
                "transport" => Capability::Transport,
                "project" => Capability::Project,
                _ => return Err(format!("unknown capability {name:?}")),
            };
            if !capabilities.insert(capability) {
                return Err(format!("duplicate capability {name:?}"));
            }
        }
        Ok(Self(capabilities))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Restrict {
    pub capabilities: Capabilities,
}
