# MIDI event scheduler

Prepare `TempoMap` and `Scheduler` on the control thread. Tempo points
use 960 PPQ and include the tempo in microseconds per quarter note and the
meter. An adapter can map Codex 2's project tempo map to these types.
Conversion accumulates exact rational sample positions across segments.
Only the final position rounds to the nearest sample, with ties up.

Pass the contiguous audio callback clock in `start_frame`, the number
of frames in the current block, and a caller-owned output slice. The
written prefix contains sample offsets relative to the block start. The
program playhead starts at zero and is controlled by play, stop, seek
and the optional half-open loop. After seek, events resume at or after
the target frame.

Note-on with zero velocity acts as note-off. Same-channel, same-key
overlaps pair FIFO. Intervals that quantize to zero samples have no
sounding note. Scheduled note-offs precede new note-ons at the same
sample. Stop, seek and loop wrap release all held notes and reset hold
pedals. A wrap exactly at a block boundary releases at offset zero of
the following block.

The constructor takes an explicit capacity for the input event list.
Active-note storage is allocated during construction, and the supplied
output slice sets the per-block emission budget. The scheduler reserves
space for controllers and required note-offs, including releases needed
by newly accepted note-ons. When space runs out, it drops new note-ons
and reports both block and cumulative counts. An output slice too small
for mandatory events returns `InsufficientOutput` with the required size.
That block can be retried with the same start frame and a larger slice.

There are no runtime dependencies. The test-only allocation counter uses
the workspace's locked MIT-compatible package.
