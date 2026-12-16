Effort: high (block I, prompts 30 to 33)

# 32: sampler tracks in the offline renderer (docs/10-verification.md T08, DAW-01)

Branch: `codex/c1-render-sampler`, from 31's branch. Code in `crates/xyn-render`.

Let a render plan contain instrument tracks: a `xyn-sampler` instance plus MIDI events (tick-based, with the plan's tempo map, scheduled to frames with `xyn-midi-sched` where it fits). Everything else about the track (inserts, sends, PDC, automation, fades) works as for audio tracks. Add the plan JSON shape to the README and keep old plans valid.

Tests: a step pattern of four kicks rendered offline lands each note start on the exact frame; output is bit-identical across block sizes 1 to 8192; an instrument track through a delay insert is compensated like an audio track; an old plan file still renders identically.
