//! Explicit off-thread capture through an installed pw-record process.

use std::{
    io::{self, Read},
    num::NonZeroU64,
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

use crate::{CaptureWorker, PushOutcome, policy::Session};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// Serial of the exact PipeWire node classified by the policy adapter.
    pub serial: NonZeroU64,
    pub monitor_sink: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    NotAuthorized,
    Busy,
    Io(io::ErrorKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Poll {
    Idle,
    Captured { blocks: usize },
    Revoked,
    Disconnected,
}

#[derive(Debug)]
pub(crate) struct LiveChild {
    child: Child,
    stopped: bool,
}

impl LiveChild {
    pub(crate) fn stop(&mut self) {
        if !self.stopped {
            let _ = self.child.kill();
            self.stopped = true;
        }
    }
}

impl Drop for LiveChild {
    fn drop(&mut self) {
        self.stop();
        let _ = self.child.wait();
    }
}

#[derive(Debug)]
pub struct Tap<'a, 'source, const N: usize> {
    session: &'a mut Session<'source, N>,
    stdout: ChildStdout,
    bytes: [u8; 4],
    byte_count: usize,
    block: Box<[f32; N]>,
    sample_count: usize,
    ended: Option<Poll>,
}

impl<'a, 'source, const N: usize> Tap<'a, 'source, N> {
    /// Explicit opt-in for the already registered and authorized source.
    /// Starts the child off-thread and allocates O(N) staging samples.
    pub fn start(
        session: &'a mut Session<'source, N>,
        target: Target,
        tick: u64,
    ) -> Result<Self, Error> {
        Self::with_program(session, target, tick, Path::new("pw-record"))
    }

    pub fn with_program(
        session: &'a mut Session<'source, N>,
        target: Target,
        tick: u64,
        program: &Path,
    ) -> Result<Self, Error> {
        let block = vec![0.0; N].into_boxed_slice().try_into().unwrap();
        let authority = session.authority;
        let mut slot = authority.live_child.lock().unwrap();
        authority.tick(tick);
        if !session.live_allowed() {
            return Err(Error::NotAuthorized);
        }
        if slot.is_some() {
            return Err(Error::Busy);
        }
        let config = session.worker().config();
        let properties = if target.monitor_sink {
            "{ node.dont-fallback = true node.dont-reconnect = true stream.capture.sink = true }"
        } else {
            "{ node.dont-fallback = true node.dont-reconnect = true }"
        };
        let mut live = LiveChild {
            child: Command::new(program)
                .args(["--raw", "--format", "f32", "--target"])
                .arg(target.serial.to_string())
                .args(["--properties", properties, "--rate"])
                .arg(config.sample_rate.to_string())
                .arg("--channels")
                .arg(config.channels.to_string())
                .arg("-")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| Error::Io(error.kind()))?,
            stopped: false,
        };
        let stdout = live.child.stdout.take().expect("piped");
        let set_nonblocking = || fcntl_setfl(&stdout, fcntl_getfl(&stdout)? | OFlags::NONBLOCK);
        set_nonblocking().map_err(|error| Error::Io(io::Error::from(error).kind()))?;
        *slot = Some(live);
        Ok(Self {
            session,
            stdout,
            bytes: [0; 4],
            byte_count: 0,
            block,
            sample_count: 0,
            ended: None,
        })
    }

    /// Read up to 8 KiB and decode O(bytes + N per complete block) work.
    /// Pump from the control plane at the desired capture cadence.
    pub fn poll(&mut self, tick: u64) -> Result<Poll, Error> {
        if let Some(outcome) = self.ended {
            return Ok(outcome);
        }
        self.session.worker().drain();
        let authority = self.session.authority;
        let mut slot = authority.live_child.lock().unwrap();
        authority.tick(tick);
        if !authority.allowed() || slot.as_ref().is_some_and(|live| live.stopped) {
            let child = slot.take();
            drop(slot);
            self.finish(child, Poll::Revoked);
            return Ok(Poll::Revoked);
        }
        let mut buffer = [0; 8192];
        let count = match self.stdout.read(&mut buffer) {
            Ok(0) => {
                let child = slot.take();
                drop(slot);
                self.finish(child, Poll::Disconnected);
                return Ok(Poll::Disconnected);
            }
            Ok(count) => count,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                return Ok(Poll::Idle);
            }
            Err(e) => {
                let child = slot.take();
                drop(slot);
                self.finish(child, Poll::Disconnected);
                return Err(Error::Io(e.kind()));
            }
        };
        let mut blocks = 0;
        for &byte in &buffer[..count] {
            self.bytes[self.byte_count] = byte;
            self.byte_count += 1;
            if self.byte_count != self.bytes.len() {
                continue;
            }
            self.byte_count = 0;
            self.block[self.sample_count] = f32::from_ne_bytes(self.bytes);
            self.sample_count += 1;
            if self.sample_count == N {
                self.sample_count = 0;
                if self.session.push(tick, &self.block) == PushOutcome::Queued {
                    blocks += 1;
                }
                self.session.worker().drain();
            }
        }
        Ok(if blocks == 0 {
            Poll::Idle
        } else {
            Poll::Captured { blocks }
        })
    }

    pub fn worker(&mut self) -> &mut CaptureWorker<N> {
        self.session.worker()
    }

    pub fn child_pid(&self) -> Option<u32> {
        self.session
            .authority
            .live_child
            .lock()
            .unwrap()
            .as_ref()
            .map(|live| live.child.id())
    }

    fn finish(&mut self, child: Option<LiveChild>, outcome: Poll) {
        // Reap the signalled child before publishing a terminal observation.
        drop(child);
        self.session.disconnect_live();
        self.ended = Some(outcome);
    }
}

impl<const N: usize> Drop for Tap<'_, '_, N> {
    fn drop(&mut self) {
        if self.ended.is_none() {
            let authority = self.session.authority;
            let child = authority.live_child.lock().unwrap().take();
            self.finish(child, Poll::Disconnected);
        }
    }
}
