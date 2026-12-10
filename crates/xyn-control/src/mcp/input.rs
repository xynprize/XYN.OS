use std::{
    io::{self, Read},
    os::{fd::AsFd, unix::net::UnixStream},
};

use rustix::{
    event::{PollFd, PollFlags, poll},
    io::{Errno, read},
};

/// The executable is the sole stdin reader. Poll its descriptor and a wake
/// socket, so a writer failure interrupts even a partially received line.
pub(super) struct StdioInput<F> {
    stdin: F,
    output_closed: UnixStream,
}

impl<F> StdioInput<F> {
    pub(super) fn new(stdin: F, output_closed: UnixStream) -> Self {
        Self {
            stdin,
            output_closed,
        }
    }
}

impl<F: AsFd> Read for StdioInput<F> {
    /// O(bytes read), with an interruptible wait when stdin is idle.
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        loop {
            let mut fds = [
                PollFd::new(&self.stdin, PollFlags::IN),
                PollFd::new(&self.output_closed, PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Ok(_) => {}
                Err(Errno::INTR) => continue,
                Err(err) => return Err(err.into()),
            }
            if !fds[1].revents().is_empty() {
                return Err(io::Error::from(io::ErrorKind::BrokenPipe));
            }
            match read(&self.stdin, &mut *bytes) {
                Err(Errno::AGAIN | Errno::INTR) => continue,
                result => return result.map_err(Into::into),
            }
        }
    }
}
