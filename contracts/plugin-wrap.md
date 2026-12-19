# Xyn CLAP instrument contract

Build with `cargo build --release --locked -p xyn-plugin-wrap`. The Linux
artifact `libxyn_plugin_wrap.so` is one CLAP bundle. Put one copy in the
host's CLAP search path with a `.clap` suffix. Select the instrument by
descriptor ID.

## Shared boundary

Both instruments have zero audio inputs and one stereo f32 output.
Activate at the host's positive integer sample rate with a nonzero
maximum block size. Use ordered CLAP events with offsets in the current
block. An event at an offset applies before rendering that sample.
Create and destroy processing state on the control side. The callback
uses prepared memory with no allocation, waiting, disk or network I/O.
The wrapper uses Clack for the raw ABI entry and callback dispatch.

## Xyn Sampler

ID `org.xynos.sampler`. The single note port accepts MIDI 1.0 note-on,
note-off and CC64. Simultaneous MIDI events retain host order. The
versioned JSON state stores zones with absolute asset paths and the
SHA-256 of the encoded file. Load validates and decodes on the main
thread. A failed load preserves the old state. A successful load while
active requests a restart so the host can prepare the new zones at its
sample rate. The [crate README](../crates/xyn-plugin-wrap/README.md#xyn-sampler)
has the state schema and examples.

Evidence: `linked_clap_callbacks_match_render_without_allocating` and
`built_dynamic_plugin_matches_render_and_reloads_state` cover callback
allocation counts, parity with `xyn-render` at 1e-6 per sample and state
recall from the dynamically loaded library.

## Xyn Click

ID `org.xynos.click`. Supply the CLAP transport at frame zero each
block. Include the playing or pre-roll flag, tempo, beat timeline,
time signature and the current bar start and number. CLAP beat units
are quarters, so an eighth-note beat is one-half of a quarter. A
sample-offset transport event can change tempo, meter or position
inside a block. A seek resets the tone and resolves the beat grid from
the new position. A downbeat uses the accented voice. Stopped or
unavailable transport produces silence.

Count-in bars is the stepped, automatable parameter ID 0, range 0–8,
default 1. Fractional values truncate. A host that knows the scheduled
boundary sends global CLAP parameter ID 1 (hidden, stepped) with the
signed, zero-based record-start bar number before or alongside pre-roll.
Clear it with `-2147483649` when the schedule is cancelled or unavailable.
During pre-roll, the click plays only in the N bars immediately before
that boundary. Regular playback and recording use the ordinary grid.

CLAP transport reports pre-roll but has no future recording boundary.
Without parameter ID 1, a positive count-in enables the whole pre-roll
provided by the host. A zero count-in always silences pre-roll. The
boundary is transient; state remains version byte `1` plus the count-in
value. Invalid versions and values leave the parameter unchanged.

The stereo port is named `Monitor out`. The host must route it to a
monitor path excluded from realtime exports, captures and offline
bounces. CLAP audio-port flags have no monitor-only designation, and a
realtime bounce can use the ordinary render mode. The port name is a
routing hint. Offline render mode silences the plug-in as a fallback.
The Maolan adapter owns the routing and scheduling.

Continuous motion preserves the preceding sample and tone even when
the host corrects the predicted phase by up to two samples (capped at
one eighth of a beat). It re-anchors to the host while avoiding a second
trigger on a small backward correction. Stop, reset and larger jumps
clear continuity.

Evidence: `follows_host_grid_at_exact_frames_without_allocations` tests
block boundaries and accents at 120 BPM. The other in-process fixtures
cover in-block tempo changes at 3/8, seek/stop, host pre-roll, state
recall, and offline silence. They all measure allocations around the
actual callback. Maolan transport delivery, mix routing and capture
timing remain to be verified in the VM.
