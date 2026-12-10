//! Evidence records in the shape docs/10 asks for: what ran, expected vs actual, and a verdict.

use serde::Serialize;
use serde_json::Value;
use std::{io::Write, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pass,
    Fail,
    Blocked,
}

#[derive(Debug, Clone, Serialize)]
pub struct Record {
    pub check: String,
    pub engine: String,
    pub device: String,
    pub expected: String,
    pub actual: Value,
    pub verdict: Verdict,
    pub note: String,
}

/// Collects records and appends each to `evidence.jsonl` as it is made, so a crash keeps
/// everything recorded before it.
#[derive(Debug)]
pub struct Log {
    file: std::fs::File,
    pub records: Vec<Record>,
}

impl Log {
    pub fn create(dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            file: std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("evidence.jsonl"))?,
            records: Vec::new(),
        })
    }

    pub fn push(&mut self, record: Record) {
        let line = serde_json::to_string(&record).expect("record serialises");
        println!("EVIDENCE {line}");
        let _ = writeln!(self.file, "{line}");
        self.records.push(record);
    }

    pub fn failed(&self) -> usize {
        self.records
            .iter()
            .filter(|r| r.verdict == Verdict::Fail)
            .count()
    }
}
