Effort: high (block E, prompts 24, 25, 26 and 27)

# 26: Session view model: scenes, slots and launch intent (docs/03-daw.md "Session")

Branch: `codex/c2-scenes`, from 25's branch.

Model only. No playback, because there's no engine yet. The model has to make the docs/03-daw.md P1 gate testable: stable quantization, no double playback, stop safety, no lost state.

- `scene.create`, `scene.remove`, `scene.rename`, `scene.reorder`. Up to 128 scenes. Scenes are rows; columns are the existing tracks.
- `slot.set` puts a pattern or audio clip reference in a (track, scene) cell, or an explicit `stop` or `noChange` marker, as docs/03-daw.md asks for empty slots. `slot.clear`.
- Launch requests: `session.launchSlot`, `session.launchScene`, `session.stopTrack`, `session.stopAll`, each with a quantum (`none`, `beat`, `bar`) and optional `atTick`. The session resolves the request into a launch plan against the tempo map: for each track, what stops and what starts, and the exact tick and sample boundary. One playing slot per track; a later request for the same boundary replaces an earlier one, never doubles. The plan goes to `EngineControl` as a new method; the mock engine acknowledges it and reports what it would play.
- `session.backToArrangement` clears per-track session overrides. `session.capture` writes what the session played since a tick into arrangement clips without copying plugin chains.
- Launch state is acknowledged state, like transport: outside undo and checkpoints. Scenes and slots are model state: undoable and saved. Bump the schema with a migration.

Done when tests cover: quantized boundaries across tempo and meter changes, replacing a pending launch, no double playback for 200 generated launch sequences checked against a simple reference model, stop markers, back to arrangement, capture, launches refused while read-only, and the schema migration. Update `contracts/control-api.md`.
