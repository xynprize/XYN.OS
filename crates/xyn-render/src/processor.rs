use std::fmt::Debug;

use crate::{Error, Frame};

/// An offline reference insert. Its reported latency must be constant from
/// prepare through the end of the render. A delaying insert starts with silence.
/// Implementations may allocate in prepare. Process must be deterministic and
/// cannot allocate, lock, perform I/O, or make syscalls.
pub trait Processor: Debug {
    fn prepare(&mut self, _sample_rate: u32) -> Result<(), Error> {
        Ok(())
    }

    fn latency_samples(&self) -> usize {
        0
    }

    /// A fresh instance when a processor is linear and its transform
    /// can be applied independently to each stem. Default is unsupported.
    fn stem_copy(&self) -> Option<Box<dyn Processor>> {
        None
    }

    fn process(&mut self, input: Frame) -> Frame;
}

#[derive(Debug)]
pub struct Gain(pub f32);

impl Processor for Gain {
    fn prepare(&mut self, _: u32) -> Result<(), Error> {
        if !self.0.is_finite() {
            return Err(Error::InvalidPlan("insert gain must be finite"));
        }
        Ok(())
    }

    fn stem_copy(&self) -> Option<Box<dyn Processor>> {
        Some(Box::new(Self(self.0)))
    }

    fn process(&mut self, input: Frame) -> Frame {
        input.map(|sample| sample * self.0)
    }
}

#[derive(Debug, Default)]
pub struct Polarity;

impl Processor for Polarity {
    fn stem_copy(&self) -> Option<Box<dyn Processor>> {
        Some(Box::new(Self))
    }

    fn process(&mut self, input: Frame) -> Frame {
        input.map(|sample| -sample)
    }
}

#[derive(Debug)]
pub struct Delay {
    samples: usize,
    line: DelayLine,
}

impl Delay {
    pub fn new(samples: usize) -> Self {
        Self {
            samples,
            line: DelayLine::default(),
        }
    }
}

impl Processor for Delay {
    fn prepare(&mut self, _: u32) -> Result<(), Error> {
        self.line = DelayLine::new(self.samples)?;
        Ok(())
    }

    fn latency_samples(&self) -> usize {
        self.samples
    }

    fn stem_copy(&self) -> Option<Box<dyn Processor>> {
        Some(Box::new(Self::new(self.samples)))
    }

    fn process(&mut self, input: Frame) -> Frame {
        self.line.push(input)
    }
}

#[derive(Debug, Default)]
pub(crate) struct DelayLine {
    frames: Vec<Frame>,
    cursor: usize,
}

impl DelayLine {
    pub(crate) fn new(samples: usize) -> Result<Self, Error> {
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(samples)
            .map_err(|_| Error::Allocation("audio delay line"))?;
        frames.resize(samples, [0.0; 2]);
        Ok(Self { frames, cursor: 0 })
    }

    /// O(1) delay update using a preallocated ring.
    pub(crate) fn push(&mut self, frame: Frame) -> Frame {
        let Some(slot) = self.frames.get_mut(self.cursor) else {
            return frame;
        };
        let delayed = std::mem::replace(slot, frame);
        self.cursor += 1;
        if self.cursor == self.frames.len() {
            self.cursor = 0;
        }
        delayed
    }
}
