use std::{env, io, path::PathBuf};
use xyn_protocol::Capabilities;

fn main() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: xyn-control-mcp [--scope read,edit] [absolute-socket-path]",
        )
    };
    let mut scope = None;
    let mut socket = None;
    while let Some(arg) = args.next() {
        if arg == "--scope" && scope.is_none() {
            let value = args
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or_else(invalid)?;
            scope = Some(
                value
                    .parse::<Capabilities>()
                    .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?,
            );
        } else if socket.is_none() && PathBuf::from(&arg).is_absolute() {
            socket = Some(PathBuf::from(arg));
        } else {
            return Err(invalid());
        }
    }
    let socket = socket
        .or_else(|| {
            env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("xyn/control.sock"))
        })
        .filter(|path| path.is_absolute())
        .ok_or_else(invalid)?;
    let scope = scope.unwrap_or_else(Capabilities::agent);
    xyn_control::mcp::serve_stdio(&socket, &scope)
}
