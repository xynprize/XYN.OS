Effort: high (block O, prompts 33 to 36)

# 35: mixer and track fields the interface needs

Branch: `codex/c2-mixer-fields`, from 34's branch.

The interface design lists what the engine cannot hold yet in `docs/design/08-tracks.md`, "What the engine cannot hold yet" (read it; don't edit `docs/design/`). Ethan asked for all of item 11. Add to the model, protocol, `track.set` / `bus.create` and the mock engine, with one schema version bump and a migration test from the previous version:

- solo (with solo-safe on buses), pan (-1 to 1), input monitor (off, auto, on);
- colour, display order, row height, folded;
- bus kind: bus or return;
- track main output (a bus or the master), separate from channel-level `route.connect`;
- per-insert mix amount (0 to 1);
- item 11: phase invert (both channels), swap L/R, stereo separation from -1 to 1 (proposed `side *= 1 - amount`: 1 is mono, 0 untouched, -1 twice as wide), and a track FX-off switch that holds every insert without changing each insert's own bypass flag.

The engine decides where these sit in the signal path; document the order the mock and `xyn-render` use. Render support in `xyn-render` is Codex 1's: if it lacks a field, 34's adapter returns a typed error for it.

Done when: every field round-trips through save, open, undo, redo, transactions and the event stream; the migration test opens a previous-version project; solo logic is tested with buses and solo-safe.
