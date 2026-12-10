Effort: high (block I, prompts 30 to 33)

# 31: onset detection and slicing (docs/03-daw.md Compose P1 slice, DAW-06)

Branch: `codex/c1-slices`, from 30's branch. Code in `crates/xyn-media` (analysis) and `crates/xyn-sampler` (key map).

- Offline onset detection on a decoded buffer: spectral flux with an adaptive threshold and a minimum gap, using an existing FFT crate (for example `rustfft`, MIT/Apache) rather than writing an FFT. Return onset frames with a strength.
- Snap each slice start back to the nearest zero crossing within a small window (configurable), so slices don't click.
- `slices_to_zones`: map N slices to consecutive keys from a start key (default C1), one zone each, gated, no copies of the sample.
- Optional grid slicing (every N beats at a given tempo) as the fallback when onsets are unreliable.

Tests with generated material only: a click train at known positions detects every onset within a stated tolerance and no extras; a sustained tone gives no onsets; zone ranges tile the sample with no gaps or overlaps. Report detection settings in doc comments and say plainly the detector is not tuned on real drums yet.
