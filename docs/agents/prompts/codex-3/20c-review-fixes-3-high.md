Effort: high (block G4, prompt 20c)

# 20c: #62 test build break, oversized bundles in discovery, a correlation fix on #63, and a clock rate fix on #65

Run this after 20b. Items 0 and 1 go on `codex/c3-review-fixes` (#62), item 2 on `codex/c3-lab-measure` (#63), item 3 on `codex/c3-trace-stats` (#65), one commit per item with its test, then merge forward to the stack tip in order: `codex/c3-lab-measure`, `codex/c3-validator`, `codex/c3-trace-stats`, `codex/c3-recall-consent`, `codex/c3-recall-timeline`, `codex/c3-patch-destinations`, `codex/c3-lab-contracts`. Push each. Never rebase or force-push. Run the suite under `umask 022`. Each test must fail before its fix and pass after. Run `cargo test --workspace --locked` before every push: you can't run Nix, but cargo test catches a test target that doesn't compile.

## Do first: #62's lib tests don't compile

0. (red, seen in CI) e1e08db ("Charge scanner batch budgets after a launcher starts") added a sixth `launched: bool` parameter to `publish()` in `crates/xyn-plugin-scan/src/lib.rs` (about line 384), but the `#[cfg(test)]` call at about line 730 still passes five (E0061). So the `xyn-plugin-scan` lib test target doesn't build, and the exec-126 supervisor tests never ran. Pass the right `launched` value at that call (probably `true`, since the test models a known child outcome; say which and why), check that no other call site was missed, then run the scanner suite again and record whether the exec-126 failures from 20b item 0 still show up.

## #62 `codex/c3-review-fixes` (`discovery.rs`)

1. (red, verified at fb7ed72) 05e6c2e ("share discovery limits") made `inspect()` in `discovery.rs` (about lines 367-369) cap the running total at `MAX_BUNDLE_BYTES` (512 MiB) even when `stage` is `None`. Discovery calls `inspect(root, self.limits, None, true)?` (about line 195), so one VST3 bundle over 512 MiB in total, with every file under the 256 MiB file limit, makes `discover()` return `TooLarge` for the whole pass and drops unrelated candidates. Plugin Lab registration rejects it too. Apply `MAX_BUNDLE_BYTES` only when writing a staging copy, or make it a separate, named inspection limit. Discovery must skip or report the oversized bundle and keep every other candidate. Say in the notes file what Plugin Lab registration now does with such a bundle and why.

Regression: three 180 MiB resources plus a small module in one VST3 bundle, next to an unrelated CLAP; discovery still lists the CLAP, and reports the VST3 as oversized rather than failing. Use sparse files so the fixture doesn't need 540 MiB of disk, and keep it under `crates/`.

## #63 `codex/c3-lab-measure` (`measure.rs`)

2. Confirm first. In `correlation` (about lines 188-191), with per-lag overlap from 20b and a two-frame minimum, a lag near the end of the capture is scored on a short fragment. A perfect two-frame tail match (score 1.0) can then beat the true lag scored over the whole fixture (for example 0.987 after the plugin reshapes the waveform), so the report shows a false latency mismatch. Devin's example: input `[1,-1,0.5,0.25]`, capture `[0,1,-1,0.25,0.25,1,-1]`, max lag 5, real delay 1, and the report says 5. Score every eligible lag against the same signal-bearing reference window, and skip lags whose captured output can't cover that window. Keep the work cap. Add that example as a regression.

## #65 `codex/c3-trace-stats` (`stats.rs`)

3. Confirm first. The 20b fix that keeps latency out of the quantum now drops the rate too. In `stats.rs` (about line 328) and `parse_profiler` (about lines 398-409), the driver's sample rate is copied from the clock only when the quantum can also be computed from the duration, so a clock with rate 1/48000 and no duration (the `profiler-partial-clock` fixture) records no rate. Set the rate from a valid clock rate on its own, and leave the quantum unset when the duration is missing. Change the partial-clock test (`tests/stats.rs`, about lines 173-185) to expect rate `Some(48_000)` and quantum `None`.

Done when: items 0 to 3 are done or skipped with a reason, item 0's compile fix reaches every branch that merges `codex/c3-review-fixes` (#64 is already red from it), each test fails before its fix and passes after, `scripts/check` passes on each branch you touched (or say in the notes file that Nix isn't available and which cargo tests you ran), and all eight branches are merged forward and pushed. Then stop.
