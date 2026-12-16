Effort: xhigh (block H, prompts 28 and 29)

# 29: native sampler voices (docs/03-daw.md Compose, DAW-01 P0)

Branch: `codex/c1-sampler`, from 28's branch. New crate `crates/xyn-sampler`. Depends on nothing in the workspace except, if useful, `xyn-media` for interpolation helpers.

"Drag WAV into rack, sampler and track ready … audition, gain/pan/pitch, trim/reverse." This is the DSP for that sampler. It is a plain Rust processor the engine adapter or the offline renderer can drive; no plugin format, no UI, no model edits (Codex 2 owns tracks and `asset.register`).

- `SamplerZone`: a shared decoded sample (`Arc<[f32]>`, mono or stereo), root key, key and velocity range, gain, pan, fine and coarse tune, start and end trim, reverse, one-shot or gated, loop points (forward), and an AHDSR amplitude envelope.
- `Sampler`: a preallocated voice pool (configurable, default 32), MIDI note on/off, velocity to gain curve, sustain pedal, choke groups, and voice stealing (oldest released first, then oldest; document it). Pitch via a documented interpolator: cubic Hermite by default, linear as a cheap option. Declick every start, stop and steal with a short ramp.
- `process(block, events)`: sample-accurate events within the block. No allocation, locks or syscalls. State per-voice and per-block Big-O.
- Reverse and trim never copy the sample; they change the read range and direction.

Tests: allocation-counting test on `process`; a 440 Hz sine at root key played an octave up measures 880 Hz within a stated tolerance (count zero crossings or use an FFT); reverse plays the trimmed range backwards bit-exact at unity pitch; voice stealing never clicks above a stated threshold; output is bit-identical for block sizes 1 to 8192; sustain and choke behave as documented. Generated tones only, never real recordings.
