Effort: high (block G, prompts 17, 18, 19 and 20)

# 20: Trace latency and xrun stats (docs/03-daw.md Trace, docs/05-audio.md)

Branch: `codex/c3-trace-stats`, from 19's branch. Code in `crates/xyn-trace`.

Trace should show stream latency and xrun counters, with honest limits on what can be attributed. Parse recorded stats rather than talking to PipeWire.

- Read `pw-top -b` batch output and recorded PipeWire profiler samples (whichever shapes you can document from public sources; write CC0-1.0 fixtures by hand under `tests/fixtures/pipewire/`). Extract per-node quantum, rate, wait and busy times, xrun counts, and driver.
- Join stats to the graph by the stable node key and ambiguity rules from 03 and 17, never by node ID across samples.
- Keep a bounded history per node (fixed ring, stated size) and report deltas, not totals, for xruns.
- Attribution: an xrun belongs to a driver cycle; say which nodes ran in that cycle, and mark the result as "in the same cycle", never "caused by". Unknown or missing fields stay unknown.
- Size limits match 03's parser.

Done when tests cover each fixture, joining after a node is renumbered, ambiguous nodes, xrun deltas across a counter reset, history wrap, and missing fields left unknown. Update `contracts/trace.md`.
