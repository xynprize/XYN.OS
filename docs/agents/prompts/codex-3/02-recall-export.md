Effort: high (block B, prompts 02 to 04)

# 02: XynRecall sources, consent and export (T11 model half)

Branch: `codex/c3-recall-export`, from 01's branch.

- A source registry where every source starts disabled. Microphone, call and unknown sources need an explicit per-source enable flag on top of that; the API makes it impossible to enable "all". Each enabled source exposes an `is_capturing` state for the UI's persistent indicator.
- Export a selected range (`last(30 s)` or a sequence range) to a 32-bit float or 24-bit WAV, off the capture path. Copy from the ring without blocking the worker. If the writer overwrites part of the range during the copy, detect it by sequence number and report the gap rather than writing mixed audio.
- Export only on an explicit call, into a caller-given directory, with atomic write (temp file in the same directory, fsync, rename). Refuse `..`, absolute escapes and symlink escapes. Never write to disk on its own.
- Clear on drop or logout: no capture data survives the registry unless exported.
- Use a well-known WAV crate (for example `hound`) after checking its licence, or write a minimal writer.

Done when: tests cover default-off, a refused enable, export of exact sample counts and duration, a gap disclosed in the export report, an overwrite during copy, a refused path escape, a simulated crash before rename leaving no partial file, and clear-on-drop.
