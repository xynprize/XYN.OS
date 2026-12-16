Effort: medium (block J, prompts 34, 35 and 36)

# 34: metronome and count-in (docs/03-daw.md Arrange, recording)

Branch: `codex/c1-click`, from 33's branch. Code in `crates/xyn-sampler` (or a small module beside it).

A click source for recording and playback: downbeat and beat sounds (generated, not samples), level, and a count-in of N bars before the record start. Input is a plain tempo/meter list (bar, beats per bar, BPM), not `xyn-model`, so it doesn't depend on Codex 2's crates. Sample-accurate, preallocated, no allocation in `process`. The click is a monitor-only source: document that it is excluded from bounces by default, as docs/03-daw.md says for monitor effects.

Tests: clicks land on exact frames across a tempo change and a meter change; count-in length is exact; output is bit-identical across block sizes.
