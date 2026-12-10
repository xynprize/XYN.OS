Effort: medium (block G8, prompt 20g)

# 20g: no latency from steady tones (#63)

Run this after 20f. Fix on `codex/c3-lab-measure` (#63), then merge forward to the stack tip in order: `codex/c3-validator`, `codex/c3-trace-stats`, `codex/c3-recall-consent`, `codex/c3-recall-timeline`, `codex/c3-patch-destinations`, `codex/c3-lab-contracts`. Push each. Never rebase or force-push. Run `cargo test --workspace --locked` before every push. The new test must fail before the fix and pass after, and every 20d, 20e and 20f regression must keep passing.

Devin's finding at e067748 (`measure.rs` about line 305), reproduced by Claude with the 20f scoring: the repo's 1 kHz, −18 dBFS, 5 s sine at 48 kHz, delayed 64 frames, searched over lags 0 to 63, scores lag 40 inverted at 0.9999 against lag 16 at 0.9998, and reports `Measured(40)`. A steady tone only pins a delay down to a multiple of its period (48 frames here), so when the true delay is outside the search range a half-period alias wins. Don't tune a score margin for this.

1. Latency comes only from fixtures that can pin it down: impulse, click, noise and sweep. For sine and other steady-tone fixtures, `measure()` returns a `LatencyOutcome::NotApplicable` (add it if it doesn't exist) with the reason "periodic fixture", and the report shows it. Decide this from `FixtureKind`, not from the audio, and put it in one place (a method on `FixtureKind`) so a new fixture kind has to choose. Sanity, tail and bypass still run for tones.
2. Leave `correlation()` itself as 20f wrote it; its period-8 sine unit test stays, since that tests the scoring, not which fixtures measure latency.
3. Regressions: the tone above, delayed past max lag, must not report `Measured`; and the same check for a tone delayed inside the range, so the gate is by kind, not by luck. Add both to the notes table.

Done when: the regressions pass, `scripts/check` passes on each branch you touched (or say in the notes file that Nix isn't available and which cargo tests you ran), and all seven branches are merged forward and pushed. Then stop.
