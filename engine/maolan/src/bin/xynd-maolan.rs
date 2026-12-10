//! `xynd-maolan`: the XynOS control service (`xyn_daemon`) with the Maolan engine.
//!
//! It serves the session (project model, history, events, storage, journal recovery) on the
//! local socket `xyn`, `xyn-tui` and `xyn-control-mcp` use, exactly as `xynd` does, and the
//! session drives a Maolan engine that plays through the chosen ALSA device (PipeWire's by
//! default). `xynd` stays the silent stand-in: same daemon, `NullEngine`.

use std::{env, ffi::OsString, io, path::PathBuf, process::ExitCode};

use xyn_daemon::{DaemonConfig, DaemonError, run};
use xyn_engine_maolan::{Backend, DeviceConfig, MaolanEngine};

const USAGE: &str = "usage: xynd-maolan [--projects ABSOLUTE-DIR] [--engine-dir ABSOLUTE-DIR] \
                     [--device ALSA-PCM] [--input-device ALSA-PCM] [--rate HZ] \
                     [--period FRAMES] [--periods N]\n\
                     --input-device defaults to `null` (silence): recording is not wired yet, \
                     so no capture device is opened";

fn usage(message: impl Into<String>) -> DaemonError {
    DaemonError::Config(message.into())
}

fn absolute(path: PathBuf, what: &str) -> Result<PathBuf, DaemonError> {
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(usage(format!("{what} must be an absolute path")))
    }
}

#[derive(Debug)]
struct Options {
    projects: Option<PathBuf>,
    engine_dir: Option<PathBuf>,
    device: DeviceConfig,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Option<Options>, DaemonError> {
    let mut options = Options {
        projects: None,
        engine_dir: None,
        device: DeviceConfig::default(),
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let flag = arg.to_str().ok_or_else(|| usage(USAGE))?.to_owned();
        if matches!(flag.as_str(), "--help" | "-h") {
            println!("{USAGE}");
            return Ok(None);
        }
        let value = args.next().ok_or_else(|| usage(USAGE))?;
        let text = || value.to_str().ok_or_else(|| usage(USAGE));
        let number = |what: &str| {
            text()?
                .parse::<usize>()
                .map_err(|_| usage(format!("{what} must be a whole number")))
        };
        match flag.as_str() {
            "--projects" => options.projects = Some(absolute(value.clone().into(), "--projects")?),
            "--engine-dir" => {
                options.engine_dir = Some(absolute(value.clone().into(), "--engine-dir")?);
            }
            "--device" => options.device.device = text()?.to_owned(),
            "--input-device" => options.device.input_device = Some(text()?.to_owned()),
            "--rate" => {
                options.device.sample_rate_hz = u32::try_from(number("--rate")?)
                    .map_err(|_| usage("--rate is out of range"))?;
            }
            "--period" => options.device.period_frames = number("--period")?,
            "--periods" => options.device.nperiods = number("--periods")?,
            _ => return Err(usage(USAGE)),
        }
    }
    Ok(Some(options))
}

fn home() -> Result<PathBuf, DaemonError> {
    let home = env::var_os("HOME").ok_or_else(|| usage("set HOME or pass --projects"))?;
    absolute(home.into(), "HOME")
}

/// The daemon's configuration: `xynd`'s defaults (`$XDG_RUNTIME_DIR/xyn`,
/// `~/XynOS/Projects`), with `--projects` in place of the second.
fn config(projects: Option<PathBuf>) -> Result<DaemonConfig, DaemonError> {
    let Some(projects) = projects else {
        return DaemonConfig::from_environment();
    };
    let runtime = env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| usage("set XDG_RUNTIME_DIR"))?;
    DaemonConfig::new(
        absolute(runtime.into(), "XDG_RUNTIME_DIR")?.join("xyn"),
        projects,
    )
}

/// Maolan's own session files (recordings, peak caches): engine state, not project data.
fn engine_dir(chosen: Option<PathBuf>) -> Result<PathBuf, DaemonError> {
    if let Some(dir) = chosen {
        return Ok(dir);
    }
    let state = match env::var_os("XDG_STATE_HOME") {
        Some(state) => absolute(state.into(), "XDG_STATE_HOME")?,
        None => home()?.join(".local/state"),
    };
    Ok(state.join("xyn/maolan"))
}

fn start() -> Result<(), DaemonError> {
    let Some(options) = parse(env::args_os().skip(1))? else {
        return Ok(());
    };
    let config = config(options.projects)?;
    let engine_dir = engine_dir(options.engine_dir)?;
    // Registered asset paths are relative to the project store root.
    std::fs::create_dir_all(&config.projects_root)?;
    let engine = MaolanEngine::start(options.device.clone(), &engine_dir, &config.projects_root)
        .map_err(|err| io::Error::other(format!("audio engine: {err}")))?;
    let info = engine.backend().device();
    eprintln!(
        "xynd-maolan: {} on {} ({} Hz, {} frames); socket {}, projects {}",
        xyn_engine_maolan::MAOLAN_VERSION,
        options.device.device,
        info.sample_rate_hz,
        info.period_frames,
        config.runtime_dir.join("control.sock").display(),
        config.projects_root.display()
    );
    run(engine, config)
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,xyn_engine_maolan=info".into()),
        )
        .with_writer(io::stderr)
        .init();
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("xynd-maolan: {err}");
            ExitCode::from(err.exit_code())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn flags_set_the_device_and_directories() {
        let options = parse(args(&[
            "--projects",
            "/p",
            "--engine-dir",
            "/e",
            "--device",
            "hw:1",
            "--input-device",
            "hw:2",
            "--rate",
            "44100",
            "--period",
            "256",
            "--periods",
            "3",
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(options.projects, Some("/p".into()));
        assert_eq!(options.engine_dir, Some("/e".into()));
        assert_eq!(options.device.device, "hw:1");
        assert_eq!(options.device.input_device.as_deref(), Some("hw:2"));
        assert_eq!(options.device.sample_rate_hz, 44_100);
        assert_eq!(options.device.period_frames, 256);
        assert_eq!(options.device.nperiods, 3);
        let defaults = parse(Vec::new()).unwrap().unwrap();
        assert_eq!(defaults.device.input_device.as_deref(), Some("null"));
    }

    #[test]
    fn bad_flags_are_configuration_errors() {
        for bad in [
            &["--projects", "relative"][..],
            &["--rate", "fast"],
            &["--rate", "99999999999"],
            &["--device"],
            &["--loud", "yes"],
        ] {
            let err = parse(args(bad)).unwrap_err();
            assert_eq!(err.exit_code(), 2, "{bad:?}: {err}");
        }
        assert!(parse(args(&["--help"])).unwrap().is_none());
    }
}
