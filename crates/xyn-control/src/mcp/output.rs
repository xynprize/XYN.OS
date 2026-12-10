use std::{
    io::{self, Write},
    net::Shutdown,
    os::fd::AsFd,
    os::unix::net::UnixStream,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    io::{Errno, write},
};

use serde_json::Value;

const OUTPUT_TIMEOUT: Duration = Duration::from_secs(1);

pub(super) struct Responses<W> {
    writer: Mutex<Option<W>>,
    wake_input: Option<UnixStream>,
}

impl<W: Write> Responses<W> {
    pub(super) fn new(writer: W, wake_input: Option<UnixStream>) -> Self {
        Self {
            writer: Mutex::new(Some(writer)),
            wake_input,
        }
    }

    fn lock(&self) -> io::Result<MutexGuard<'_, Option<W>>> {
        self.writer
            .lock()
            .map_err(|_| io::Error::other("MCP output lock poisoned"))
    }

    /// Admit a request only while output can still acknowledge it.
    pub(super) fn require_open(&self) -> io::Result<()> {
        self.lock()?
            .as_ref()
            .map(|_| ())
            .ok_or(io::ErrorKind::BrokenPipe.into())
    }

    /// O(line bytes). Any partial write makes the output terminal.
    pub(super) fn write(&self, response: &Value) -> io::Result<()> {
        let mut line = serde_json::to_vec(response).map_err(io::Error::other)?;
        line.push(b'\n');
        let mut output = self.lock()?;
        let writer = output.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        let result = writer.write_all(&line).and_then(|()| writer.flush());
        if result.is_err() {
            output.take();
            if let Some(wake) = &self.wake_input {
                let _ = wake.shutdown(Shutdown::Write);
            }
        }
        result
    }
}

pub(super) struct TimedOutput<F: AsFd> {
    fd: F,
    flags: OFlags,
}

impl<F: AsFd> TimedOutput<F> {
    pub(super) fn new(fd: F) -> io::Result<Self> {
        let flags = fcntl_getfl(&fd)?;
        fcntl_setfl(&fd, flags | OFlags::NONBLOCK)?;
        Ok(Self { fd, flags })
    }
}

impl<F: AsFd> Drop for TimedOutput<F> {
    fn drop(&mut self) {
        let _ = fcntl_setfl(&self.fd, self.flags);
    }
}

impl<F: AsFd> Write for TimedOutput<F> {
    /// O(line bytes) with a single deadline for the entire JSON line.
    fn write(&mut self, mut bytes: &[u8]) -> io::Result<usize> {
        let deadline = Instant::now() + OUTPUT_TIMEOUT;
        let len = bytes.len();
        while !bytes.is_empty() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::from(io::ErrorKind::TimedOut));
            }
            match write(&self.fd, bytes) {
                Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
                Ok(count) => bytes = &bytes[count..],
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => {
                    let mut fd = [PollFd::new(&self.fd, PollFlags::OUT)];
                    let timeout = Timespec::try_from(remaining).map_err(io::Error::other)?;
                    match poll(&mut fd, Some(&timeout)) {
                        Ok(_) | Err(Errno::INTR) => {}
                        Err(err) => return Err(err.into()),
                    }
                }
                Err(err) => return Err(err.into()),
            }
        }
        Ok(len)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
