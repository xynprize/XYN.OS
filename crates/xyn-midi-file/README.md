# Standard MIDI Files

`read` accepts type 0 and 1 Standard MIDI Files with metrical timing.
`write` serializes type 1. The neutral representation lives in this crate
and contains notes, tempo and meter events per track. Other event types
are ignored when importing.

Starts and ends are rounded independently to the nearest tick at 960 PPQ,
with exact halves rounding up. Length is rounded end minus rounded start.
Repeated notes pair first in, first out for a given track, channel and pitch.
Note-on with zero velocity acts as note-off. Orphan note-offs are ignored.
Open notes end at the end-of-track event. Export rejects nested same-pitch
intervals whose individual lengths cannot survive FIFO pairing.

Limits are 128 tracks, one million events including running-status events,
and 16 MiB of encoded bytes. Deltas use at most four VLQ bytes. Midly 0.5.3
uses its strict parser mode and carries the Unlicense, which is compatible
with AGPL-3.0-or-later.
