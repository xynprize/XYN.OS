Effort: high (block U, prompts 26 to 28)

# 26: live Trace

Branch: `codex/c3-live-trace`, from 25's branch.

Trace reads saved `pw-dump` files. Add a live source: a supervised `pw-dump --monitor` child whose JSON stream feeds the existing graph model incrementally (adds, changes, removals). No PipeWire library bindings; the child keeps PipeWire out of the process.

- Restart the child with backoff if it exits; mark the graph stale meanwhile.
- Bounded memory: cap object count and line length, report overflow.
- Same model and events as the file source, so clients can't tell them apart except by a `source` field.

No PipeWire in Codex Cloud: write a replay test from a recorded monitor stream under `tests/fixtures/pipewire/`. Claude records real streams in the VM (task C6 in `docs/agents/wiring-plan.md`); until then, use the existing dumps turned into a synthetic stream.

Done when: replayed streams produce the same graph as the equivalent dumps; a killed child restarts and the graph recovers; caps hold under an oversized stream.
