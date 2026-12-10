# Standard MIDI file contract

- `PPQ = 960`, `MAX_TRACKS = 128`, `MAX_EVENTS = 1_000_000` (including running-status events), and `MAX_BYTES = 16 MiB`. Each encoded delta must fit a four-byte VLQ.
- `Note` has `start`, `length`, `channel` (0–15), `pitch` (0–127) and `velocity` (1–127). `Tempo` has `tick` and `micros_per_quarter` (1–0xFFFFFF). `Meter` has `tick`, positive `numerator`, `denominator_power` (denominator is 2 to that power), `clocks_per_click` and `thirty_seconds_per_quarter`.
- `Track` has `notes`, `tempos`, `meters` and optional `end_tick`. Imported tracks have an explicit end. A default track has empty event lists and derives its written end from the last event, or zero for an empty track.
- `read(bytes)` accepts an SMF type 0 or 1 header with positive metrical PPQ and returns neutral tracks. It rescales start and end independently to nearest 960 PPQ, ties up. Note-ons with zero velocity are releases. Same-channel, same-pitch overlaps pair FIFO. Orphan releases are ignored and held notes close at the end-of-track event. Tempo and meter events are retained per track. Other valid events are skipped.
- `write(tracks)` emits SMF type 1 at 960 PPQ. An explicit track end preserves trailing rests and silent tracks. An end before the final event, an excessive delta, and same-key intervals whose lengths cannot round-trip FIFO are rejected.

`Error` variants are `Truncated` (chunk extent or missing end), `Malformed`
(invalid semantics including short tempo/meter payloads), `Syntax`
(wrapped Midly parse error), `Unsupported` (e.g. type 2 or SMPTE),
`Limit`, `UnrepresentableOverlap` and `Io`. Wrong track counts and trailing
event data after end-of-track are errors.

Reading is O(encoded bytes + events log events). Writing is
O(events log events + encoded bytes). Both allocate event storage, and
writing allocates the result. Keep both on a control or worker thread.
Generated files verify metrical conversion, pairing and malformed data.
Live instrument timing, device interoperability and note rendering
await engine and device tests.

**Architect question.** How should the project merge per-track tempo/maps
and route imported MIDI channels to instruments and the scheduler?
