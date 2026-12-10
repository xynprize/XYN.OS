Effort: high (block W4, prompts 42c, 42b and 43a)

# 43a: what the window needs to show real values

Branch: `codex/c2-window-fields`, from 42b's branch (`codex/c2-review-fixes-9`).

Why: the XynOS window (mockup-fidelity work, draft PR #119) must match the mockups with no invented values. Most mixer fields already exist since 35 (`track.set` has `pan`, `stereoSeparation`, `phaseInvert`, `swapLR`, `colour`, `displayOrder`) and meters stream since 36 (`events.subscribe` with `kinds: ["meters"]`). This prompt closes the remaining gaps, all in your crates. The live engine side (meters from Maolan, which fields play) is 44.

1. **Read back every strip field.** `project.get` (and any track read) returns, for each track, `pan`, `stereoSeparation`, `phaseInvert`, `swapLR`, `fxOff`, `solo`, `soloSafe`, `colour`, `displayOrder`, `meterTap` with their neutral values when unset, so a client never guesses a default. Test a fresh project and a project from schema 13 or older.
2. **Colour and order at creation.** `track.create` takes optional `colour` and `displayOrder` (same validation as `track.set`); one undo step with the create.
3. **Reorder.** `track.reorder { trackIds }`: the full list of non-master tracks in their new order; sets `displayOrder` for each in one transaction and one undo step. `InvalidArgument` if the list is missing a track, repeats one, or names the master. Document whether `displayOrder` is dense (0..n) after a reorder.
4. **A track's input.** Each track reports `input` in `project.get`:
   - instrument tracks: leave to the pattern playback thread (its sampler definition is on main via #128); report `input: null` for them for now and say so in the contract;
   - audio tracks: the record input, if the model has one (check `xyn-model`). If it has none, add `track.setInput { trackId, input: {kind: "hardware", channels: [l, r]} | null }` with model, journal, undo and schema; live recording stays refused in the adapter, so say "stored; not yet used by the live engine" in the contract.
5. **Effect names.** Each effect instance in `project.get` carries `displayName`: the registered manifest's display name, else the plug-in registry's name for its descriptor, else the descriptor ID. Never a made-up name.

Parity for the new routes and fields: CLI, XynScript, MCP, TUI (show colour and order if the TUI lists tracks). `contracts/control-api.md` lists every field above with its neutral value. Model changes bump the schema with a migration test.

Then stop: end of block W4. Block X (xhigh, 44) is next.
