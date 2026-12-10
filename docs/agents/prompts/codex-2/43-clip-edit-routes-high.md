Done on `codex/c2-clip-edits` (2026-12-02); 42c moves it onto main. Don't rerun.

Effort: high (originally block W4)

# 43: move, resize and remove clips

Branch: `codex/c2-clip-edits`, from 42b's branch (`codex/c2-review-fixes-9`). 41a, 45 and 46 moved to a Claude thread; don't wait for them.

Why: the playlist in the XynOS window (design PR #114) can place pattern clips and audio clips but can't move, stretch or delete them, because no route does it. Undo is the only way back today. A real DAW needs all three.

Routes (scope Edit, one transaction each, journalled, undo and redo exact, `NotFound` for unknown IDs, `InvalidArgument` for negative or zero lengths, the engine told through `apply`):

- `clip.move { clipId, startTick, trackId? }` for pattern clips. Moving to another track only onto an instrument track (the track kind check only; instrument sounds are the pattern thread's).
- `clip.resize { clipId, offsetTicks?, lengthTicks? }`: trims a pattern clip from either end (the left edge moves `startTick` and `offsetTicks` together, as the playlist drags it). `lengthTicks: null` goes back to the pattern's own length.
- `clip.remove { clipId }`.
- `audioClip.move { clipId, startSample, trackId? }`: onto audio tracks only. `audioClip.remove` is already in 40.
- If the model has no clip ID type shared by both clip kinds, keep the two families separate; don't merge them in this prompt.

Overlaps follow whatever `clip.place` and `audioClip.place` do today; say which in the contract. Bulk moves (several clips in one gesture) go through the existing transaction route, not a new one; add a test that moves three clips in one transaction and undoes them as one step.

Parity in the same prompt: CLI (`xyn clip move|resize|remove`, `xyn audio-clip move`), XynScript, MCP tool list, TUI keys if the TUI has a clip list. `contracts/control-api.md` gets the four routes.

Tests: model, journal, crash replay, schema (valid and invalid), undo and redo of each, the three-clip transaction, mock engine receives the change. Run the full checks.

Then carry straight on to 43a (same block, same effort).
