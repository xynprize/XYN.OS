Effort: high (block E, prompts 24, 25, 26 and 27)

# 24: Review fixes on block C (chain 20 and 21)

Branches: the fixes go on the branch each finding names, then merge forward in order: `codex/c2-cli-parity`, `codex/c2-tui`, `codex/c2-events`, `codex/c2-agent-scopes`. Push each.

Draft PR #36 is `codex/c2-cli-parity` and #37 is `codex/c2-tui`, stacked on #36. Devin found five problems, and Claude checked each against the code.

## Findings

### On #36 (`codex/c2-cli-parity`), `crates/xyn-script/src/lowering/arrangement.rs`

1. `automation()` takes the plugin path for every `Index` receiver (`fx_chain(chain)?`), so `mixer[2].automate(...)` and `mixer[2].clearAutomation()` fail with an FX chain error instead of lowering to a `trackGain` lane. Take the plugin path only when the indexed object is an `.fx` member; otherwise resolve with `self.track(object)`. Test setting and clearing automation through `mixer[n]`.
2. `send_to()` resolves its target with the general `self.track()`, whose `named_track()` rejects a name shared by a track and a bus as ambiguous before checking kind. Tab completion offers the bus name, so `ch2 send "Room"` fails when a track is also called Room. For a send target name, match buses only. Keep ID and alias resolution but reject a non-bus target, and stay ambiguous if two buses match.

### On #37 (`codex/c2-tui`), `crates/xyn-tui`

3. `src/main.rs` `draw()`: the insert pane always starts at slot 1 and shows only the rows that fit (9 on a 24-row terminal), while `Remove(n)` accepts any slot up to 32. Add keyboard paging for inserts that keeps absolute slot numbers. Test removing the last insert of a chain longer than the pane.
4. `src/lib.rs` `edit()`: a gain step at the ±24 dB clamp still sends `track.set` with the same value, which `History::record` counts as an edit, so it clears redo. Treat an unchanged clamped gain as a local no-op. Test that the revision and the undo and redo depths stay the same.
5. `src/main.rs` `draw()`: the track row prints the name before gain, mute and arm, and `row()` clips at the terminal width, so a long name (up to 128 characters) hides the state. Reserve cells for the state before clipping the name, counting wide Unicode correctly. Test with ASCII and wide names.

Fix 1 and 2 on `codex/c2-cli-parity`, push, merge it into `codex/c2-tui`, fix 3 to 5 there, push, then merge forward into `codex/c2-events` and `codex/c2-agent-scopes`.

Done when: each listed finding has a regression test that fails before the fix and passes after, every branch above has the fix merged forward, and the notes file lists the commits.
