Moved (2026-12-02): the pattern playback thread (Claude, branch `claude/project-thread-0oavtk`) does this prompt. Codex 2: do not run it.

Effort: high (block W, prompt 41a)

# 41a: an instrument track's sound lives in the project

Branch: `codex/c2-instrument-sound`, from 41's branch (`codex/c2-take-import`, or whatever 41 pushed). Run `git fetch origin` first.

Why: step 1 of `plans/pattern-playback-plan.md` (the founder's project files; summary here). Pattern clips export today only because the render request carries `samplerAssets` (track ID to asset hash, `crates/xyn-protocol/src/render.rs`, used in `crates/xyn-control/src/project/render.rs`). Nothing in the project says what an instrument track sounds like, so the live engine (Claude's Maolan adapter, which loads Codex 1's Xyn Sampler CLAP plug-in, ID `org.xynos.sampler`) has nothing to load, and the playlist on design PR #114 can't play patterns. Close that gap in the model.

## What to build

1. **Model.** An instrument track (`TrackKind::Instrument`) gets an optional sampler definition, saved with the project, in the persisted format and the journal:
   - `zones`: a non-empty list. Each zone has `asset` (a registered asset hash, 64 hex), `rootKey` (0 to 127, default 60), `keyRange` and `velocityRange` (inclusive, 0 to 127, default the whole range), `mode` (`gated` or `oneShot`, default `gated`), and the trim and envelope fields that `xyn_sampler::SamplerZone` and `SamplerConfig` already have. Mirror those types' names and ranges; don't invent new sampler behaviour. If a field has no counterpart in `xyn-sampler`, leave it out.
   - Keep it plain data (hashes, not paths). The engine and the export resolve hashes to files through the asset store, as clips do.
   - Older projects load with no definition. A definition on a non-instrument track is refused at load and by the route.
2. **Route.** `instrument.set { trackId, sampler }` sets or replaces the whole definition; `sampler: null` clears it. Scope Edit, one transaction, undo restores the previous definition exactly, journalled, `NotFound` for an unknown track or an unregistered asset, `InvalidArgument` for bad ranges, `Unsupported` for a non-instrument track. The engine hears it through `apply` like any other edit (the `NullEngine` and the mock engine just record it). If a project-change event exists for tracks, emit it.
   - Add the schema to `crates/xyn-protocol` and the action list, and give `track.get`/project reads the definition back.
   - A shortcut is fine: `instrument.setSample { trackId, asset }` builds the one-zone default (`rootKey` 60, whole ranges, `gated`). Optional; skip it if it adds more than a few lines.
3. **Export reads the model.** In `render.rs`, an instrument track's sampler comes from its definition. `samplerAssets` in the request becomes an override for one render only (keep it working, so `render.py` and old callers pass), and the instrument JSON carries the model's zones instead of the hard-coded one-zone list. A pattern clip on an instrument track with no definition and no override is still refused, with a message that says to set the instrument's sound (`instrument.set`), not one that names `samplerAssets`.
   - Same output for the same sound: a render using the model's one-zone definition must give bit-identical audio to a render using today's `samplerAssets` override. Test it.
4. **Parity.** CLI (`xyn instrument set <track> <asset>` at least), XynScript, MCP tool list and TUI (show the instrument's sample name or hash in the track row; editing can wait) for the new route. Update `contracts/control-api.md`: the route, the model field, and that `samplerAssets` is now an override.

## Tests

- Model: round trip through save and load, a project from before this prompt still loads, a definition on an audio track is refused.
- Journal and undo: set, replace, clear, each undone and redone exactly; crash replay restores the definition.
- Schema: valid and invalid payloads (bad hash, key out of range, empty zones, unknown field).
- Render: pattern export from the model's definition, the bit-identical check against the override, the override still winning when both exist, the new refusal text.
- Daemon: extend `crates/xyn-daemon/tests/render.py` (or add a case) so one render uses `instrument.set` and no `samplerAssets`.

## Limits

Don't edit `engine/`, `modules/` or `hosts/`; Claude wires the definition into the Maolan adapter (steps 2 to 5 of the plan) once this lands, so keep the field names stable and say them in your done entry. Never name a Maolan type in `xyn-control` or `xyn-daemon`. Run the full workspace checks from the README before pushing.

Then carry straight on to 43 (same block, same effort), cut from this branch.
