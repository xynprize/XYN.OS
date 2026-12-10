use std::{collections::BTreeMap, sync::Arc};

use crate::{Clip, Error, Fade, FadeCurve, Frame, Point, Source};

impl FadeCurve {
    /// Evaluate a fade-in at normalized progress from zero through one.
    pub fn level(self, progress: f32) -> f32 {
        let progress = progress.clamp(0.0, 1.0);
        match self {
            Self::Linear => progress,
            Self::EqualPower => progress.sqrt(),
            Self::Exponential => ((4.0 * progress).exp2() - 1.0) / 15.0,
        }
    }
}

#[derive(Debug)]
struct PreparedClip {
    clip: Clip,
    end: usize,
    channels: usize,
    samples: Arc<[f32]>,
}

impl PreparedClip {
    fn new(clip: Clip, track: &str, sources: &BTreeMap<String, Source>) -> Result<Self, Error> {
        let invalid = |reason| Error::InvalidClip {
            track: track.into(),
            source: clip.source.clone(),
            reason,
        };
        let source = sources
            .get(&clip.source)
            .ok_or_else(|| invalid("source does not exist"))?;
        let end = clip
            .timeline_start
            .checked_add(clip.length)
            .ok_or_else(|| invalid("timeline end overflows"))?;
        let source_frames = source.samples.len() / source.channels;
        if clip.length == 0
            || clip
                .source_offset
                .checked_add(clip.length)
                .is_none_or(|end| end > source_frames)
        {
            return Err(invalid("source range is empty or out of bounds"));
        }
        if !crate::valid_gain(clip.gain) {
            return Err(invalid("gain must be finite and nonnegative"));
        }
        if [clip.fade_in, clip.fade_out]
            .into_iter()
            .flatten()
            .any(|fade| fade.frames == 0 || fade.frames > clip.length)
        {
            return Err(invalid("fade length must be within the clip"));
        }
        Ok(Self {
            clip,
            end,
            channels: source.channels,
            samples: Arc::clone(&source.samples),
        })
    }

    fn sample(&self, frame: usize) -> Frame {
        let offset = frame - self.clip.timeline_start;
        let index = (self.clip.source_offset + offset) * self.channels;
        let left = self.samples[index];
        let right = self.samples[index + self.channels - 1];
        let mut gain = self.clip.gain;
        gain *= fade_gain(self.clip.fade_in, offset);
        gain *= fade_gain(self.clip.fade_out, self.clip.length - 1 - offset);
        [left * gain, right * gain]
    }
}

fn progress(offset: usize, length: usize) -> f32 {
    (offset as f64 / (length - 1) as f64) as f32
}

pub(crate) fn fade_gain(fade: Option<Fade>, offset: usize) -> f32 {
    match fade {
        Some(Fade { frames: 1, .. }) if offset == 0 => 0.0,
        Some(fade) if offset < fade.frames => fade.curve.level(progress(offset, fade.frames)),
        _ => 1.0,
    }
}

/// Later clips crossfade over the prior active mix. If a later clip ends
/// before the prior material, it fades back to that material at its end.
fn transition(start: usize, end: usize, prior_end: usize, frame: usize) -> f32 {
    let length = end.min(prior_end) - start;
    let offset = frame - start;
    if length == 1 || (end < prior_end && length == 2) {
        return 0.5;
    }
    if end < prior_end {
        let distance_to_edge = offset.min(length - 1 - offset);
        return (distance_to_edge as f64 / ((length - 1) / 2) as f64) as f32;
    }
    progress(offset, length)
}

#[derive(Debug)]
pub(crate) struct Clips {
    clips: Vec<PreparedClip>,
    next: usize,
    active: Vec<usize>,
}

impl Clips {
    pub(crate) fn new(
        clips: Vec<Clip>,
        track: &str,
        sources: &BTreeMap<String, Source>,
    ) -> Result<Self, Error> {
        let mut clips = clips
            .into_iter()
            .map(|clip| PreparedClip::new(clip, track, sources))
            .collect::<Result<Vec<_>, _>>()?;
        // Stable ties follow the supplied clip order.
        clips.sort_by_key(|clip| clip.clip.timeline_start);
        let active = Vec::with_capacity(clips.len());
        Ok(Self {
            clips,
            next: 0,
            active,
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    /// O(active clips + newly starting clips) for a sequential frame.
    pub(crate) fn sample(&mut self, frame: usize) -> Frame {
        self.active.retain(|&index| self.clips[index].end > frame);
        while self
            .clips
            .get(self.next)
            .is_some_and(|clip| clip.clip.timeline_start == frame)
        {
            self.active.push(self.next);
            self.next += 1;
        }
        let mut mixed = [0.0; 2];
        let mut prior_end = 0;
        for &index in &self.active {
            let clip = &self.clips[index];
            let input = clip.sample(frame);
            if prior_end > frame {
                let blend = transition(clip.clip.timeline_start, clip.end, prior_end, frame);
                let old = FadeCurve::EqualPower.level(1.0 - blend);
                let new = FadeCurve::EqualPower.level(blend);
                mixed = mixed.map(|value| value * old);
                crate::add(&mut mixed, input, new);
            } else {
                mixed = input;
            }
            prior_end = prior_end.max(clip.end);
        }
        mixed
    }
}

#[derive(Debug)]
pub(crate) struct Lane {
    points: Vec<Point>,
    left: usize,
    fallback: f32,
}

impl Lane {
    pub(crate) fn new(
        points: Vec<Point>,
        fallback: f32,
        valid: impl Fn(f32) -> bool,
        id: &str,
    ) -> Result<Self, Error> {
        if points.windows(2).any(|pair| pair[0].frame >= pair[1].frame)
            || points.iter().any(|point| !valid(point.value))
        {
            return Err(Error::InvalidTrack {
                id: id.into(),
                reason: "automation needs strictly increasing frames and valid values",
            });
        }
        Ok(Self {
            points,
            left: 0,
            fallback,
        })
    }

    /// O(1 + breakpoints passed) at a nondecreasing program frame.
    pub(crate) fn sample(&mut self, frame: usize) -> f32 {
        while self
            .points
            .get(self.left + 1)
            .is_some_and(|point| point.frame <= frame)
        {
            self.left += 1;
        }
        let Some(left) = self.points.get(self.left) else {
            return self.fallback;
        };
        let Some(right) = self.points.get(self.left + 1) else {
            return left.value;
        };
        if frame <= left.frame {
            return left.value;
        }
        let fraction = (frame - left.frame) as f64 / (right.frame - left.frame) as f64;
        let (left, right) = (f64::from(left.value), f64::from(right.value));
        (left + fraction * (right - left)) as f32
    }
}
