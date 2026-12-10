//! Recorded PipeWire timing observations and counter deltas.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
};

use serde_json::Value;

use crate::{Graph, MAX_DUMP_BYTES, MAX_KEY_BYTES, NodeKey};

pub const HISTORY_SAMPLES: usize = 64;
pub const MAX_TRACKED_NODES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Top,
    Profiler,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    TooLarge,
    Utf8,
    Shape,
    Json {
        line: usize,
        column: usize,
        help: &'static str,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "recorded stats exceed {MAX_DUMP_BYTES} bytes"),
            Self::Utf8 => f.write_str("recorded stats are not UTF-8"),
            Self::Shape => f.write_str("no supported batch or profiler samples found"),
            Self::Json { line, column, help } => write!(
                f,
                "invalid profiler JSON at line {line}, column {column}. {help}"
            ),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Default)]
struct Raw {
    name: String,
    driver: Option<String>,
    quantum: Option<u32>,
    rate: Option<u32>,
    wait_ns: Option<u64>,
    busy_ns: Option<u64>,
    latency_seconds: Option<f64>,
    counter: Option<u64>,
    awake_in_cycle: bool,
    driver_row: bool,
}

#[derive(Debug, Clone)]
pub struct Sample {
    source: Source,
    cycle: Option<u32>,
    rows: Vec<Raw>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub source: Source,
    pub driver: Option<NodeKey>,
    pub cycle: Option<u32>,
    pub quantum_frames: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub wait_ns: Option<u64>,
    pub busy_ns: Option<u64>,
    pub latency_seconds: Option<f64>,
    pub xrun_delta: Option<u64>,
    pub counter_reset: bool,
}

/// Observed co-occurrence in a driver cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameCycle {
    pub driver: NodeKey,
    pub cycle: u32,
    pub xrun_delta: u64,
    pub nodes_in_same_cycle: Vec<NodeKey>,
}

#[derive(Debug)]
struct Entry {
    reading: Reading,
    counter: Option<u64>,
}

#[derive(Debug, Default)]
pub struct History {
    by_node: BTreeMap<NodeKey, VecDeque<Entry>>,
}

impl History {
    /// O(graph keys + sample rows) map operations and O(tracked nodes × history
    /// samples) retained storage. Numeric node IDs are unused.
    pub fn record(&mut self, graph: &Graph, sample: &Sample) -> Option<SameCycle> {
        let mut names = BTreeMap::<&str, Option<&NodeKey>>::new();
        for key in graph.nodes().keys() {
            if let Some(name) = key.name.as_deref() {
                names
                    .entry(name)
                    .and_modify(|value| *value = None)
                    .or_insert(Some(key));
            }
        }
        for key in graph.ambiguous_nodes().keys() {
            if let Some(name) = key.name.as_deref() {
                names.insert(name, None);
            }
        }
        self.by_node.retain(|key, _| {
            key.name
                .as_deref()
                .and_then(|name| names.get(name).copied().flatten())
                == Some(key)
        });
        let mut counts = BTreeMap::new();
        for raw in &sample.rows {
            *counts.entry(raw.name.as_str()).or_insert(0usize) += 1;
        }
        let resolve = |name: &str| {
            (counts.get(name) == Some(&1))
                .then(|| names.get(name).copied().flatten())
                .flatten()
        };
        let mut attribution = None;
        let mut ran = Vec::new();
        for raw in &sample.rows {
            let Some(key) = resolve(&raw.name) else {
                continue;
            };
            if self.by_node.len() >= MAX_TRACKED_NODES && !self.by_node.contains_key(key) {
                continue;
            }
            let driver = raw.driver.as_deref().and_then(resolve).cloned();
            let history = self.by_node.entry(key.clone()).or_default();
            let prior = history.back().filter(|prior| {
                prior.reading.source == sample.source && prior.reading.driver == driver
            });
            let counters = prior.and_then(|p| p.counter.zip(raw.counter));
            let xrun_delta = counters.and_then(|(before, now)| now.checked_sub(before));
            let counter_reset = counters.is_some_and(|(before, now)| now < before);
            if raw.awake_in_cycle && driver.is_some() {
                ran.push(key.clone());
            }
            if sample.source == Source::Profiler
                && raw.driver_row
                && driver.as_ref() == Some(key)
                && let Some(cycle) = sample.cycle
                && prior
                    .and_then(|p| p.reading.cycle)
                    .is_some_and(|before| before.wrapping_add(1) == cycle)
                && let Some(xrun_delta) = xrun_delta.filter(|&delta| delta > 0)
            {
                attribution = Some(SameCycle {
                    driver: key.clone(),
                    cycle,
                    xrun_delta,
                    nodes_in_same_cycle: Vec::new(),
                });
            }
            if history.len() == HISTORY_SAMPLES {
                history.pop_front();
            }
            history.push_back(Entry {
                counter: raw.counter,
                reading: Reading {
                    source: sample.source,
                    cycle: sample.cycle,
                    driver,
                    quantum_frames: raw.quantum,
                    sample_rate_hz: raw.rate,
                    wait_ns: raw.wait_ns,
                    busy_ns: raw.busy_ns,
                    latency_seconds: raw.latency_seconds,
                    xrun_delta,
                    counter_reset,
                },
            });
        }
        if let Some(attribution) = &mut attribution {
            attribution.nodes_in_same_cycle = ran;
        }
        attribution
    }

    /// O(log tracked nodes) lookup, then oldest-to-newest iteration.
    pub fn readings(&self, key: &NodeKey) -> impl DoubleEndedIterator<Item = &Reading> {
        self.by_node
            .get(key)
            .into_iter()
            .flatten()
            .map(|entry| &entry.reading)
    }
}

fn input(bytes: &[u8]) -> Result<&str, Error> {
    if bytes.len() > MAX_DUMP_BYTES {
        return Err(Error::TooLarge);
    }
    std::str::from_utf8(bytes).map_err(|_| Error::Utf8)
}

fn time_ns(text: &str) -> Option<u64> {
    let length = text.find(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | ','))?;
    let (number, unit) = text.split_at(length);
    let factor = match unit {
        "ns" => 1.0,
        "us" | "µs" => 1_000.0,
        "ms" => 1_000_000.0,
        "s" => 1_000_000_000.0,
        _ => return None,
    };
    let value = if number.contains(',') {
        number.replace(',', ".").parse::<f64>()
    } else {
        number.parse::<f64>()
    };
    let ns = value.ok()? * factor;
    (ns.is_finite() && ns >= 0.0 && ns < u64::MAX as f64).then(|| ns.round() as u64)
}

fn top_row(mut line: &str, driver: &mut Option<String>) -> Option<Raw> {
    // Nine whitespace-delimited fields end at ERR. FORMAT is right-aligned
    // to 16 bytes and can be empty. The rest is an unquoted node name.
    let mut tokens = [""; 9];
    for token in &mut tokens {
        line = line.trim_start();
        let end = line.find(char::is_whitespace)?;
        *token = &line[..end];
        line = &line[end..];
    }
    tokens[1].parse::<u32>().ok()?;
    let name = line.get(18..)?;
    let follower = name.starts_with(" + ") || name.starts_with(" = ");
    let name = if follower { &name[3..] } else { name };
    let name = name.trim_end();
    if name.is_empty() || name.len() > MAX_KEY_BYTES || name == tokens[1] {
        if !follower {
            *driver = None;
        }
        return None;
    }
    let quantum = tokens[2].parse::<u32>().ok().filter(|&v| v != 0);
    let rate = tokens[3].parse::<u32>().ok().filter(|&v| v != 0);
    if !follower {
        *driver = Some(name.to_owned());
    }
    Some(Raw {
        name: name.to_owned(),
        driver: driver.clone(),
        quantum,
        rate,
        wait_ns: time_ns(tokens[4]),
        busy_ns: time_ns(tokens[5]),
        latency_seconds: quantum
            .zip(rate)
            .filter(|_| follower)
            .map(|(q, r)| f64::from(q) / f64::from(r)),
        counter: tokens[8].parse().ok(),
        ..Raw::default()
    })
}

/// O(input bytes) time and space. Recognizes repeated pw-top batch headers.
pub fn parse_top(bytes: &[u8]) -> Result<Vec<Sample>, Error> {
    let mut frames = Vec::<Sample>::new();
    let mut driver = None;
    for line in input(bytes)?.lines() {
        let line = line.trim_end();
        if line
            .split_whitespace()
            .eq("S ID QUANT RATE WAIT BUSY W/Q B/Q ERR FORMAT NAME".split_whitespace())
        {
            frames.push(Sample {
                source: Source::Top,
                cycle: None,
                rows: Vec::new(),
            });
            driver = None;
        } else if !line.is_empty()
            && let Some(frame) = frames.last_mut()
        {
            match top_row(line, &mut driver) {
                Some(row) => frame.rows.push(row),
                None => driver = None,
            }
        }
    }
    if frames.is_empty() {
        Err(Error::Shape)
    } else {
        Ok(frames)
    }
}

fn fraction(value: &Value) -> Option<(u32, u32)> {
    let (num, den) = value.as_str()?.split_once('/')?;
    let (num, den) = (num.parse::<u32>().ok()?, den.parse::<u32>().ok()?);
    (den > 0).then_some((num, den))
}

fn profiler_row(
    value: &Value,
    driver: Option<String>,
    start: Option<u64>,
    end: Option<u64>,
) -> Option<Raw> {
    let name = value["name"]
        .as_str()
        .filter(|name| !name.is_empty() && name.len() <= MAX_KEY_BYTES)?;
    let signal = value["signal"].as_u64().filter(|&v| v != 0);
    let awake = value["awake"].as_u64().filter(|&v| v != 0);
    let finish = value["finish"].as_u64().filter(|&v| v != 0);
    let latency = fraction(&value["latency"]);
    let driver_row = value["type"] == "driver";
    let geometry = latency.filter(|_| !driver_row);
    let status = value["status"].as_str();
    let activation = signal
        .zip(awake)
        .filter(|&(signal, awake)| matches!(status, Some("awake" | "finished")) && awake >= signal);
    let wait_ns = activation.map(|(signal, awake)| awake - signal);
    let busy_ns = activation.zip(finish).and_then(|((_, awake), finish)| {
        (status == Some("finished"))
            .then(|| finish.checked_sub(awake))
            .flatten()
    });
    let awake_in_cycle = activation
        .zip(start)
        .is_some_and(|((signal, _), start)| signal >= start && end.is_none_or(|end| signal < end));
    Some(Raw {
        name: name.to_owned(),
        driver,
        quantum: geometry.map(|(q, _)| q).filter(|&v| v != 0),
        rate: geometry.map(|(_, r)| r),
        wait_ns,
        busy_ns,
        latency_seconds: latency.and_then(|(q, r)| (q > 0).then(|| f64::from(q) / f64::from(r))),
        counter: value["xrun_count"]
            .as_u64()
            .filter(|&v| v < u64::from(u32::MAX)),
        awake_in_cycle,
        driver_row,
    })
}

/// O(input bytes) time and space. Accepts a recorded --json stream or an array
/// containing the same object sequence. A driver starts a sample. Some
/// pw-profiler versions (including 1.6.11) print unescaped names. Such recordings
/// can contain invalid JSON, which is rejected with capture guidance.
pub fn parse_profiler(bytes: &[u8]) -> Result<Vec<Sample>, Error> {
    let body = input(bytes)?.trim();
    let wrapped;
    let body = if body.starts_with('[') {
        body
    } else {
        wrapped = format!("[{}]", body.strip_suffix(',').unwrap_or(body));
        &wrapped
    };
    let objects: Vec<Value> = serde_json::from_str(body).map_err(|error| Error::Json {
        line: error.line(),
        column: error.column(),
        help: "Re-record with a pw-profiler version or producer that can JSON-escape node names.",
    })?;
    let mut frames = Vec::<Sample>::new();
    let mut clock = None;
    let mut active = false;
    let (mut start, mut end) = (None, None);
    for value in &objects {
        match value["type"].as_str() {
            Some("info") => {
                clock = None;
                active = false;
            }
            Some("clock") => clock = Some(value),
            Some("driver") => {
                start = value["signal"].as_u64().filter(|&v| v != 0);
                end = clock
                    .and_then(|clock| clock["next_nsec"].as_u64())
                    .filter(|&v| start.is_some_and(|start| v > start));
                let driver = value["name"].as_str().map(str::to_owned);
                let Some(mut raw) = profiler_row(value, driver, start, end) else {
                    active = false;
                    clock = None;
                    continue;
                };
                let cycle = clock.and_then(|c| u32::try_from(c["cycle"].as_u64()?).ok());
                if let Some(c) = clock.take()
                    && let Some((num, rate)) = fraction(&c["rate"])
                    && num > 0
                {
                    raw.rate = Some(rate);
                    raw.quantum = c["duration"]
                        .as_u64()
                        .and_then(|duration| duration.checked_mul(u64::from(num)))
                        .and_then(|frames| u32::try_from(frames).ok())
                        .filter(|&frames| frames > 0);
                }
                frames.push(Sample {
                    source: Source::Profiler,
                    cycle,
                    rows: vec![raw],
                });
                active = true;
            }
            Some("follower") if active => {
                let sample = frames.last_mut().expect("active driver");
                let driver = Some(sample.rows[0].name.clone());
                if let Some(raw) = profiler_row(value, driver, start, end) {
                    sample.rows.push(raw);
                }
            }
            _ => {}
        }
    }
    if frames.is_empty() {
        Err(Error::Shape)
    } else {
        Ok(frames)
    }
}
