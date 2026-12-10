Effort: high (block E, prompts 24, 25, 26 and 27)

# 25: Piano-roll note editing and pattern duplicates (docs/03-daw.md P0 piano roll)

Branch: `codex/c2-note-edits`, from 23's branch (after 24's fixes are merged in).

Today `pattern.setNotes` replaces up to 64 notes at once. The piano roll needs small edits on bigger patterns.

- Give each note a stable caller-supplied UUID. Raise the cap to 4096 notes per pattern and 65,536 per project, held in a structure ordered by `(startTick, pitch, noteId)` so range queries are O(log n + k). State the Big-O of every operation.
- New routes, all transactional and undoable: `note.add`, `note.remove`, `note.move` (tick delta and pitch delta), `note.resize` (new length, optional anchor at end), `note.setVelocity`, `note.quantize` (grid in ticks, strength 0–100 %, start only or start and end), `note.transpose` (semitones, clamps rejected, not silently clipped), and `note.duplicate` (copy a set of notes by an offset with fresh IDs). Each takes a list of note IDs, up to 512 per call. A move or resize that leaves the pattern, or would make two notes with the same pitch overlap, is refused with the offending note IDs.
- `pattern.duplicate` with `mode: "linked" | "independent"`. Linked clips share one pattern (edits show in both); independent makes a new pattern with fresh note IDs. Snapshots show which clips share a pattern, so the UI can label it as docs/03-daw.md asks.
- `pattern.notesInRange` query: tick range and optional pitch range, paged.
- Keep `pattern.setNotes` working (it assigns IDs) and keep the existing step routes.
- Bump the schema with a migration that gives existing notes deterministic IDs (derived from pattern ID and index, documented), and test schema 7 to the new version.
- XynScript and CLI: `notes <pattern> add|move|quantize|transpose ...` quick forms lowered into one transaction.

Done when tests cover each route, every refusal, undo and redo, linked versus independent duplicates, range queries against a brute-force reference on generated patterns, the 4096-note cap, migration from schema 7, and the CLI forms. Update `contracts/control-api.md`.
