//! Off-thread validation with host-installed tools and bounded report capture.

use std::{
    ffi::OsString,
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{BuildHash, Registry};
use serde::Serialize;
use xyn_plugin_scan::{self as scan, Execution, Failure, sandbox};

const MAX_OPTIONS: usize = 16;
const OUTPUT_BYTES: usize = 128 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Kind {
    Pluginval,
    Vst3,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub strictness: Option<u8>,
    pub sample_rates_hz: Vec<u32>,
    pub block_sizes_frames: Vec<u32>,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Outcome {
    Pass,
    Fail,
    Unparsed,
    UnsupportedOption(&'static str),
    ProbeFailed(Option<Failure>),
    ExecutionFailed(Failure),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestResult {
    pub name: String,
    pub passed: bool,
    pub message: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub build: BuildHash,
    pub kind: Kind,
    pub version: Option<String>,
    pub outcome: Outcome,
    pub tests: Vec<TestResult>,
    pub warnings: Vec<String>,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub sandbox: sandbox::Report,
    /// Raw bytes, capped at 128 KiB per stream. For a failed probe these are the probe streams.
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug)]
pub enum Error {
    UnknownBuild,
    InvalidOptions,
    Configuration(scan::ConfigError),
}

#[derive(Debug, Clone)]
pub struct Validator {
    pub kind: Kind,
    pub executable: PathBuf,
    pub sandbox: sandbox::Config,
}

impl Validator {
    /// O(bundle bytes + entries log entries + captured output). At most three
    /// supervised processes. Retains the latest report per build and validator kind.
    pub fn validate<'a>(
        &self,
        registry: &'a mut Registry,
        build: BuildHash,
        bundle: &Path,
        options: &Options,
    ) -> Result<&'a Report, Error> {
        if registry.by_hash(&build).is_none() {
            return Err(Error::UnknownBuild);
        }
        if options.strictness.is_some_and(|n| !(1..=10).contains(&n))
            || options.sample_rates_hz.len() > MAX_OPTIONS
            || options.block_sizes_frames.len() > MAX_OPTIONS
            || options.sample_rates_hz.contains(&0)
            || options.block_sizes_frames.contains(&0)
            || options.timeout.is_zero()
        {
            return Err(Error::InvalidOptions);
        }
        let report = self.run(build, bundle, options, registry.limits.inspection)?;
        let reports = registry.validations.entry(build).or_default();
        Ok(&*reports.entry(self.kind).insert_entry(report).into_mut())
    }

    fn run(
        &self,
        build: BuildHash,
        bundle: &Path,
        options: &Options,
        inspection: scan::discovery::Limits,
    ) -> Result<Report, Error> {
        let limits = scan::Limits {
            timeout: options.timeout,
            output_bytes: OUTPUT_BYTES,
        };
        let exec = |args: &[OsString], artifact| {
            scan::run_sandboxed(&self.executable, &self.sandbox, limits, args, artifact)
                .map_err(Error::Configuration)
        };

        let help = exec(&["--help".into()], None)?;
        let advertised = String::from_utf8_lossy(&help.stdout);
        let help_err = String::from_utf8_lossy(&help.stderr);
        // SDK 3.8.0 prints this usage and exits 1 when no module was supplied.
        let sdk_usage = self.kind == Kind::Vst3
            && matches!(help.failure, Some(Failure::BadExit { code: 1 }))
            && advertised
                .lines()
                .chain(help_err.lines())
                .any(|line| line.trim() == "Usage: vstvalidator [options] vst3module");
        if help.failure.is_some() && !sdk_usage {
            return Ok(self.report(
                build,
                None,
                Outcome::ProbeFailed(help.failure.clone()),
                help,
            ));
        }
        let advertises = |flag: &str| {
            [&advertised, &help_err].into_iter().any(|help| {
                help.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                    .any(|token| token == flag)
            })
        };
        let version_run = exec(&["--version".into()], None)?;
        if version_run.failure.is_some() {
            return Ok(self.report(
                build,
                None,
                Outcome::ProbeFailed(version_run.failure.clone()),
                version_run,
            ));
        }
        let version = [&version_run.stdout, &version_run.stderr]
            .into_iter()
            .find_map(|raw| {
                let text = String::from_utf8_lossy(raw);
                text.lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(str::to_owned)
            });
        if version.is_none() {
            return Ok(self.report(
                build,
                None,
                Outcome::ProbeFailed(version_run.failure.clone()),
                version_run,
            ));
        }

        let strictness = options.strictness.map(|n| n.to_string());
        let csv = |values: &[u32]| {
            (!values.is_empty()).then(|| {
                values
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            })
        };
        let requested = [
            ("--strictness-level", strictness),
            ("--sample-rates", csv(&options.sample_rates_hz)),
            ("--block-sizes", csv(&options.block_sizes_frames)),
        ];
        let mut args = Vec::new();
        for (flag, value) in requested {
            if let Some(value) = value {
                if !advertises(flag) {
                    return Ok(self.report(build, version, Outcome::UnsupportedOption(flag), help));
                }
                args.push(flag.into());
                args.push(value.into());
            }
        }
        // Assert detailed output where that option is available. SDK validator
        // releases without matrix flags support only their built-in test matrix.
        if self.kind == Kind::Pluginval && advertises("--verbose") {
            args.push("--verbose".into());
        }

        let execution = exec(&args, Some((bundle, build, inspection)))?;
        let mut report = self.report(build, version, Outcome::Unparsed, execution);
        let stdout = String::from_utf8_lossy(&report.stdout);
        let stderr = String::from_utf8_lossy(&report.stderr);
        let (tests, terminal) = match self.kind {
            Kind::Pluginval => pluginval(&stdout),
            Kind::Vst3 => vst3(&stdout),
        };
        report.tests = tests;
        report.warnings = stdout
            .lines()
            .chain(stderr.lines())
            .filter_map(|line| {
                let line = line.trim();
                ["WARNING:", "WARN:", "Warning:", "warning:"]
                    .iter()
                    .find_map(|prefix| line.strip_prefix(prefix).map(|text| text.trim().to_owned()))
            })
            .collect();
        report.outcome = match report.outcome {
            Outcome::Unparsed | Outcome::ExecutionFailed(Failure::BadExit { .. })
                if terminal == Some(false) || report.tests.iter().any(|test| !test.passed) =>
            {
                Outcome::Fail
            }
            Outcome::Unparsed
                if terminal == Some(true)
                    && !report.tests.is_empty()
                    && report.exit_code == Some(0) =>
            {
                Outcome::Pass
            }
            outcome => outcome,
        };
        Ok(report)
    }

    fn report(
        &self,
        build: BuildHash,
        version: Option<String>,
        outcome: Outcome,
        execution: Execution,
    ) -> Report {
        let outcome = if outcome == Outcome::Unparsed {
            execution.failure.map_or(outcome, Outcome::ExecutionFailed)
        } else {
            outcome
        };
        Report {
            build,
            kind: self.kind,
            version,
            outcome,
            tests: Vec::new(),
            warnings: Vec::new(),
            exit_code: execution.status.and_then(|status| status.code()),
            signal: execution.status.and_then(|status| status.signal()),
            sandbox: execution.sandbox,
            stdout: execution.stdout,
            stderr: execution.stderr,
        }
    }
}

impl Registry {
    /// O(log builds). Reports are attached in this registry session.
    pub fn validation(&self, build: &BuildHash, kind: Kind) -> Option<&Report> {
        self.validations.get(build)?.get(&kind)
    }
}

fn pluginval(text: &str) -> (Vec<TestResult>, Option<bool>) {
    let mut tests = Vec::new();
    let mut current: Option<TestResult> = None;
    let mut terminal = None;
    let mut incomplete = false;
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("Starting tests in: ") {
            incomplete |= current.is_some();
            current = Some(TestResult {
                name: name.trim_end_matches("...").to_owned(),
                passed: true,
                message: String::new(),
            });
        } else if let Some(name) = line.strip_prefix("Completed tests in ") {
            match current.take() {
                Some(test) if test.name == name.trim_end_matches("...") => tests.push(test),
                _ => incomplete = true,
            }
        } else if line.starts_with("FAILED!!") {
            if let Some(mut test) = current.take() {
                test.passed = false;
                test.message.push_str(line);
                tests.push(test);
            }
        } else if line.starts_with("!!! Test")
            && let Some(test) = &mut current
        {
            test.passed = false;
            test.message.push_str(line);
            test.message.push('\n');
        } else if line == "SUCCESS" || line == "FAILURE" {
            terminal = Some(line == "SUCCESS");
        }
    }
    (
        tests,
        terminal.filter(|passed| !passed || (current.is_none() && !incomplete)),
    )
}

fn vst3(text: &str) -> (Vec<TestResult>, Option<bool>) {
    let mut tests = Vec::new();
    let mut current = None;
    let mut messages = String::new();
    let mut summary = None;
    for line in text.lines().map(str::trim) {
        let result = match line {
            "[Succeeded]" => Some(true),
            "[XXXXXXX Failed]" | "Failed to setup test!" | "Failed to teardown test!" => {
                Some(false)
            }
            _ => None,
        };
        if let Some(passed) = result {
            if let Some(name) = current.take() {
                tests.push(TestResult {
                    name,
                    passed,
                    message: std::mem::take(&mut messages),
                });
            } else if !passed && let Some(test) = tests.last_mut() {
                test.passed = false;
                test.message.push_str(line);
            }
        } else if let Some(rest) = line.strip_prefix("Result: ") {
            summary = rest.split_once(" tests passed, ").and_then(|(pass, fail)| {
                Some((
                    pass.parse::<usize>().ok()?,
                    fail.strip_suffix(" tests failed")?.parse::<usize>().ok()?,
                ))
            });
        } else if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            current = Some(name.to_owned());
            messages.clear();
        } else if current.is_some() && !line.is_empty() {
            messages.push_str(line);
            messages.push('\n');
        }
    }
    let terminal = summary.and_then(|(pass, fail)| {
        if fail > 0 {
            Some(false)
        } else {
            (pass > 0 && pass == tests.len()).then_some(true)
        }
    });
    (tests, terminal)
}
