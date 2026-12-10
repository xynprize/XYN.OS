Effort: high (block G5, prompt 20d)

# 20d: Plugin Lab latency correlation, done once with every constraint (#63)

Run this after 20c. Fix on `codex/c3-lab-measure` (#63), then merge forward to the stack tip in order: `codex/c3-validator`, `codex/c3-trace-stats`, `codex/c3-recall-consent`, `codex/c3-recall-timeline`, `codex/c3-patch-destinations`, `codex/c3-lab-contracts`. Push each. Never rebase or force-push. Run `cargo test --workspace --locked` before every push. Each regression must fail on the current code where the current code is wrong, and all must pass after.

`correlation` in `crates/xyn-plugin-lab/src/measure.rs` has now been fixed three times, and each fix broke a case the one before it handled:

- 20b: per-lag overlap, so a silent first frame no longer hides the lag.
- 20c first pass: a two-frame tail match (score 1.0) could beat the true lag scored over the whole fixture (0.987).
- 20c fix (c10ac74, about lines 196-199): the shared reference runs from the first to the last signal frame of the input, and `last_lag = output_frames - end`. When the fixture fills the input and the output is the same length, which is the normal case for a plugin process call, `last_lag` is 0. So only lag 0 is scored, and a pure 7-frame delay of the 48-frame test waveform reports 0 frames and flags a plugin that correctly reports 7. Verified by Claude.

Read the whole function and its callers before changing anything. Then fix it so all of these hold at once:

1. **Same window:** every scored lag uses the same reference window from the input, so a short late fragment can never win.
2. **Window fits the lag range:** the window must fit inside the captured output at every lag in the requested range (0 to max lag). Choose a common window that keeps enough signal, for example at least a fixed minimum number of frames and a fixed fraction of the input's energy, not the whole fixture. Name both thresholds as constants and justify the values in a doc comment.
3. **No silent shrinking:** if no adequate common window fits the whole requested range, return an explicit insufficient-capture-coverage result, never a lag picked from a shrunk range. Make it a typed outcome that the report shows, not an error string.
4. **Work cap:** keep the existing work cap, and state the Big-O in the doc comment.

Regressions, all in one test file under `crates/`:
- the silent first frame case from 20b;
- Devin's short-tail case: input `[1,-1,0.5,0.25]`, capture `[0,1,-1,0.25,0.25,1,-1]`, max lag 5, real delay 1, which must report 1;
- an equal-length pure 7-frame delay of the 48-frame test waveform, which must report 7;
- a capture too short for any adequate window over the requested range, which must return insufficient coverage;
- a reshaped (gain plus mild saturation) delayed signal, which must still report the true lag.

Also write a short table in the notes file: each regression, what the 20b code, the c10ac74 code and your code report for it.

Done when: all five regressions pass, `scripts/check` passes on each branch you touched (or say in the notes file that Nix isn't available and which cargo tests you ran), and all seven branches are merged forward and pushed. Then stop.
