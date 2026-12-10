# Notes for Codex 2's prompt 44 (the strip in the Maolan adapter)

1 Dec 2026, from the adapter thread. Claude mapped pan, phase invert and FX off locally on top of
#110 before the work moved to Codex 2's prompt 44. That mapping is not pushed. Its diff is in
`maolan-strip-mapping-reference.patch` next to this file, for reference only. These are the parts
that are not obvious from the code.

## Pan: an exact match, not just within 0.1 dB

- **Exports.** `xyn-render` gives every audio track a pan: `Track::audio` sets `Some(0)`, so an
  unset pan plays as centre. Per channel the gain is `sqrt((1 ∓ p) / 2) × scale`, where
  `scale = |p| + c × (1 − |p|)` and `c = 10^(centre_db / 20) × √2`. Read `centre_db` from
  `xyn_render::PanLaw::default()`, which is −3.01 dB, so `c` is about 1. That puts a centred track
  at −3 dB per channel.
- **Maolan 0.4.29.** Balance is linear. Left is `1 − b` and right is `1 + b`, each clamped to
  [0, 1]. `TrackLevel` scales both channels.
- **The mapping.** Together, level and balance can reach any pair of channel gains, so the match
  is exact. Let `L` and `R` be the export's channel gains:
  - `level_db = gain_db + 20·log10(max(L, R))`
  - `b = 1 − L/R` if `R ≥ L`, else `R/L − 1`
- **The master** gets its gain only. Exports never pan it. Maolan's `hw:out` has a balance and
  ignores `TrackTogglePhase`, so refuse both on the master rather than guess.
- **A change people will hear.** Centred tracks play about 3 dB quieter live than they do today.
  That matches the export. The coordinator agreed to it, and the founder should be told.
- **The test.** Cross-check `EngineMix` against `xyn_render` for gain and pan pairs, including
  hard left, centre and hard right. Then every test that expects a plain `level <name> <gain>`
  call needs the corrected level.

## Phase invert

- Maolan has only `TrackTogglePhase`; there is no set call. The adapter keeps the held state and
  toggles only when it changes.
- A fresh engine starts with the phase not inverted. So restore, undo, the restart path and the
  crash takeover must toggle once for each inverted track.

## FX off

Inserts are refused in the adapter today, so FX off changes nothing audible yet. Hold the flag in
the mirror so it replays when inserts are wired.

## Merging with the stall fix on #105

PR #105 (my branch) changes `adapter.rs` around `recover`, `rebuild`, `Live` and `transport()`.
When a request times out, or the device stalls (`BackendError::Stalled`), the adapter now starts a
fresh engine by itself and rebuilds the mirror, tempo and position. Only a failed rebuild sets
`failed`. This affects prompts 44 to 47 in two ways:

- Merge #105 (or main, once it lands) before editing `adapter.rs`, to keep the conflicts small.
- After #105 and #110 are both in, #110's test `engine_restart_recovers_a_stopped_engine` fails:
  `restarts` is 2, because the takeover already restarted the engine. The fix is to make the
  takeover fail too, so that only `engine.restart` can bring the engine back:
  ```rust
  {
      let mut fake = rig.fake.borrow_mut();
      fake.fail_on("level", BackendError::Timeout("level"));
      fake.fail_on("restart", BackendError::Timeout("session path"));
  }
  ```
  `fail_on` fails only the first matching call.
- Any new test that injects a `Timeout` and expects the engine to be `failed` needs the same
  `fail_on("restart", …)`.
- `TrackLevel`, `TrackBalance` and `TrackTogglePhase` all wait in Maolan's `pending_requests`
  until the audio cycle ends, just as Stop does. They therefore go through the 1 s stall probe in
  `maolan.rs::request`, and nothing extra is needed.
