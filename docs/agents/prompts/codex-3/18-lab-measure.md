Effort: high (block G, prompts 17, 18, 19 and 20)

# 18: Plugin Lab measurements from captured buffers

Branch: `codex/c3-lab-measure`, from 17's branch. Code in `crates/xyn-plugin-lab`.

Given a fixture's input buffer and the buffer a plugin produced from it (both supplied by the caller as interleaved `f32`), compute the checks docs/06-plugin-lab.md lists. No plugin hosting here, and no loudness or meter code: Codex 1 owns `xyn-meter`, so don't duplicate it.

- Measured latency: for an impulse fixture, the offset of the output's main peak; for other fixtures, cross-correlation over a bounded search window. Compare with the plugin's reported latency and flag a mismatch beyond a stated tolerance.
- Output sanity: count NaN and infinite samples, find the first one, DC offset per channel, and denormal-range values after silence.
- Tail length: time until the output stays below a threshold after the input ends.
- Bypass null: with a caller-supplied gain offset from 15's level match, residual RMS between bypassed output and input, reported in dB. Refuse to report a null for fixtures marked random or nonlinear unless a seed is given, as the spec says.
- A report in JSON and CSV with fixture hash, build hash, rate, block size and every figure with its unit.

State the Big-O of each measurement. Done when tests on generated signals cover: a known delay found exactly at three different delays, reported-versus-measured mismatch flagged, NaN and infinity found at the right sample, DC offset, a decaying tail measured within tolerance, a perfect bypass null and an imperfect one, and the random-fixture refusal. Signals are generated in the tests.
