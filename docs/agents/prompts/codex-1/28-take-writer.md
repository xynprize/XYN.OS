Effort: xhigh (block H, prompts 28 and 29)

# 28: crash-safe recording take writer (docs/03-daw.md Arrange, docs/05-audio.md, DAW-03 P0)

Branch: `codex/c1-take`, cut from `origin/codex/c1-contracts` (the end of chain 3) with `origin/main` merged in. New crate `crates/xyn-take`. It depends on `xyn-media` for WAV writing if that fits; otherwise nothing else in the workspace.

Recording "writes temporary take files then atomically registers clip; preserve original takes", and an engine crash must "salvage completed recordings". This crate is that writer, engine-agnostic: the engine adapter calls it later. It does not touch `xyn-recall` (Codex 3's rolling history) or `xyn-model`/`xyn-control` (Codex 2; they register the clip from what this crate returns).

- RT side: a `TakeInput` handle the audio callback pushes interleaved `f32` blocks into. Bounded, preallocated SPSC ring; no allocation, locks, syscalls or logging on push. If the ring is full, drop the block and count the dropped frames as a discontinuity at that sample position; never block.
- Writer side: a thread drains the ring and writes to a temporary file in the project's takes directory. Use RF64 (or WAV that upgrades to RF64 past 4 GiB) so long takes never hit the RIFF cap. Write 32-bit float by default; 24-bit PCM as an option.
- Durability: commit the header and data size every N seconds (configurable, default 2) with `sync_data`, so a crash loses at most that much. Document the exact guarantee.
- Discontinuities: xrun, ring overflow, device disconnect and rate change are recorded with sample position and reason in a sidecar (JSON or a `LIST`/custom chunk; pick one and document it). A disconnect stops the take cleanly; nothing reroutes.
- Finish: on stop, flush, finalize the header, sync, rename into place atomically (never over an existing file), sync the directory, and return a `TakeRecord` (path, SHA-256, frames, rate, channels, format, start position, discontinuities). Original takes are never rewritten afterwards.
- Salvage: `salvage(dir)` finds temporary takes left by a crash, repairs the header from the actual data length (truncate a torn final frame), and returns them as `TakeRecord`s marked salvaged, publishing each as its own file. It never deletes a file it can't parse; it reports it.
- Concurrency: one directory lock per takes directory for publication, like `xyn-render`'s.

Tests: allocation-counting test on the RT push path; overflow counted as a discontinuity at the right frame; kill-simulation (drop the writer mid-take without finish) then `salvage` recovers every committed frame bit-exact; a take that crosses 4 GiB is valid RF64 (use a sparse or mocked large data length, not 4 GiB of disk); torn final frame truncated; publish refuses to overwrite. State Big-O in doc comments.
