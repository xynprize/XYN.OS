//! Offline A/B swap decisions for a dedicated Plugin Lab workspace.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::{BuildHash, Registry};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fixture {
    pub id: String,
    pub hash: [u8; 32],
}

#[derive(Debug)]
pub struct Config {
    pub session_id: String,
    pub workspace: PathBuf,
    pub fixtures: Vec<Fixture>,
    pub a: BuildHash,
    pub b: BuildHash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Side {
    A,
    B,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Stopped,
    Playing { bar: u64, at_boundary: bool },
    Recording,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Boundary {
    Stopped,
    Bar(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum ParameterValue {
    Float(f64),
    Integer(i64),
    Toggle(bool),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParameterSpec {
    Float { min: f64, max: f64, default: f64 },
    Integer { min: i64, max: i64, default: i64 },
    Toggle { default: bool },
}

pub type Schema = BTreeMap<String, ParameterSpec>;
pub type State = BTreeMap<String, ParameterValue>;

#[derive(Debug)]
pub struct SwapRequest<'a> {
    pub from: Side,
    pub loaded: &'a Schema,
    pub destination: &'a Schema,
    pub values: &'a State,
    pub confirm_carry: bool,
    pub level_match: LevelMatch,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize)]
pub struct LevelMatch {
    pub enabled: bool,
    pub measured_gain_db: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Difference {
    MissingFromLoaded,
    MissingFromDestination,
    Type,
    Range,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParameterDifference {
    pub id: String,
    pub reason: Difference,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum StateTransfer {
    Carried,
    Defaults,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Operation {
    Unload { build: BuildHash },
    LoadFreshWorker { build: BuildHash, parameters: State },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    pub boundary: Boundary,
    pub operations: [Operation; 2],
    pub transfer: StateTransfer,
    pub differences: Vec<ParameterDifference>,
    pub level_match: LevelMatch,
}

impl Plan {
    /// O(1). The adapter rechecks this immediately before unloading.
    pub fn valid_at(&self, transport: Transport) -> bool {
        match (self.boundary, transport) {
            (Boundary::Stopped, Transport::Stopped) => true,
            (
                Boundary::Bar(target),
                Transport::Playing {
                    bar,
                    at_boundary: true,
                },
            ) => bar == target,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Deferral {
    Recording,
    NextBar(u64),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Decision {
    Deferred(Deferral),
    Ready(Box<Plan>),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TimedDecision {
    pub tick: u64,
    pub decision: Decision,
}

#[derive(Debug, Serialize)]
pub struct Report<'a> {
    pub session_id: &'a str,
    pub a: BuildHash,
    pub b: BuildHash,
    pub fixtures: &'a [Fixture],
    pub decisions: &'a [TimedDecision],
    pub reported_at: u64,
}

impl Report<'_> {
    /// Serialize the report in O(output bytes).
    pub fn json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

#[derive(Debug)]
pub enum Error {
    Workspace(std::io::Error),
    ProductionWorkspace,
    SameBuild,
    UnknownBuild(BuildHash),
    InvalidFixture,
    InvalidSessionId,
    InvalidSchema(String),
    InvalidState(String),
    InvalidGain,
    ClockReversed,
    BarOverflow,
}

#[derive(Debug)]
pub struct Session {
    config: Config,
    decisions: Vec<TimedDecision>,
    tick: u64,
}

impl Session {
    /// Validate both registry lookups, workspace separation and fixture identities.
    /// O(log builds + fixtures log fixtures), plus path resolution.
    pub fn new(
        mut config: Config,
        production: &Path,
        registry: &Registry,
        tick: u64,
    ) -> Result<Self, Error> {
        if config.a == config.b {
            return Err(Error::SameBuild);
        }
        for hash in [config.a, config.b] {
            if registry.by_hash(&hash).is_none() {
                return Err(Error::UnknownBuild(hash));
            }
        }
        if !crate::label(&config.session_id) {
            return Err(Error::InvalidSessionId);
        }
        let mut seen = BTreeSet::new();
        if config.fixtures.is_empty()
            || config
                .fixtures
                .iter()
                .any(|f| !crate::label(&f.id) || !seen.insert(&f.id))
        {
            return Err(Error::InvalidFixture);
        }
        // Canonicalization detects aliases. Always operate on the canonical test path.
        let workspace = config.workspace.canonicalize().map_err(Error::Workspace)?;
        let production = production.canonicalize().map_err(Error::Workspace)?;
        if !workspace.is_dir() {
            return Err(Error::Workspace(std::io::Error::new(
                std::io::ErrorKind::NotADirectory,
                "test workspace",
            )));
        }
        if production.starts_with(&workspace) || workspace.starts_with(&production) {
            return Err(Error::ProductionWorkspace);
        }
        config.workspace = workspace;
        Ok(Self {
            config,
            decisions: Vec::new(),
            tick,
        })
    }

    pub fn workspace(&self) -> &Path {
        &self.config.workspace
    }

    /// O(parameters log parameters) to check compatibility and build a copied state.
    /// Deferrals do O(1) work and must be reevaluated with the adapter's next position.
    pub fn request(
        &mut self,
        transport: Transport,
        request: &SwapRequest<'_>,
        tick: u64,
    ) -> Result<Decision, Error> {
        if tick < self.tick {
            return Err(Error::ClockReversed);
        }
        let decision = match transport {
            Transport::Recording => Decision::Deferred(Deferral::Recording),
            Transport::Playing {
                bar,
                at_boundary: false,
            } => Decision::Deferred(Deferral::NextBar(
                bar.checked_add(1).ok_or(Error::BarOverflow)?,
            )),
            Transport::Stopped => self.plan(Boundary::Stopped, request)?,
            Transport::Playing {
                bar,
                at_boundary: true,
            } => self.plan(Boundary::Bar(bar), request)?,
        };
        self.tick = tick;
        self.decisions.push(TimedDecision {
            tick,
            decision: decision.clone(),
        });
        Ok(decision)
    }

    fn plan(&self, boundary: Boundary, request: &SwapRequest<'_>) -> Result<Decision, Error> {
        let (unload, load) = match request.from {
            Side::A => (self.config.a, self.config.b),
            Side::B => (self.config.b, self.config.a),
        };
        let mut defaults = State::new();
        for (id, spec) in request.destination {
            defaults.insert(id.clone(), spec.default_for(id)?);
        }
        for (id, spec) in request.loaded {
            spec.default_for(id)?;
            if !request
                .values
                .get(id)
                .is_some_and(|value| spec.accepts(*value))
            {
                return Err(Error::InvalidState(id.clone()));
            }
        }
        if let Some(id) = request
            .values
            .keys()
            .find(|id| !request.loaded.contains_key(*id))
        {
            return Err(Error::InvalidState(id.clone()));
        }
        let ids: BTreeSet<_> = request
            .loaded
            .keys()
            .chain(request.destination.keys())
            .collect();
        let differences: Vec<_> = ids
            .into_iter()
            .filter_map(|id| {
                let reason = match (request.loaded.get(id), request.destination.get(id)) {
                    (Some(left), Some(right)) => left.difference(right)?,
                    (None, Some(_)) => Difference::MissingFromLoaded,
                    (Some(_), None) => Difference::MissingFromDestination,
                    (None, None) => unreachable!("union of schema IDs"),
                };
                Some(ParameterDifference {
                    id: id.clone(),
                    reason,
                })
            })
            .collect();
        let (transfer, parameters) = if request.confirm_carry && differences.is_empty() {
            (StateTransfer::Carried, request.values.clone())
        } else {
            (StateTransfer::Defaults, defaults)
        };
        let level_match = request.level_match;
        if level_match
            .measured_gain_db
            .is_some_and(|db| !db.is_finite() || !level_match.enabled)
        {
            return Err(Error::InvalidGain);
        }
        Ok(Decision::Ready(Box::new(Plan {
            boundary,
            operations: [
                Operation::Unload { build: unload },
                Operation::LoadFreshWorker {
                    build: load,
                    parameters,
                },
            ],
            transfer,
            differences,
            level_match,
        })))
    }

    /// O(1). The injected time must follow the recorded decisions.
    pub fn report(&self, tick: u64) -> Result<Report<'_>, Error> {
        if tick < self.tick {
            return Err(Error::ClockReversed);
        }
        Ok(Report {
            session_id: &self.config.session_id,
            a: self.config.a,
            b: self.config.b,
            fixtures: &self.config.fixtures,
            decisions: &self.decisions,
            reported_at: tick,
        })
    }
}

impl ParameterSpec {
    fn default_for(self, id: &str) -> Result<ParameterValue, Error> {
        let value = match self {
            Self::Float { default, .. } => ParameterValue::Float(default),
            Self::Integer { default, .. } => ParameterValue::Integer(default),
            Self::Toggle { default } => ParameterValue::Toggle(default),
        };
        if !crate::label(id) || !self.accepts(value) {
            return Err(Error::InvalidSchema(id.to_owned()));
        }
        Ok(value)
    }

    fn accepts(self, value: ParameterValue) -> bool {
        match (self, value) {
            (Self::Float { min, max, .. }, ParameterValue::Float(value)) => {
                min.is_finite()
                    && max.is_finite()
                    && value.is_finite()
                    && (min..=max).contains(&value)
            }
            (Self::Integer { min, max, .. }, ParameterValue::Integer(value)) => {
                (min..=max).contains(&value)
            }
            (Self::Toggle { .. }, ParameterValue::Toggle(_)) => true,
            _ => false,
        }
    }

    fn difference(self, other: &Self) -> Option<Difference> {
        match (self, *other) {
            (
                Self::Float { min, max, .. },
                Self::Float {
                    min: other_min,
                    max: other_max,
                    ..
                },
            ) => ((min, max) != (other_min, other_max)).then_some(Difference::Range),
            (
                Self::Integer { min, max, .. },
                Self::Integer {
                    min: other_min,
                    max: other_max,
                    ..
                },
            ) => ((min, max) != (other_min, other_max)).then_some(Difference::Range),
            (Self::Toggle { .. }, Self::Toggle { .. }) => None,
            _ => Some(Difference::Type),
        }
    }
}
