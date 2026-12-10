Effort: high (block D, prompts 09 to 12)

# 09: Live graph updates from registry events (T12)

Branch: `codex/c3-trace-events`, from 08's branch. Code in `crates/xyn-trace`.

Today 03 builds a graph from a whole `pw-dump`. Live Trace has to follow a stream of registry events instead. Add an event model for the PipeWire registry shapes that matter: global added and removed for nodes, ports, links and devices, and info or param changes. Apply events incrementally to the graph.

- Removing a node removes its ports and every link that touches them, so no link is ever left stale.
- Events can arrive out of order (a link before its ports, or a port before its node). Hold these in a bounded pending set, apply them when their parents arrive, and drop them with a counted warning when the set is full or the parent is removed.
- Each event updates the graph in O(1) amortized time, or O(degree) for removals. State the bound.
- Emit change notifications that 03's diff would agree with, so a UI can follow along without re-diffing the whole graph.
- Read recorded event logs as JSON lines. Size limits match 03's parser.

Done when:

- Replaying an event log ends in the same graph as parsing the matching final `pw-dump`, for each fixture.
- Tests cover: removing a node with live links, out-of-order arrival, a pending-set overflow, a parent removed while its children are pending, and replay matching diff output.
- A proptest shows that any event order of the same log converges to the same graph, or reports the same dropped count.

Hand-made fixtures are CC0-1.0.
