use std::{env, path::PathBuf, process::ExitCode};

use xyn_daemon::{DaemonConfig, DaemonError, NullEngine, run};

const USAGE: &str = "Usage: xynd [--projects ABSOLUTE-DIR]";

fn main() -> ExitCode {
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("xynd: {err}");
            ExitCode::from(err.exit_code())
        }
    }
}

fn start() -> Result<(), DaemonError> {
    let mut project_override = None;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") if args.len() == 0 => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("--projects") if project_override.is_none() => {
                project_override = Some(
                    args.next()
                        .ok_or_else(|| DaemonError::Config(USAGE.into()))?,
                );
            }
            _ => return Err(DaemonError::Config(USAGE.into())),
        }
    }
    let config = match project_override {
        None => DaemonConfig::from_environment()?,
        Some(projects) => {
            let runtime = env::var_os("XDG_RUNTIME_DIR")
                .ok_or_else(|| DaemonError::Config("set XDG_RUNTIME_DIR".into()))?;
            DaemonConfig::new(PathBuf::from(runtime).join("xyn"), projects.into())?
        }
    };
    run(NullEngine::default(), config)
}
