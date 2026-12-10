Effort: xhigh (block K, prompts 37 and 38)

# 38: keyboard to piano, low-latency path

Branch: `codex/c1-input-piano`, from 37's branch. Code in `crates/xyn-input`.

Turn key presses into timestamped MIDI notes with the least added latency and no jitter from app or compositor event queues.

## Mapping (data, defaults below)

- Two rows, the usual typing-keyboard layout: lower octave on the bottom row, Z X C V B N M for C D E F G A B, with sharps on S D G H J; upper octave on the top row, Q W E R T Y U for C to B with sharps on 2 3 5 6 7, continuing I 9 O 0 P for C, C#, D, D#, E. Put the default layout in the keymap data from 39; until then a const table.
- Octave down/up and velocity down/up are bindings, not fixed keys. Default octave keys must not collide with note keys: use the `-` and `=` keys for octave and `[` and `]` for velocity in this default, and say in the doc comment that FL uses other keys for its own layout and Ethan can rebind.
- Velocity is a fixed value per press (default 100, range 1 to 127). Note range is clamped to 0..=127; a press that would fall outside plays nothing and is counted.

## Reading the keyboard

- An `InputSource` trait yields `(timestamp, code, value)` triples. The real backend reads `struct input_event` records from an evdev device fd with `rustix` reads (the workspace forbids `unsafe`, so parse the 24-byte records by hand, 64-bit layout, with a test against bytes written out in the test). A fake backend replays a recorded sequence.
- Timestamps come from the kernel event (set the device clock to `CLOCK_MONOTONIC` with the evdev ioctl only if `rustix` exposes it safely; otherwise convert from the event's realtime clock and document the error this adds). The point is that note timing comes from when the key went down, not from when a queue delivered it.
- **Privacy rule, tested:** the reader is open only while the mode is `Piano` and the shell window has focus. In every other state, including `Typing` (a password field may have focus), the fd is closed or no events are read. Key codes are never logged, persisted or sent anywhere except as notes. Write a test that drives a fake source through Piano → Typing → Piano and asserts zero events were pulled in Typing.
- Device permission (which user may open `/dev/input/event*`) is a NixOS module decision for Claude and Ethan later. Here, fail with a typed `PermissionDenied` error and keep Studio mode working, which doesn't need evdev.

## To the audio side

- A preallocated single-producer single-consumer ring (`rtrb` is already in the lock file; check its licence entry) carries `NoteEvent { time_ns, note, velocity, on }`.
- `LiveNotes::drain_block(block_start_ns, frames, sample_rate, out: &mut [FramedNote]) -> usize` runs on the audio thread: no allocation, no locks, no syscalls. It places each note at `frame = round((time_ns - block_start_ns) * rate / 1e9)`, clamps late events to frame 0 and counts them as late, keeps future events for the next block, and returns them in time order.
- `FramedNote` is this crate's own type. Adapting it to `xyn-sampler` or `xyn-midi-sched` events is integration work for later; don't depend on those crates.
- Stuck-note safety: leaving `Piano` for any reason (toggle, Typing, focus loss, device unplugged, reader error) sends note-off for every held note before the change event. Test each cause.

## Tests

- Placement: events with known timestamps land on exact frames across block sizes 32, 64, 128 and 1024 and at 44.1, 48 and 96 kHz.
- `drain_block` makes zero allocations, measured with `allocation-counter` the way `crates/xyn-control/tests/rt_boundary.rs` does on the chain 4 branches (copy the pattern, don't depend on that crate).
- Ring full: the oldest note-ons are dropped and counted, never note-offs (a lost note-off is a stuck note). Test it.
- Octave and velocity bounds, held notes across octave change (the note-off goes to the note that was started, not the shifted one).

No benchmark numbers in docs unless a benchmark you ran produced them. Notes file and checks.
