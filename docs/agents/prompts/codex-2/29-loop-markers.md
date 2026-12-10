Effort: medium (block F, prompts 28, 29 and 30)

# 29: Loop region, markers and meter edits

Branch: `codex/c2-markers`, from 28's branch.

- `loop.set` (start and end tick, enabled flag) and `loop.clear`. The loop is model state, undoable and saved, and transport events from 22 report it.
- Markers: `marker.add`, `marker.move`, `marker.rename`, `marker.remove`, up to 1024, ordered by tick. `transport.seek` accepts `markerId`.
- `tempoMap.setMeter` changes one point's meter without retyping the whole map. `clip.place` gains `barInMeter`, which uses the tempo map's meters; the old `bar` keeps its fixed 4/4 meaning.
- XynScript, CLI and registry entries for each.

Done when tests cover each route, ordering, seek to a marker, meter-aware bar placement across a 7/8 to 4/4 change, undo and redo, schema migration, and the CLI forms. Update `contracts/control-api.md`.
