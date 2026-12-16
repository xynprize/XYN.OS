Effort: high (block I, prompts 30 to 33)

# 30: live waveform peaks for growing takes (docs/03-daw.md Arrange, "waveform cache decoupled from audio engine")

Branch: `codex/c1-live-waveform`, from 29's branch. Code in `crates/xyn-media` (and a small hook in `xyn-take`).

While a take records, the UI needs its waveform without rereading the file. Add an incremental peak builder that `xyn-take`'s writer thread feeds as it writes (never the RT thread). It keeps the same 256/1024/4096 min/max levels as `open_waveform`, exposes a reader that always sees a consistent prefix (no torn points) without blocking the writer, and on finish writes the normal cache file keyed by the take's SHA-256 so `open_waveform` reuses it instead of decoding again. Memory per level grows with take length only by the points themselves; state it.

Tests: peaks built live equal `open_waveform`'s for the same audio, bit-exact; a reader polling during writing never sees a point that later changes; the cache written at finish is picked up by `open_waveform` without decoding (count decode calls).
