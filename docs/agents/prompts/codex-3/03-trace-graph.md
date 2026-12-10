Effort: high (block B, prompts 02 to 04)

# 03: XynTrace graph model from pw-dump (T12 model half)

Branch: `codex/c3-trace-graph`, from 02's branch. New crate `crates/xyn-trace`.

Read-only model of a PipeWire graph from `pw-dump` JSON, as in docs/05-audio.md, XynTrace. No live PipeWire connection.

- Hand-write small `pw-dump`-shaped fixtures under `tests/fixtures/pipewire/` (CC0-1.0, say so in a README there): an interface sink and source, a browser stream, a MIDI port, and an engine node with internal plugin links. No real machine's dump, no user or host names.
- Parse nodes, ports and links into a typed graph: direction, media type (audio, MIDI, control), channel, sample rate, owner when known. Unknown fields are kept or ignored, never a crash; malformed input gives a positioned error with bounded memory.
- Key everything by stable properties (`node.name`, `object.path`, `port.alias` and similar), not transient numeric IDs, so a second dump with renumbered IDs maps to the same keys.
- Diff two snapshots into added, removed and changed nodes, ports and links.
- Validate a proposed link: output to input only, matching media type, and reject a link that would create a cycle (feedback). Return structured errors.

Done when: golden tests cover each fixture, a renumbered dump diffing as unchanged, an add and a remove, every link rejection, and malformed JSON. Document the Big-O of parse, diff and the cycle check.
