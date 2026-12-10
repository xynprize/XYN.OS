Effort: xhigh (block C, prompt 08)

# 08: XynPatch route planner with feedback safety (docs/03-daw.md Patch, docs/05-audio.md XynTrace / XynPatch, T12)

Branch: `codex/c3-patch-plan`, from 04's branch (`codex/c3-plugin-scan`). First merge `origin/codex/c3-recall-ring` into each of `c3-recall-export`, `c3-trace-graph` and `c3-plugin-scan` in that order, and push, so the Recall drop-order fix (1ee13aa) and the chain 2 prompts reach the whole stack. Code goes in `crates/xyn-trace`.

## Review fixes first (Devin on #32, branch `codex/c3-trace-graph`)

Do these on `codex/c3-trace-graph` after the merge above, push, then merge `c3-trace-graph` forward into `c3-plugin-scan` before starting the planner. The planner keys everything on stable node identity, so it must be right first.

1. Shared stream names (red). `Graph::parse` rejects the whole snapshot when two nodes share `node.name`, which application streams routinely do. Build the node key from `node.name` plus `object.path`, and add other properties only if they stay the same across restarts (for example `media.name` or `application.name`; never `object.serial` or any numeric ID). Document the chosen key in contracts/trace.md. Resolve collisions before inserting, never by array order or dump-local IDs. If two nodes are still indistinguishable after every stable property, keep the snapshot and return a typed ambiguity in the graph (both nodes listed), not an error for the whole dump. Test: a fixture with two `player` streams with distinct `object.path`, then the same fixture reordered and renumbered, gives an identical graph and links; plus a truly ambiguous pair.
2. Negotiated rate (yellow). Read the current rate from `info.params.Format` (the active format, not `EnumFormat`, which lists supported rates) for nodes and ports, nonzero only. Fall back to the `audio.rate` property, then the parent node, as now. Test: two snapshots that differ only in `Format` rate (48000 to 44100) report a sample-rate change for that stream.
3. Owner via client (yellow). Index `PipeWire:Interface:Client` objects by dump-local ID before walking nodes, and use the node's `client.id` to find the client's `application.name` when the node has neither `application.name` nor `node.owner`. A missing client leaves the owner unknown, not an error. The numeric client ID never enters stable identity. Test: the client appears after the node in the array.

Keep the existing tests green and run `cargo test -p xyn-trace`.

Patch is the editing side of Trace. Given 03's graph and a list of proposed link changes, return either a validated plan or a structured error. It never touches PipeWire. A later adapter applies the plan.

- Typed ports: audio, MIDI and control never connect across types. Direction must be output to input. Channel counts and positions map by an explicit rule (mono to stereo duplicates, stereo to mono is refused unless the edit asks for a downmix), and every mismatch is named in the error.
- Feedback safety: refuse any edit that closes an instantaneous cycle, and name the cycle as a path of node and port IDs. A cycle is allowed only through an edge the edit marks as an explicit delay, as docs/05-audio.md says.
- Capture safety: refuse a link from a microphone, a communication stream (for example `media.role` = `Communication`) or an unknown source into a Recall capture node, unless the edit carries a consent marker for that exact stable source ID. Classify sources by stable properties, never by node IDs, which change.
- Batches are atomic. Validate the whole batch against the graph as it would be after the batch, then return the plan in the order it must be applied: removals before additions, with no moment where a cycle exists mid-plan.
- Applying a plan to a cloned graph gives a graph that 03's diff reports as exactly the planned change. Planning the same edit twice gives the same plan, and a link that already exists is a no-op, not an error.
- Cycle checks are incremental, not a full search per link. State the Big-O for single edits and batches.

Done when:

- Tests cover each rejection with its error path: type, direction, channels, cycle, delayed-edge exception, capture consent.
- Batch atomicity is tested: one bad link rejects the whole batch with no partial plan.
- Plan ordering, no-op links and plan application matching the diff are tested.
- A property test (proptest is already a test-only dependency) shows that no accepted plan ever leaves an instantaneous cycle in random graphs with random edits.

Fixtures are CC0-1.0 under `tests/fixtures/pipewire/`.
