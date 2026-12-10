Effort: high (block E, prompts 20, 22 and 23)

# 22: Render to file with an export report

Branch: `codex/c1-render-export`. Cut it from 20's head on `codex/c1-media-fixes`, then merge `origin/codex/c1-render` in, so it has the media fixes and the renderer.

Connect 21's renderer to 17 to 19's media crates. Add a versioned JSON render-plan file format and a `xyn-render` binary: `xyn-render plan.json out.wav --format 24 [--rate 44100]`.

- Sources in the plan are audio files. Load them through `xyn-media` import, which checks hashes against the plan.
- Paths resolve relative to the plan file. Reject absolute paths, `..` and symlinks that leave the plan's directory, with a clear error.
- Write the output with 18's WAV writer (16-bit, 24-bit or 32-bit float, TPDF dither for integer output). Use 18's resampling only when the output rate differs from the plan rate.
- Write atomically, so a crash or a failed render leaves no partial file at the destination.
- Also write a JSON export report beside the file, using `xyn-meter`: length in frames, sample peak, true peak, integrated loudness, max short-term loudness and clipped-sample count. If anything clips, the report says so and the command exits non-zero unless `--allow-clip` is given (T08's "no unexpected clipping").

Done when tests cover:

- A round trip from a generated tone through a plan to WAV, decoded back, with the exact frame count and sample values within the dither tolerance.
- The report's peak and loudness matching `xyn-meter` run directly.
- A clipping plan failing.
- Path traversal and symlink escapes rejected.
- A plan source whose hash doesn't match rejected.
- A forced failure before rename leaving no output file.
- A resampled render with the expected length.

Use no committed audio beyond tiny generated fixtures.
