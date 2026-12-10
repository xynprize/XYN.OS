# MIDI scheduling contract

## Model and calls

| Item | Contract |
|---|---|
| `PPQ` | 960 ticks per quarter note. |
| `Meter`, `TempoPoint` | Meter supplies positive `numerator` and power-of-two `denominator`. A point supplies `tick`, positive `micros_per_quarter` and `meter`. |
| `TempoMap::new(sample_rate, points)` | Positive rate, first point at zero, strictly increasing ticks. Integrates exact fractional sample positions in O(points) space and time. The caller supplies the initial tempo. |
| `TempoMap::sample_rate()`, `frame_at(tick)`, `meter_at(tick)` | The rate is O(1) and lookup is O(log points). Sample conversion rounds once to nearest, ties up. |
| `Message`, `Event` | `NoteOn`/`NoteOff` use `channel`, `key`, `velocity`. `ControlChange` uses `channel`, `controller`, `value`. Channels are 0–15 and other MIDI bytes 0–127. An `Event` adds its `tick`. |
| `ScheduledEvent`, `BlockReport` | Output carries frame `offset` inside its block and a `message`. Default is a zero-offset note-off placeholder. The report carries the `written` prefix length and `dropped_note_ons` count, both zero by default. |
| `LoopRegion`, `Scheduler::set_loop(region)` | A half-open tick range defined by `start_tick`, `end_tick`. Converted bounds must span at least a sample. `None` clears the loop. |
| `Scheduler::new(tempo, events, capacity)` | Specifies the input event limit and preallocates a schedule and active-note tracking. Starts stopped at frame zero with no loop. |
| `Scheduler::play()`, `stop()`, `seek(frame)`, `seek_tick(tick)` | `play` enables playback. Stop and seek queue releases at the start of the next nonempty block. Seek resumes at or after the destination. Tick seek performs a tempo lookup. |
| `Scheduler::process_block(start_frame, frames, out)` | `start_frame` is the contiguous callback clock. The program playhead is separate. Output fills the written prefix of a caller-owned slice. A zero-frame call consumes no events. |
| `Scheduler::playhead()`, `total_dropped_note_ons()` | O(1) program frame and cumulative saturating drop count. |

Only starts ahead of a same-sample release move. Controllers and
releases retain their relative order. Velocity-zero note-on acts as note-off. Overlapping
same-key/channel notes pair FIFO. A note interval that quantizes to zero
samples produces no sounding note. Loop wrap, stop and seek release
sounding keys and active hold pedals (CC64, 66 and 69). A wrap exactly on a
block boundary releases at offset zero of the next block.

When limited by the output slice, the scheduler reserves controllers and
releases, then admits note-ons with space for any release they need in
that block. CC 123 clears notes on its channel without a separate
release, and each prior note leaving by CC 123 or its own scheduled
release contributes at most one admission credit. Dropped starts
produce no paired releases. `Error` is
`InvalidTempoMap`, `InvalidEvent`, `InvalidLoop`, `EventCapacity`,
`FrameOverflow`, `NoncontiguousClock { expected, actual }`, or
`InsufficientOutput { required, available }`. The last error preserves
the block for retry with a larger slice.

## Real-time and verification

Prepare maps and schedule storage on the control thread. Schedule
preparation is O(events × (log events + log tempo points)) time and
O(events) auxiliary storage. Each block uses O(1) scratch space and
O(spans × log(events + 1) + visited events + emitted releases) work, plus a scan of active notes for first-span preflight and per CC 123.
Loop wraps split spans. Seeking locates the new event range in O(log events)
on the next block. Process and transport state changes use prepared
storage without allocation, locks or syscalls. Reclaim schedules off RT.

Tests exercise closed-form positions, long timelines, block-size invariance
and note/pedal releases. Native callback budgets, the device clock,
instrument interpretation and audible timing await integration tests.

**Architect question.** Which adapter owns the audio-clock mapping,
schedule swaps, tempo edits and sizing of the node's output buffer?
