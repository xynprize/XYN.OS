Effort: high (block G, prompt 27)

# 27: rejected-render report (#40), two All Notes Off slot fixes (#41) and two test-signal fixes (#51)

Branches: one commit per item with its test, on the branch its PR lives on: `codex/c1-render-export` (#40), then merge it into `codex/c1-midi-sched` (#41) and fix the #41 items there. Then merge `codex/c1-midi-sched` forward into `codex/c1-test-signals`, `codex/c1-benches` and `codex/c1-contracts`, in that order. Push each. Never rebase or force-push. Each test must fail before its fix and pass after. Claude checked every item against the code; line numbers are at `codex/c1-midi-sched` dcda87e.

## #40 (`codex/c1-render-export`): a rejected render keeps its own report

Ethan decided (2026-11-29) that a render rejected for clipping must not touch the last good render's files. Today `run_with_staging_limit` in `crates/xyn-render/src/export/mod.rs` persists the report to `out.wav.json` (line 203) before checking `report.clipped` (line 204), so a rejected render overwrites the report that describes the `out.wav` still on disk.

1. When `report.clipped && !options.allow_clip`, publish the report to `out.wav.rejected.json` instead, and leave `out.wav` and `out.wav.json` untouched. The error names the rejected report's path. Add `out.wav.rejected.json` to the collision check at lines 142-155. When a render succeeds (clean, or clipped with `--allow-clip`), remove a stale `out.wav.rejected.json` under the same directory lock and sync the directory. Update `crates/xyn-render/README.md` (around line 96) to say where a rejected report goes and that the previous `out.wav` and `out.wav.json` stay as they were.
   Tests: a clean render, then a clipping render to the same output without `--allow-clip`, leaves `out.wav` and `out.wav.json` byte-identical and writes `out.wav.rejected.json` with `clipped: true`; a clean render after that removes it; a plan input named `out.wav.rejected.json` is refused as a collision.

## #41 (`codex/c1-midi-sched`, `crates/xyn-midi-sched/src/lib.rs`): All Notes Off gets no release credit

E2's fix 6 made CC 123 clear a channel's notes without emitting offs, but slot accounting still counts those notes as needing their own releases. Allocate nothing in `process_block`.

2. Over-reserving before a loop wrap (Devin 4732440011). When a CC 123 comes before a loop wrap in the same block, `mandatory_slots` (lines 538-564) still reserves an individual release for every prior active note it clears, and NoteOn's `ends_here` (lines 466-468) reserves a release on `wrap_after` even when `ends_by_controller` is set. A buffer that fits every emitted event can still return `InsufficientOutput` or drop starts. Skip the individual release reservation for notes that a CC 123 in the span clears before the wrap, both for prior notes in `mandatory_slots` and for new starts in `ends_here`. Keep reservations for wraps that come before the controller, transport flushes and pedals.
   Test: a loop block with a CC 123 before the wrap and a buffer exactly the size of the emitted events returns no error and drops no starts.
3. No credit for cleared prior notes (Devin 4732440046). `pending_prior_releases` (lines 470-471) credits only individual note-offs, not the prior notes that `clear_channel` removes on CC 123, so in a block with no wrap a start before an All Notes Off is dropped even when both fit. Credit the prior notes that a CC 123 later in the span will clear, without counting any note twice (a note with its own off before the CC 123 counts once).
   Test (Devin's case): a two-slot buffer, two notes on channel 0 in block 1; in block 2, a start on channel 1, then CC 123 on channel 0. The start is admitted and `dropped_note_ons` is 0.

## #51 (`codex/c1-test-signals`, after merging `codex/c1-midi-sched` into it)

Line numbers are at `codex/c1-test-signals` e4d410f.

4. The CLI can overwrite its own recipe (Devin 4732463786). `crates/xyn-test-signals/src/main.rs:24-28` reads the recipe, then `generate()` publishes both the fixture and `manifest_path(fixture)` (the output name plus `.json`) without checking either against the input. `xyn-signal tone.wav.json tone.wav` overwrites the recipe with the manifest, and running it again fails. Before generating, canonicalize the input and both destinations and reject either collision. For `--regenerate`, reject only a fixture destination that collides with the input; the input may be its own sidecar.
   Tests: CLI tests for both collisions, and a `--regenerate` run whose input is its own sidecar still works.
5. High-precision floats don't round-trip (Devin 4732463824). The crate's `serde_json` is the workspace `"1"` without `float_roundtrip`, so a recipe value such as `hz` 999.99999999999529 can parse back to a different `f64`, and `--regenerate` rejects its own unedited manifest on a checksum mismatch. Add `features = ["float_roundtrip"]` to this crate's `serde_json` dependency (crate-local, not the workspace entry).
   Test: a CLI test that generates a sine at that frequency and replays its unedited manifest.

## Merging forward

Claude already merged #41 forward into block F (`codex/c1-test-signals` e4d410f, `codex/c1-benches` aea0296, `codex/c1-contracts` ed1f3ef) and resolved the notes-file conflict. Fetch all five branches before you start, since the stack tip moved. After the #40 and #41 fixes, merge `codex/c1-midi-sched` into `codex/c1-test-signals`, fix 4 and 5 there, then merge forward into `codex/c1-benches` and `codex/c1-contracts`. These merges should be clean.

Done when all five items have their tests, the five branches are merged forward and pushed, and the notes file lists the commits per item. Then stop; there is no block after G yet.
