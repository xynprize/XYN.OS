use std::{
    env, io,
    os::unix::net::{SocketAddr, UnixDatagram},
    path::Path,
    time::{Duration, Instant},
};

pub(super) struct Notify {
    target: Option<(UnixDatagram, SocketAddr)>,
    watchdog: Option<Duration>,
    last_ping: Instant,
}

impl Notify {
    pub(super) fn from_environment() -> io::Result<Self> {
        let target = env::var_os("NOTIFY_SOCKET")
            .filter(|path| !path.is_empty())
            .map(|path| {
                let addr = address(Path::new(&path))?;
                let socket = UnixDatagram::unbound()?;
                socket.set_nonblocking(true)?;
                Ok::<_, io::Error>((socket, addr))
            })
            .transpose()?;
        let watchdog = target.as_ref().and_then(|_| watchdog_interval());
        Ok(Self {
            target,
            watchdog,
            last_ping: Instant::now(),
        })
    }

    pub(super) fn ready(&mut self) -> io::Result<()> {
        self.send(b"READY=1")?;
        self.last_ping = Instant::now();
        Ok(())
    }

    pub(super) fn stopping(&self) -> io::Result<()> {
        self.send(b"STOPPING=1")
    }

    pub(super) fn wait(&self, poll: Duration) -> Duration {
        self.watchdog.map_or(poll, |interval| {
            poll.min(interval.saturating_sub(self.last_ping.elapsed()))
        })
    }

    /// Called only between dispatches on the session owner.
    pub(super) fn ping_if_due(&mut self) {
        if self
            .watchdog
            .is_some_and(|interval| self.last_ping.elapsed() >= interval)
        {
            self.last_ping = Instant::now();
            if let Err(err) = self.send(b"WATCHDOG=1") {
                eprintln!("xynd: watchdog notification failed: {err}");
            }
        }
    }

    fn send(&self, message: &[u8]) -> io::Result<()> {
        if let Some((socket, address)) = &self.target {
            socket.send_to_addr(message, address)?;
        }
        Ok(())
    }
}

fn watchdog_interval() -> Option<Duration> {
    if let Some(pid) = env::var_os("WATCHDOG_PID")
        && pid.to_str().and_then(|pid| pid.parse::<u32>().ok()) != Some(std::process::id())
    {
        return None;
    }
    let micros: u64 = env::var("WATCHDOG_USEC").ok()?.parse().ok()?;
    (micros != 0).then(|| Duration::from_micros((micros / 2).max(1)))
}

fn address(path: &Path) -> io::Result<SocketAddr> {
    if path.is_absolute() {
        return SocketAddr::from_pathname(path);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::linux::net::SocketAddrExt;
        use std::os::unix::ffi::OsStrExt;
        if let Some(name) = path.as_os_str().as_bytes().strip_prefix(b"@") {
            return SocketAddr::from_abstract_name(name);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "NOTIFY_SOCKET must be an absolute or abstract address",
    ))
}
