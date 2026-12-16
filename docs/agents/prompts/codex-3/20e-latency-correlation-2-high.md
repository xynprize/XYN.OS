Effort: high (block G6, prompt 20e)

# 20e: latency correlation, work cap and clipped audio (#63)

Run this after 20d. Fix on `codex/c3-lab-measure` (#63), one commit per item with its test, then merge forward to the stack tip in order: `codex/c3-validator`, `codex/c3-trace-stats`, `codex/c3-recall-consent`, `codex/c3-recall-timeline`, `codex/c3-patch-destinations`, `codex/c3-lab-contracts`. Push each. Never rebase or force-push. Run `cargo test --workspace --locked` before every push. Each new test must fail before its fix and pass after, and all five 20d regressions must keep passing; add both new cases to the 20d notes table.

Both findings are in `correlation()` in `crates/xyn-plugin-lab/src/measure.rs` at e3238ca, and Claude checked both against the code. 20d's four constraints still hold: the same window at every lag, a window that fits the whole lag range, an explicit outcome instead of a lag from a shrunk range, and the work cap.

1. (red) A work-cap failure blocks the whole report (about lines 232-236 and 149). The cap is `(max_lag + 1) * reference.len() > MAX_CORRELATION_WORK` (16 MiB), and `reference.len()` counts trailing silence. The four-bar click fixture is 384,000 frames, and its last burst ends around frame 360,960. At max lag 44 with a full capture, 45 × 384,000 = 17.28M is over the cap, while the trimmed reference, about 16.24M, fits. Worse, `correlation(...)?` returns `Error::ExcessiveCorrelation` out of `measure()`, so sanity, tail and bypass results are lost too, though none of them depends on latency.
   - Trim trailing all-zero frames from the shared reference before the cap check and the scoring, and keep that one reference at every lag.
   - Report a search that is still too large as a `LatencyOutcome` variant, not an `Err`, so the other measurements still come back. A 5 s sweep with a larger max lag would hit the cap even after trimming.
   - Tests: a padded fixture that crosses the cap only when its padding counts, and a check that sanity and tail results still come back when latency can't run.

2. (red) Clipped audio gives a false latency (about lines 213-215). The reference is only the first `common_frames`, and the 0.5 energy-fraction check lets a short loud prefix pass on its own. Devin's example, worked by hand: fixture `[1, 0.5, 0, 0, 0.25, 0.125, 0, 0]`, a two-frame delay clipped at 0.5, a 10-frame capture and max lag 8. `common_frames` is 2, so the reference is `[1, 0.5]`. The true lag 2 scores 0.949, the quieter event at lag 6 scores 1.0, and the report says 6.
   - Before you accept the best lag, re-score the top candidates against all of the captured fixture that each lag leaves room for.
   - When the data can't tell the candidates apart, return an inconclusive or insufficient-coverage outcome, not a lag.
   - State in the doc comment how many candidates you re-score and the Big-O with the re-score included, and keep it inside the work cap.
   - Test: this two-event clipping case, next to the existing saturation test; it must report 2 or inconclusive, never 6.

Done when: items 1 and 2 are done or skipped with a reason, the 20d regressions still pass, the notes table has both new rows, `scripts/check` passes on each branch you touched (or say in the notes file that Nix isn't available and which cargo tests you ran), and all seven branches are merged forward and pushed. Then stop.
