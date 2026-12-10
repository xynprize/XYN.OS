use std::{io, ops::Range};

use xyn_render::Renderer;

use crate::{ExportSelection, Result};

pub(super) struct Selection {
    range: Range<usize>,
    tail: Option<Tail>,
    written: usize,
}

struct Tail {
    limit: f32,
    hold: usize,
    quiet: usize,
}

impl Selection {
    pub(super) fn prepare(renderer: &mut Renderer, options: &ExportSelection) -> Result<Self> {
        let length = renderer.length_frames();
        let range = options.range.clone().unwrap_or(0..length);
        if range.end > length
            || range.start > range.end
            || (options.range.is_some() && range.is_empty())
        {
            return Err("range must be a nonempty half-open interval inside the render".into());
        }
        let tail = if options.tail {
            let rate = renderer.sample_rate() as usize;
            let limit = options.tail_threshold_db.unwrap_or(-60.0);
            let hold = options.tail_hold.unwrap_or((rate / 4).max(1));
            let max = options.tail_max.unwrap_or(rate.saturating_mul(10));
            let linear = 10.0_f32.powf(limit / 20.0);
            if !limit.is_finite() || limit > 0.0 || linear == 0.0 || hold == 0 {
                return Err("tail threshold must have a positive representable amplitude at or below 0 dBFS, and hold must be positive".into());
            }
            renderer.extend_with_silence(range.end, max)?;
            Some(Tail {
                limit: linear,
                hold,
                quiet: 0,
            })
        } else {
            if options.tail_threshold_db.is_some()
                || options.tail_hold.is_some()
                || options.tail_max.is_some()
            {
                return Err("tail controls require --tail until-silent".into());
            }
            None
        };
        Ok(Self {
            range,
            tail,
            written: 0,
        })
    }

    pub(super) fn programme(&self) -> u64 {
        self.range.len() as u64
    }

    pub(super) fn written(&self) -> usize {
        self.written
    }

    /// Stream matched spans of the mix and all stems. The cutoff scans one
    /// master sample frame at a time, independent of the render block size.
    /// This adds O(rendered frames) work and O(1) space.
    pub(super) fn stream(
        &mut self,
        renderer: &mut Renderer,
        mut submit: impl FnMut(&Renderer, Range<usize>) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut at = 0;
        while at < renderer.length_frames() {
            let block = renderer.next_block();
            let mut end = block.len();
            let mut done = false;
            if let Some(tail) = &mut self.tail {
                for (offset, frame) in block
                    .iter()
                    .enumerate()
                    .skip(self.range.end.saturating_sub(at))
                {
                    if frame.iter().all(|sample| sample.abs() < tail.limit) {
                        tail.quiet += 1;
                    } else {
                        tail.quiet = 0;
                    }
                    if tail.quiet == tail.hold {
                        end = offset + 1;
                        done = true;
                        break;
                    }
                }
            } else if self.range.end <= at + end {
                end = self.range.end.saturating_sub(at);
                done = true;
            }
            let region = self.range.start.saturating_sub(at)..end;
            if !region.is_empty() {
                self.written += region.len();
                submit(renderer, region)?;
            }
            if done {
                break;
            }
            at += end;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use xyn_render::{Clip, Frame, Processor, RenderPlan, Source, Track};

    use super::*;

    #[derive(Debug)]
    struct RingingTone {
        amplitude: f32,
        phase: usize,
    }

    impl Processor for RingingTone {
        fn process(&mut self, input: Frame) -> Frame {
            if input[0] != 0.0 {
                self.amplitude = 1.0;
            }
            // Quadrature at a quarter turn per frame makes the linked
            // sample peak exactly the exponentially decaying amplitude.
            let phase = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
            let frame = phase[self.phase].map(|sample| sample * self.amplitude);
            self.amplitude *= 0.5;
            self.phase = (self.phase + 1) % phase.len();
            frame
        }
    }

    #[test]
    fn decaying_tone_tail_stops_on_the_hold_frame_or_cap() {
        for block in [1, 2, 5, 8192] {
            for (max, expected) in [(100, 4), (2, 2), (0, 0)] {
                let mut plan = RenderPlan::new(48_000, 8, block);
                plan.sources.insert(
                    "trigger".into(),
                    Source {
                        channels: 1,
                        samples: Arc::new([0.2; 8]),
                    },
                );
                let mut track = Track::bus("trigger");
                track.clips.push(Clip::new("trigger", 0, 8));
                plan.tracks.push(track);
                plan.master.inserts.push(Box::new(RingingTone {
                    amplitude: 0.0,
                    phase: 0,
                }));
                let mut renderer = plan.prepare().unwrap();
                let mut selection = Selection::prepare(
                    &mut renderer,
                    &ExportSelection {
                        range: Some(0..1),
                        tail: true,
                        tail_threshold_db: Some(-12.0),
                        tail_hold: Some(3),
                        tail_max: Some(max),
                        ..ExportSelection::default()
                    },
                )
                .unwrap();
                let mut output = Vec::new();
                selection
                    .stream(&mut renderer, |renderer, range| {
                        output.extend_from_slice(&renderer.current_block()[range]);
                        Ok(())
                    })
                    .unwrap();
                assert_eq!(output.len(), 1 + expected, "block {block}, cap {max}");
                assert!(output.iter().enumerate().all(|(i, frame)| {
                    frame[0].abs().max(frame[1].abs()) == 0.5_f32.powi(i as i32)
                }));
            }
        }
    }

    #[test]
    fn until_silent_defaults_are_rate_relative() {
        for rate in [44_100, 48_000, 96_000] {
            let mut renderer = RenderPlan::new(rate, 8, 64).prepare().unwrap();
            let selection = Selection::prepare(
                &mut renderer,
                &ExportSelection {
                    tail: true,
                    ..ExportSelection::default()
                },
            )
            .unwrap();
            let tail = selection.tail.unwrap();
            assert!((tail.limit - 0.001).abs() < f32::EPSILON);
            assert_eq!(tail.hold, rate as usize / 4);
            assert_eq!(renderer.length_frames(), 8 + 10 * rate as usize);
        }
    }
}
