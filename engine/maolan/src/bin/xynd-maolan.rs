//! `xynd-maolan`: the XynOS control service (`xyn_daemon`) with the Maolan engine.
//!
//! It serves the session (project model, history, events, storage, journal recovery) on the
//! local socket `xyn`, `xyn-tui` and `xyn-control-mcp` use, exactly as `xynd` does, and the
//! session drives a Maolan engine that plays through the chosen ALSA device (PipeWire's by
//! default). `xynd` stays the silent stand-in: same daemon, `NullEngine`.
//!
//! The XynOS Settings window's audio choice, `$XDG_CONFIG_HOME/xyn/audio.json`, overrides the
//! device flags; if the engine refuses it, the flags are used and the reason is reported in
//! `$XDG_RUNTIME_DIR/xyn/audio-status.json` (see `xyn_engine_maolan::settings`).

use std::{env, ffi::OsString, io, path::PathBuf, process::ExitCode};

use xyn_daemon::{DaemonConfig, DaemonError, run};
use xyn_engine_maolan::settings::{AudioSettings, AudioStatus, SETTINGS_FILE, STATUS_FILE};
use xyn_engine_maolan::{Backend, DeviceConfig, MaolanEngine};

const USAGE: &str = "usage: xynd-maolan [--projects ABSOLUTE-DIR] [--engine-dir ABSOLUTE-DIR] \
                     [--device ALSA-PCM] [--input-device ALSA-PCM] [--rate HZ] \
                     [--period FRAMES] [--periods N]\n\
                     --input-device: where recordings come from, opened at start. Unset, \
                     nothing is captured until a track is armed or hears its input; then the \
                     output device's own capture side, or silence (recording refused) if it \
                     has none. `null` never opens a capture device";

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

/// `$XDG_CONFIG_HOME/xyn`, where the Settings window keeps its choices.
fn settings_dir() -> Result<PathBuf, DaemonError> {
    match env::var_os("XDG_CONFIG_HOME") {
        Some(dir) => absolute(dir.into(), "XDG_CONFIG_HOME"),
        None => Ok(home()?.join(".config")),
    }
    .map(|dir| dir.join("xyn"))
}

/// Start the engine on the Settings window's choice if there is one, and on the service's own
/// device if that choice is refused, so a bad choice never leaves the window with no service to
/// change it through. Returns the engine, whether the window's choice is the one in use, and why
/// it was not.
fn open_engine(
    flags: &DeviceConfig,
    engine_dir: &std::path::Path,
    projects: &std::path::Path,
) -> Result<(MaolanEngine, DeviceConfig, bool, Option<String>), DaemonError> {
    let audio_error = |err: xyn_engine_maolan::BackendError| {
        DaemonError::from(io::Error::other(format!("audio engine: {err}")))
    };
    let chosen = settings_dir()
        .and_then(|dir| AudioSettings::load(&dir.join(SETTINGS_FILE)).map_err(DaemonError::Config));
    let refused = match chosen {
        Ok(None) => None,
        Ok(Some(settings)) => {
            let device = settings.over(flags);
            match MaolanEngine::start(device.clone(), engine_dir, projects) {
                Ok(engine) => return Ok((engine, device, true, None)),
                Err(err) => Some(format!("{}: {err}", device.device)),
            }
        }
        Err(err) => Some(err.to_string()),
    };
    if let Some(why) = &refused {
        eprintln!(
            "xynd-maolan: the Settings window's audio choice was not used ({why}); opening {}",
            flags.device
        );
    }
    let engine = MaolanEngine::start(flags.clone(), engine_dir, projects).map_err(audio_error)?;
    Ok((engine, flags.clone(), false, refused))
}

/// Write what the engine opened for the Settings window, and keep its underrun count current
/// from a thread of its own (once a second, only when it changed).
fn report(engine: &MaolanEngine, status: AudioStatus, runtime_dir: &std::path::Path) {
    let path = runtime_dir.join(STATUS_FILE);
    // The daemon insists its runtime directory is owner-only, so make it that way if this is first.
    let made =
        std::os::unix::fs::DirBuilderExt::mode(std::fs::DirBuilder::new().recursive(true), 0o700)
            .create(runtime_dir);
    if let Err(err) = made.and_then(|()| status.write(&path)) {
        eprintln!("xynd-maolan: cannot write {}: {err}", path.display());
        return;
    }
    let counters = engine.backend().shared_counters();
    let spawned = std::thread::Builder::new()
        .name("xyn-audio-status".into())
        .spawn(move || {
            let mut status = status;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let underruns = counters.xruns.load(std::sync::atomic::Ordering::Relaxed);
                if underruns != status.underruns {
                    status.underruns = underruns;
                    if status.write(&path).is_err() {
                        return;
                    }
                }
            }
        });
    if let Err(err) = spawned {
        eprintln!("xynd-maolan: no underrun count: {err}");
    }
}

fn start() -> Result<(), DaemonError> {
    let Some(options) = parse(env::args_os().skip(1))? else {
        return Ok(());
    };
    let config = config(options.projects)?;
    let engine_dir = engine_dir(options.engine_dir)?;
    // Registered asset paths are relative to the project store root.
    std::fs::create_dir_all(&config.projects_root)?;
    let (engine, device, from_settings, refused) =
        open_engine(&options.device, &engine_dir, &config.projects_root)?;
    let info = engine.backend().device();
    let status = AudioStatus::new(
        &device,
        info,
        engine.backend().midi_inputs(),
        from_settings,
        refused,
    );
    report(&engine, status, &config.runtime_dir);
    eprintln!(
        "xynd-maolan: {} on {} ({} Hz, {} frames); socket {}, projects {}",
        xyn_engine_maolan::MAOLAN_VERSION,
        device.device,
        info.sample_rate_hz,
        info.period_frames,
        config.runtime_dir.join("control.sock").display(),
        config.projects_root.display()
    );
    match run(engine, config.clone()) {
        // The last project could not be opened again on the window's choice (its audio files are at another
        // rate, say). Every restart would read the same choice, so the service would never answer: open the
        // service's own device instead, which the project was made on, and say why.
        Err(DaemonError::Project(err)) if from_settings && device != options.device => {
            let why = format!(
                "the last project could not be opened on {} at {} Hz: {}",
                device.device, device.sample_rate_hz, err.message
            );
            eprintln!("xynd-maolan: {why}; opening {}", options.device.device);
            let engine =
                MaolanEngine::start(options.device.clone(), &engine_dir, &config.projects_root)
                    .map_err(|err| io::Error::other(format!("audio engine: {err}")))?;
            let status = AudioStatus::new(
                &options.device,
                engine.backend().device(),
                engine.backend().midi_inputs(),
                false,
                Some(why),
            );
            report(&engine, status, &config.runtime_dir);
            run(engine, config)
        }
        other => other,
    }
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
        assert_eq!(defaults.device.input_device, None);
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
