use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;

fn main() -> io::Result<()> {
    let mut socket = UnixStream::connect("control.sock")?;
    let msg = br#"{"apiVersion":1,"requestId":"watch","command":"events.subscribe","args":{"kinds":["transport","engine"]}}"#;
    socket.write_all(&(msg.len() as u32).to_be_bytes())?;
    socket.write_all(msg)?;
    let mut header = [0; 4];
    let mut payload = [0; 8192];
    let mut stdout = io::stdout().lock();
    loop {
        socket.read_exact(&mut header)?;
        let size = u32::from_be_bytes(header) as usize;
        if size == 0 || size > payload.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        socket.read_exact(&mut payload[..size])?;
        stdout.write_all(&payload[..size])?;
        stdout.write_all(b"\n")?;
    }
}
