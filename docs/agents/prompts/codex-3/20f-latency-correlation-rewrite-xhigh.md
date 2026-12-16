Effort: xhigh (block G7, prompt 20f)

# 20f: rewrite latency correlation on one principle (#63)

Run this after 20e. Fix on `codex/c3-lab-measure` (#63), then merge forward to the stack tip in order: `codex/c3-validator`, `codex/c3-trace-stats`, `codex/c3-recall-consent`, `codex/c3-recall-timeline`, `codex/c3-patch-destinations`, `codex/c3-lab-contracts`. Push each. Never rebase or force-push. Run `cargo test --workspace --locked` before every push.

## Why a rewrite

`correlation()` in `crates/xyn-plugin-lab/src/measure.rs` has had five patches (20b, 20c, 20d, 20e and 20e's work-cap change), and each one added a heuristic (per-lag overlap, a shared signal window, silence trimming, a top-4 rescore weighted by covered energy, a 0.01 margin) that opened a new failure. At 4c6ebcf, Devin found three more, and Claude reproduced all three in a simulation of the 20e algorithm:

- **Truncated capture:** input `[.5,.5,.75,.5,.5,.5]`, an equal-length output that is a pure 2-frame delay, max lag 3. Lag 0 scores 0.810, lag 1 0.752 and the true lag 2 0.724, so it reports 0. The coverage weight rewards short lags for having more input, whether or not it matches.
- **Trimmed silence (a):** fixture `[.25,-.5,1,0,0,0,0]`, 1-frame delay, clipped at ±0.5, capture padded for lags 0 to 3. Lag 0 scores 0.976 and the true lag 1 0.946. Trimming dropped the silent input frames whose output energy would have penalised lag 0.
- **Trimmed silence (b):** `[1,.5,0,0,0]` followed by four copies of `[.25,.125,.125]`, 2-frame delay, clipped at ±0.5, two extra output zeros, max lag 16. The true lag 2 doesn't make the top-4 shortlist, and it reports 16.

Delete those heuristics. Replace them with one rule, and prove it in the doc comment.

## The rule

Model the capture as a gain-scaled, delayed copy of the input: `y ≈ g · shift(x, L)`. For a fixed lag, the best gain is `g = d_L / E_x`, where `d_L = Σ x[n] · y[n + L]` over the whole untrimmed fixture and `E_x = Σ x²`. The residual over the whole capture is then `E_y,total − d_L² / E_x`. `E_y,total` is the same at every lag, so **the best lag is the one with the largest `|d_L|`**. There is no per-lag normalisation, no window choice, no trimming, no shortlist and no margin heuristic. The output energy at every frame counts automatically, silent input frames included.

1. **Full coverage:** if `output_frames < input_frames + max_lag` (untrimmed), return `LatencyOutcome::InsufficientCaptureCoverage`. Never guess from a partial overlap.
2. **Score:** compute `d_L` for every lag 0 to max lag, using the same whole fixture at every lag. Pick the lag with the largest `|d_L|`. Report polarity from the sign of `d_L` (a negative best means an inverting plugin: report the lag and the inversion, don't hide it).
3. **Ties:** if the runner-up's `|d|` is within a small relative epsilon of the best (name it as a constant, for example 1e-6, and justify it as a floating-point tie, not a tuning knob), return `Inconclusive`. Don't add any other margin.
4. **No signal:** if `E_x` is zero, or the peak's normalised value `|d_L| / sqrt(E_x · E_y,total)` is below a named constant floor, return the existing no-signal or inconclusive outcome. This value is a confidence for the report, not a way to pick the lag.
5. **Work cap:** compute each `d_L` over the non-zero input frames only (gather their indices once), so the cost is `(max_lag + 1) × nnz(x)` plus `O(output_frames)` for `E_y,total`. If that is over `MAX_CORRELATION_WORK`, return `WorkLimitExceeded` as an outcome, as 20e does, so sanity, tail and bypass still come back. State the Big-O in the doc comment. No allocation per lag.

## Callers

Check every caller of `measure()` and the harness that renders the capture. If it renders an output the same length as the fixture, change it to render `max_lag` extra frames of silence after the fixture, so a normal plugin measurement has full coverage. Say in the notes file what you changed and why. Update the 20d equal-length test to render that tail. Keep one test that an equal-length capture with max lag above 0 returns `InsufficientCaptureCoverage`.

## Regressions

All in one test file under `crates/`. Keep every 20d and 20e regression, adjusting only how the capture is rendered (full coverage), never the expected lag. Add:
- Devin's three cases above, each expecting the true lag;
- an inverting plugin (gain −1, 4-frame delay), expecting lag 4 with inversion;
- a periodic sine of period 8 with a 3-frame delay and max lag 16, expecting 3 (the fixture's edges break the period);
- an exact tie built on purpose, expecting `Inconclusive`;
- a fixture past the work cap, expecting `WorkLimitExceeded` with sanity and tail still present.

Claude's own check of this rule, in Python, before writing this prompt: it gave the true lag on all three cases above, the 20e clipped two-event case (2), Devin's short-tail case (1), the 48-frame 7-frame delay, the same with tanh saturation, the silent-first-frame case, and the period-8 sine (3). Don't take that as proof; your tests are the proof.

Extend the notes table from 20d with a 20f column for every regression.

Done when: all regressions pass, the doc comment holds the derivation and the Big-O, the old heuristics and their constants are gone, `scripts/check` passes on each branch you touched (or say in the notes file that Nix isn't available and which cargo tests you ran), and all seven branches are merged forward and pushed. Then stop.
