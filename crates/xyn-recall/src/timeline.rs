//! A read-only view of policy-managed capture and frame selections.

use std::{collections::BTreeMap, ops::Range};

use crate::{
    CaptureWorker, Disconnect, GapKind, Segment, SourceConfig,
    export::{ExportError, Gap},
    policy::{Descriptor, SourceId},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snap {
    Exact,
    Blocks,
}

#[derive(Debug)]
pub enum Error {
    UnknownSource,
    InvalidRange,
    Unauthorized,
    Unavailable,
    StaleSelection,
    Export(ExportError),
}

/// Metadata for the viewport. Buffered frames count only audio visible in it.
#[derive(Debug)]
pub struct Stream {
    pub descriptor: Descriptor,
    pub config: SourceConfig,
    pub authorized: bool,
    pub started: bool,
    pub retained: Range<u64>,
    pub buffered_frames: u64,
    pub gaps: Vec<Gap>,
    pub disconnect: Option<Disconnect>,
    frames_per_block: Option<u64>,
    generation: Option<u128>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSelection {
    pub(crate) source: SourceId,
    pub(crate) frames: Range<u64>,
    pub(crate) generation: Option<u128>,
}

impl FrameSelection {
    /// O(1). Identifies the capture stream on which to audition or export.
    pub fn source(&self) -> SourceId {
        self.source
    }

    /// O(1). Half-open sample-clock frame range.
    pub fn frames(&self) -> Range<u64> {
        self.frames.clone()
    }
}

#[derive(Debug)]
pub struct Timeline {
    viewport: Range<u64>,
    streams: BTreeMap<SourceId, Stream>,
    selection: Option<FrameSelection>,
}

impl Timeline {
    pub(crate) fn new(viewport: Range<u64>, streams: BTreeMap<SourceId, Stream>) -> Self {
        Self {
            viewport,
            streams,
            selection: None,
        }
    }

    /// O(1) to start iteration in source-ID order.
    pub fn streams(&self) -> impl Iterator<Item = &Stream> {
        self.streams.values()
    }

    /// O(1). No playback is started.
    pub fn selection(&self) -> Option<&FrameSelection> {
        self.selection.as_ref()
    }

    /// O(log streams). Block snapping rounds outward relative to the stream origin.
    /// The resulting range must fit inside the viewport.
    pub fn select(
        &mut self,
        source: SourceId,
        frames: Range<u64>,
        snap: Snap,
    ) -> Result<(), Error> {
        let stream = self.streams.get(&source).ok_or(Error::UnknownSource)?;
        if frames.is_empty() {
            return Err(Error::InvalidRange);
        }
        let frames = match snap {
            Snap::Exact => frames,
            Snap::Blocks => {
                let width = stream.frames_per_block.ok_or(Error::Unavailable)?;
                let origin = stream.config.first_frame;
                let start = frames
                    .start
                    .checked_sub(origin)
                    .ok_or(Error::InvalidRange)?;
                let end = frames.end.checked_sub(origin).ok_or(Error::InvalidRange)?;
                let start = origin + start / width * width;
                let end = end
                    .div_ceil(width)
                    .checked_mul(width)
                    .and_then(|end| origin.checked_add(end))
                    .ok_or(Error::InvalidRange)?;
                start..end
            }
        };
        if frames.start < self.viewport.start || frames.end > self.viewport.end {
            return Err(Error::InvalidRange);
        }
        self.selection = Some(FrameSelection {
            source,
            frames,
            generation: stream.generation,
        });
        Ok(())
    }

    /// O(1). Replaces the selection with a nonempty subrange.
    pub fn trim(&mut self, frames: Range<u64>) -> Result<(), Error> {
        let selection = self.selection.as_mut().ok_or(Error::InvalidRange)?;
        if frames.is_empty()
            || frames.start < selection.frames.start
            || frames.end > selection.frames.end
        {
            return Err(Error::InvalidRange);
        }
        selection.frames = frames;
        Ok(())
    }

    /// O(log streams + viewport gaps). Advisory snapshot for the export control.
    /// The policy worker checks the current grant and generation again at export.
    pub fn export_offer(&self) -> Option<&FrameSelection> {
        let selection = self.selection.as_ref()?;
        let stream = self.streams.get(&selection.source)?;
        (stream.authorized
            && stream.started
            && selection.frames.start >= stream.config.first_frame
            && selection.frames.end <= stream.retained.end
            && !stream.gaps.iter().any(|gap| {
                gap.kind == GapKind::PermissionDenied
                    && gap.frames.start < selection.frames.end
                    && selection.frames.start < gap.frames.end
            }))
        .then_some(selection)
    }
}

pub(crate) fn stream<const N: usize>(
    descriptor: Descriptor,
    config: SourceConfig,
    authorized: bool,
    worker: Option<&CaptureWorker<N>>,
    viewport: Range<u64>,
) -> Stream {
    let mut view = Stream {
        descriptor,
        config,
        authorized,
        started: worker.is_some(),
        retained: config.first_frame..config.first_frame,
        buffered_frames: 0,
        gaps: Vec::new(),
        disconnect: None,
        frames_per_block: crate::Geometry::new::<N>(config)
            .ok()
            .map(|g| g.frames_per_block),
        generation: None,
    };
    let Some(worker) = worker.filter(|_| authorized) else {
        if !viewport.is_empty() {
            view.gaps.push(Gap {
                kind: if authorized {
                    GapKind::Unavailable
                } else {
                    GapKind::PermissionDenied
                },
                frames: viewport,
            });
        }
        return view;
    };
    view.generation = Some(worker.generation);
    view.retained = worker.retention_start(worker.end_frame)..worker.end_frame;
    let segments = worker.read_frames(viewport).expect("validated viewport");
    view.disconnect = segments.disconnect;
    for segment in segments {
        match segment {
            Segment::Audio { frames, .. } => view.buffered_frames += frames.end - frames.start,
            Segment::Gap { kind, frames } => {
                if let Some(last) = view.gaps.last_mut()
                    && last.kind == kind
                    && last.frames.end == frames.start
                {
                    last.frames.end = frames.end;
                } else {
                    view.gaps.push(Gap { kind, frames });
                }
            }
        }
    }
    view
}

pub(crate) fn check<const N: usize>(
    worker: &CaptureWorker<N>,
    selection: &FrameSelection,
) -> Result<(), Error> {
    if selection.generation != Some(worker.generation) {
        return Err(Error::StaleSelection);
    }
    let read = worker
        .read_frames(selection.frames())
        .map_err(|_| Error::InvalidRange)?;
    if read.into_iter().any(|segment| {
        matches!(
            segment,
            Segment::Gap {
                kind: GapKind::PermissionDenied,
                ..
            }
        )
    }) {
        return Err(Error::Unauthorized);
    }
    Ok(())
}
