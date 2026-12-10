Effort: medium (block Z, prompts 34 and 35)

# 34: recording inputs from the live graph

Branch: `codex/c3-input-sources`, from 33's branch.

Recording needs a list of inputs the user can pick per track. From Trace's graph model (live or replayed), derive `input_sources(graph) -> Vec<InputSource>`: hardware capture ports and PipeWire sources, grouped into mono and stereo pairs, with stable IDs that survive a restart and a device replug (the same keys Trace already uses), the device's name, and whether Recall's consent rules allow it. Pure function, tested on the recorded `pw-dump` fixtures; Codex 2 adds the route later.

Done when: fixtures with one interface, two interfaces and a replug give stable IDs, and the contract documents the type.

## Also: the real VM recording (added 2026-12-01)

Claude recorded PipeWire from the `daos-smoke` VM test and added it as xyn-trace fixtures on draft PR #105 (branch `claude/project-thread-i968zg`, commit cf45787): `crates/xyn-trace/tests/fixtures/monitor-daos-smoke.json-stream`, `top-daos-smoke.txt`, `profiler-daos-smoke.json-stream`, linked from `tests/fixtures/pipewire/` with a provenance README. Merge `origin/main` if #105 has merged, otherwise merge that branch (it merges cleanly). Add a replay test in `crates/xyn-trace/tests/live.rs`: replaying the monitor recording whole and in 7-byte chunks must end on the same graph, with 5 nodes (Dummy-Driver, Freewheel-Driver, Midi-Bridge, alsa_playback.xynd-maolan, xyn-test-sink) and xynd's two links into the sink (output_FL/FR to playback_FL/FR), after 11 node adds, 6 removals, 6 changes, 14 link adds and 12 link removals. Use it as one of 34's input-source fixtures too, and drop "VM recording remains pending" from the fixtures README.
