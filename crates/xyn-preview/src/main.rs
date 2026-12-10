//! Silent preview of the control service for test guests.
//!
//! It serves the real session, project model, history, events and project
//! storage on the local socket that `xyn`, `xyn-tui` and `xyn-control-mcp`
//! use, with an engine that acknowledges edits and makes no sound. It lets a
//! guest show the clients working before an engine adapter exists, and is
//! replaced by the real daemon then. It records nothing and loads no plugins.

use std::{
    env, fs, io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
};

use serde_json::Value;
use xyn_control::{
    EngineControl, Session,
    storage::RootedProjectStore,
    unix::{LocalListener, serve_client},
};
use xyn_protocol::{
    Command, Error, ErrorCode, LaunchPlan, TransportCommand, TransportMode, TransportState,
};

const USAGE: &str = "usage: xyn-control-preview [--projects ABSOLUTE-DIR]";

/// Acknowledges every validated edit and keeps transport state without audio.
#[derive(Default)]
struct Silent {
    transport: TransportState,
}

impl EngineControl for Silent {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }

    fn apply_transaction(&mut self, _: &[Command]) -> Result<(), (Option<usize>, Error)> {
        Ok(())
    }

    fn transport(&mut self, command: TransportCommand) -> Result<TransportState, Error> {
        match command {
            TransportCommand::Play => self.transport.mode = TransportMode::Playing,
            TransportCommand::Stop => self.transport.mode = TransportMode::Stopped,
            TransportCommand::Record => {
                return Err(Error {
                    code: ErrorCode::Unsupported,
                    message: "the silent preview service has no audio engine to record with".into(),
                    cycle_path: Vec::new(),
                });
            }
            TransportCommand::Seek(tick) => self.transport.position_ticks = tick,
            TransportCommand::SetTempo(bpm) => self.transport.bpm = bpm,
        }
        Ok(self.transport)
    }

    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }

    fn launch_session(&mut self, _: &LaunchPlan) -> Result<(), Error> {
        Ok(())
    }

    /// No plugin is ever instantiated, so any descriptor can be named.
    fn has_plugin_descriptor(&self, _: &str) -> bool {
        true
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn absolute(path: PathBuf, what: &str) -> io::Result<PathBuf> {
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(invalid(format!("{what} must be an absolute path")))
    }
}

/// Bind the runtime socket. A socket file left by a service that died is
/// replaced; one that still accepts connections belongs to a running service.
fn bind(runtime: &Path) -> io::Result<LocalListener> {
    match LocalListener::bind(runtime) {
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
            let socket = runtime.join("control.sock");
            if UnixStream::connect(&socket).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!(
                        "a control service is already running at {}",
                        socket.display()
                    ),
                ));
            }
            fs::remove_file(&socket)?;
            LocalListener::bind(runtime)
        }
        result => result,
    }
}

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let mut projects = None;
    while let Some(arg) = args.next() {
        match (arg.to_str(), projects.is_none()) {
            (Some("--projects"), true) => {
                let dir = args.next().ok_or_else(|| invalid(USAGE))?;
                projects = Some(absolute(dir.into(), "--projects")?);
            }
            (Some("--help" | "-h"), _) => {
                println!("{USAGE}");
                return Ok(());
            }
            _ => return Err(invalid(USAGE)),
        }
    }
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| invalid("set XDG_RUNTIME_DIR"))
        .and_then(|dir| absolute(dir, "XDG_RUNTIME_DIR"))?
        .join("xyn");
    let projects = match projects {
        Some(dir) => dir,
        None => env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| invalid("set HOME or pass --projects"))
            .and_then(|home| absolute(home, "HOME"))?
            .join("XynOS/Projects"),
    };
    fs::create_dir_all(&projects)?;
    let mut session =
        Session::new(Silent::default()).with_project_store(RootedProjectStore::new(&projects)?);
    let listener = bind(&runtime)?;
    eprintln!(
        "xyn-control-preview: silent preview, no audio engine; socket {}, projects {}",
        listener.path().display(),
        projects.display()
    );
    loop {
        match listener.accept() {
            Ok(stream) => {
                if let Err(error) = serve_client(stream, &mut session) {
                    eprintln!("xyn-control-preview: client: {error}");
                }
            }
            Err(error) => eprintln!("xyn-control-preview: accept: {error}"),
        }
    }
}
