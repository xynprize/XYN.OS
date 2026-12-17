//! Control-plane entry point for publishing the installed plug-in registry.
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};

use xyn_plugin_scan::{
    Failure, Limits, Status, Supervisor,
    discovery::{self, Candidate},
    paths::{Environment, SearchPaths},
    registry::{Entry, Registry},
    sandbox::Config,
};

const USAGE: &str = "Usage: xyn-plugin-scan --scanner ABSOLUTE [--launcher ABSOLUTE] [--library ABSOLUTE]...\nPublish the installed plug-in registry. Exit codes: 0 complete, 1 partial, 2 refused.";

#[derive(Default)]
struct Options {
    scanner: Option<PathBuf>,
    launcher: Option<PathBuf>,
    libraries: Vec<PathBuf>,
}

fn options() -> Result<Option<Options>, &'static str> {
    let mut args = env::args_os().skip(1);
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        if arg == "--help" {
            return Ok(None);
        }
        let path = PathBuf::from(args.next().ok_or("missing absolute path")?);
        if !path.is_absolute() {
            return Err("an absolute path is required");
        }
        match arg.to_str() {
            Some("--scanner") if options.scanner.is_none() => options.scanner = Some(path),
            Some("--launcher") if options.launcher.is_none() => options.launcher = Some(path),
            Some("--library") => options.libraries.push(path),
            _ => return Err("unknown or repeated option"),
        }
    }
    Ok(Some(options))
}

fn configured_supervisor(options: Options, limits: Limits) -> Result<Supervisor, String> {
    let scanner = options.scanner.ok_or("--scanner is required")?;
    let launcher = match options.launcher {
        Some(launcher) => launcher,
        None => env::current_exe()
            .map_err(|error| format!("locate scanner helper: {error}"))?
            .with_file_name("xyn-scan-sandbox"),
    };
    let executable = |path: &Path| {
        fs::metadata(path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    };
    if !executable(&scanner) || !executable(&launcher) {
        return Err("scanner and sandbox launcher must be executable".into());
    }
    let mut policy = Config::system(launcher);
    policy.library_paths.extend(options.libraries);
    Supervisor::new_with_sandbox(scanner, limits, policy)
        .map_err(|error| format!("scanner configuration: {error:?}"))
}

fn scan(
    supervisor: &Supervisor,
    candidate: Candidate,
    limits: Limits,
) -> Result<Option<Entry>, String> {
    supervisor
        .retry_verified(&candidate.path, candidate.hash)
        .map_err(|error| format!("start scan: {error:?}"))?;
    let start = Instant::now();
    loop {
        match supervisor.status(&candidate.path) {
            Some(Status::Succeeded(manifest)) if manifest.format == candidate.format => {
                return Ok(Some(Entry {
                    path: candidate.path,
                    hash: candidate.hash,
                    manifest: (*manifest).clone(),
                }));
            }
            Some(Status::PreparationFailed(
                Failure::SandboxSetup
                | Failure::SandboxStage { .. }
                | Failure::StagingDestinationIo(_),
            ))
            | Some(Status::Quarantined(Failure::StartChild(_)))
            | Some(Status::LaunchFailed { .. }) => {
                return Err(format!(
                    "scan infrastructure failed: {:?}",
                    supervisor.status(&candidate.path)
                ));
            }
            Some(Status::Running | Status::Cancelling) | None => {}
            _ => return Ok(None),
        }
        if start.elapsed() > limits.timeout + Duration::from_secs(1) {
            supervisor.cancel(&candidate.path);
            return Err("scan supervisor did not settle".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn run(options: Options) -> Result<ExitCode, String> {
    let environment = Environment::read();
    let destination = environment.registry_file().ok_or("no absolute data home")?;
    let limits = Limits::default();
    let supervisor = configured_supervisor(options, limits)?;
    let paths = SearchPaths::resolve(&environment, Path::new("/nix/store"))
        .map_err(|error| format!("plug-in search path: {error}"))?;
    let discovered = discovery::discover_installation(&paths, discovery::Limits::default())
        .map_err(|error| format!("plug-in discovery: {error:?}"))?;
    let mut partial = !discovered.exclusions.is_empty();
    for exclusion in discovered.exclusions {
        eprintln!(
            "omitted {} ({:?})",
            exclusion.path.display(),
            exclusion.reason
        );
    }
    let mut registry = Registry::default();
    for candidate in discovered.candidates {
        match scan(&supervisor, candidate, limits)? {
            Some(entry) => registry.entries.push(entry),
            None => partial = true,
        }
    }
    fs::create_dir_all(destination.parent().expect("registry directory"))
        .map_err(|error| format!("registry directory: {error}"))?;
    registry
        .save(&destination)
        .map_err(|error| format!("publish registry: {error:?}"))?;
    Ok(ExitCode::from(u8::from(partial)))
}

fn main() -> ExitCode {
    match options()
        .map_err(str::to_owned)
        .and_then(|options| match options {
            Some(options) => run(options),
            None => {
                println!("{USAGE}");
                Ok(ExitCode::SUCCESS)
            }
        }) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}
