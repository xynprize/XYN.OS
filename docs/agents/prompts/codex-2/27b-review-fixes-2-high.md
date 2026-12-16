Effort: high (block E3, prompt 27b)

# 27b: Nix build break on #56, two MCP fixes on #54, a capture offset fix on #57

Run this after 27a. Item 0 first, on its own branch as it says. Then items 1 and 2: fix on `codex/c2-events` (#54), one commit per item with its test, then merge forward in order: `codex/c2-agent-scopes`, `codex/c2-note-edits`, `codex/c2-scenes`, `codex/c2-bundle`. Item 3 goes on `codex/c2-scenes` (#57), then merge forward into `codex/c2-bundle`. Push each. Never rebase or force-push. Each test must fail before its fix and pass after.

## Do first: #56 doesn't build in Nix

0. (red, seen in Nix) a4aa437 added `include_str!("../../../tests/fixtures/c2-schema7-budget.json")` in `crates/xyn-control/tests/journal.rs` (about line 526). `rust.nix` builds from a fileset of only `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` and `crates/`, so the repo-root fixture is missing and the test crate fails to compile. Plain cargo from a full checkout passes, which is why you didn't see it. On `codex/c2-note-edits`: `git mv tests/fixtures/c2-schema7-budget.json crates/xyn-control/tests/fixtures/`, update every include of that fixture to the new path (it's included by `tests/journal.rs`, and by `tests/scenes.rs` from `codex/c2-scenes` on; `git grep c2-schema7-budget` on each branch), commit, then merge forward through `codex/c2-scenes` and `codex/c2-bundle`, fixing any include a branch adds on its own, and push each. #58 is red from the same break. Then search every c2 branch for any other Rust test or source that reads a file outside `crates/` (`include_str!`, `include_bytes!`, `CARGO_MANIFEST_DIR` joined with `..`, or a relative path), including the 27a boundary fixture for item 13 on `codex/c2-scenes`, and move each the same way on the branch that added it. Rule from now on: Rust tests and code read fixtures only from under `crates/`.

## #54 `codex/c2-events` (`mcp.rs`)

Devin found two new issues in `crates/xyn-control/src/mcp.rs`. Confirm each against the code first. If one is wrong, skip it and say why in the notes file. Do item 1 first.

1. (red) After a notification write times out, the worker drops the shared writer and exits, but `serve`'s request loop keeps reading and dispatches the next request (around lines 110-117). So an edit such as `xyn_project_undo` is applied with no acknowledgement. Make an output failure terminal for the request loop: wake or cancel the stdio reader, and check the terminal state before every dispatch. Test: keep stdin open after a forced notification write failure, and assert that a later edit never reaches the native service.

The second is in the filter replacement from 27a item 2 (commit d97f00e, around line 267).

2. When a replacement subscription filter fails native validation (for example kinds `["history","history"]`, which returns INVALID_ARGUMENT), `call_tool` has already dropped the active subscription, so the client silently loses its original feed. Fix the order:
   - Try the new native subscription while the old pump stays alive.
   - Only if that hits the 16-subscriber cap, release the old slot and retry.
   - On success, stop the old pump before you acknowledge, then start the new one.
   - On a validation error, keep the old pump and return the error.
   - If the retry after releasing the slot fails, say in the notes file what the client gets, and make it an explicit error, never a silent loss.

Tests for 2: a rejected replacement still receives an event on the original filter; a replacement at the cap still succeeds (keep 27a's test).

## #57 `codex/c2-scenes` (`scenes.rs`)

3. Confirm first. In `capture_source` (about lines 317-323), when a capture interval starts before the launch and the launch falls between source-rate samples, the arrangement start is rounded up but the source offset subtracts a launch position rounded down by `TempoMap::tick_to_sample`. So capture drops the first source sample, and a one-sample clip captures nothing. Devin's example: 120 BPM, a 44.1 kHz source launched at tick 1, capture ticks 0 to 100, offset 150 and length 2000 come out as offset 151 and length 1999. Keep inward rounding for placement, and derive the source offset from the time elapsed since the launch, so equal launch and segment ticks give a relative offset of zero. Add a fractional-launch regression that asserts the source offset and length as well as the start.

Done when: `scripts/check` passes on each branch you touched, (or say in the notes file that Nix isn't available and which cargo tests you ran), items 0 to 3 are done or skipped with a reason, and all five branches are merged forward and pushed. Then stop.
