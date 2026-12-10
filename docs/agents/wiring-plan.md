# Wiring the DAOS end to end: gaps and the next prompt chains

Revised 30 Nov 2026, 23:30 UTC, against `main` at `7b962f8` (all three Codex stacks merged in #84,
review fixes in #85) and draft PR #86. First version: 30 Nov, 01:45 UTC. Read-only review: nothing here
was built or run. [status.md](../status.md) stays the record of what was run.

## Where XynOS is

Everything the three Codex chains planned is merged: model, Control API, journal, undo, XynScript, CLI,
TUI, scenes, bundles, loop and markers, offline renderer, sampler, take writer, slicing, metering, MIDI
scheduling, Recall, Trace, the sandboxed scanner and Plugin Lab. Codex 1 has a new input chain written
(37 to 42) but not started. Codex 2 finished 30. Codex 3 finished 20g.

None of it makes sound yet. The VM installed no Xyn programs and nothing served `xyn` or the TUI.
Draft PR #86 (merge thread) fixes the first half: `modules/apps` installs the workspace binaries, and
`xyn-control-preview` runs the real `Session` with a no-audio engine as a user service on
`$XDG_RUNTIME_DIR/xyn/control.sock`. It is a stand-in for `xynd`.

## Implementation gaps

| # | Gap | Today | Owner |
|---|---|---|---|
| G1 | Engine decision | ADR 004 unwritten; due 15 Dec. Lean: Maolan 0.4.29 + three patches | Claude |
| G2 | A real `EngineControl` | Only mocks and #86's no-audio engine. The spike's `MaolanBackend` drives Maolan (device, track add/remove, clip, level, arm, seek, play, record, stop, connect, offline bounce) but sits behind its own spike port, outside the workspace | Claude |
| G3 | The daemon | #86 serves one `Session` with no engine. Missing: journal recovery at start, clean save on stop, systemd readiness, engine health and restart, an engine-failure state clients can see | Codex 2 |
| G4 | Engine crash boundary | Undecided whether the engine runs in the daemon process or its own (docs/02 allows same-process only with an ADR) | Claude, in ADR 004 |
| G5 | Rendering through the API | No model to `RenderPlan` adapter, no `render.*` or bounce routes | Codex 2 |
| G6 | Meters | `xyn-meter` measures, nothing publishes levels to clients | Codex 1 + Codex 2 |
| G7 | Xyn's own instruments in the engine | Sampler, MIDI scheduler and click run only in the offline renderer. Maolan hosts plugins and its own tracks, not Xyn code | Codex 1 |
| G8 | Recording | Maolan writes its own takes; nothing imports them as Xyn assets and clips, or salvages a crashed take | Codex 1 |
| G9 | Mixer fields the UI needs | No solo, pan, input monitor, colour, order, height, fold, bus vs return, main output, insert mix, or the four item-11 controls (phase, swap L/R, separation, track FX-off) | Codex 2 |
| G10 | Live PipeWire | Trace and Recall read only saved files; Patch plans are never applied | Codex 3 |
| G11 | Plugins on NixOS | Scanner never pointed at Nix plugin paths; no registry the daemon loads; S1 and S2 approved but not built | Codex 3 + Claude (Nix) |
| G12 | Proof | No VM test plays a project through the engine and captures it | Claude |

## What can be built first

**The daemon (Codex 2, can start now).** Turn #86's preview into a library crate `xyn-daemon` with
`run<E: EngineControl>(engine, config)` and a `xynd` binary that uses the no-audio engine. One control
thread owns the `Session`; each client gets a reader thread that forwards frames over a bounded channel,
so an event subscription never blocks other clients. Start-up takes the writer lock and replays the
journal; SIGTERM saves and exits cleanly; systemd gets READY and WATCHDOG. `xynd` takes over #86's socket
and unit, and `xyn-preview` is removed.

**The Maolan adapter (Claude, can start now, needs Nix).** Codex Cloud has no Nix and no ALSA or JACK
headers, and Maolan's `audio`/`midi`/`plugins` features need them, so the adapter stays out of the main
workspace (as the spike does) to keep Codex builds green:

1. ADR 004: Maolan 0.4.29 pinned, the three patches, upstream PRs, and the crash boundary (proposal:
   same process for 0.1, engine process split in 0.3 once the IPC exists).
2. `engine/maolan/` workspace: `MaolanEngine` implementing `xyn_control::EngineControl` by lifting the
   spike's `maolan.rs`. Maolan is async, so each call blocks on Maolan's `Response` with a timeout and
   acknowledges only after it arrives. First slice: `track.create`, `track.remove`, `track.set` (gain,
   mute, arm), `transport.*`, `clip.place` for audio assets, `restore_project` (replay the model into a
   fresh engine, as the spike's restart test does), and `apply_transaction` as validate all, then apply,
   with restore on failure. Everything else keeps the trait's `Unsupported` default, so clients see it
   honestly.
3. `xynd-maolan` binary: `xyn_daemon::run(MaolanEngine::new(..))`. Until `xyn-daemon` lands, test the
   adapter against `Session` directly.
4. Nix: package `xynd-maolan`, point the user unit at it, `LimitRTPRIO`, run through PipeWire's JACK.
5. VM test `daos-smoke`: `xyn` creates a track, places a generated tone, plays; the test captures it
   from PipeWire and checks the level. This is the first end-to-end proof.
6. Then plug-ins through the patched host, MIDI playback, offline bounce, and whatever of G9 Maolan's
   actions support at 0.4.29 (check its `Action` enum before promising any of them).

## Updated prompt chains

Effort blocks follow [CHAINS.md](prompts/CHAINS.md). Model is the pick if the prompt goes to a Claude
agent instead of Codex: **Opus** for new architecture, real-time, crash and security boundaries;
**Sonnet** for work that follows an existing pattern.

### Codex 2, chain 3: the daemon (prompts 31 to 38, cut from `main`)

| Block | Effort | Prompts |
|---|---|---|
| N | xhigh | 31, 32 |
| O | high | 33, 34, 35, 36 |
| P | medium | 37, 38 |

| # | Prompt | Model |
|---|---|---|
| 31 | `xyn-daemon` library and `xynd` (no-audio engine), control thread plus per-client readers, replaces `xyn-preview` | Opus |
| 32 | Lifecycle: writer lock, journal recovery at start, save on SIGTERM, sd_notify READY and WATCHDOG, tests that kill the daemon mid-edit | Opus |
| 33 | Engine health: `engine.status` route and event, an engine-failed state that refuses edits with a typed error, restart and replay through `restore_project` | Opus |
| 34 | Model → `RenderPlan` adapter, `render.export` and `render.stems` routes run off the control thread | Opus |
| 35 | G9 fields with schema bump and migration test: solo, pan, input monitor, colour, order, height, fold, bus vs return, main output, insert mix, phase invert, swap L/R, separation (-1 to 1, `side *= 1 - amount`), track FX-off holding inserts without touching their own bypass | Sonnet |
| 36 | Meter frames on `events.subscribe`: latest value per track, coalesced, rate-limited, never queued unbounded | Opus |
| 37 | Routes for Codex 3's libraries (`recall.*`, `trace.graph`, `patch.*`, `plugin.scan`, `lab.*`) and loading the plugin registry into `has_plugin_descriptor` | Sonnet |
| 38 | CLI, XynScript and TUI parity for 31 to 37, contracts | Sonnet |

### Codex 1, chain 6: what the engine hosts (prompts 43 to 48, cut from `main`)

Runs before the written input chain (37 to 42), as Ethan chose: a keyboard piano needs an engine that sounds.

| Block | Effort | Prompts |
|---|---|---|
| Q | xhigh | 43, 44 |
| R | high | 45, 46 |
| S | medium | 47, 48 |

| # | Prompt | Model |
|---|---|---|
| 43 | Instrument boundary: wrap the sampler and click as a plug-in Maolan's host can load (check which formats it loads; CLAP or LV2). Uses the `unsafe_code` exception Ethan approved, confined to `xyn-plugin-wrap`'s `ffi` module | Opus |
| 44 | Meter bus: engine-neutral lock-free per-track peak, RMS and true-peak frames from the audio side, consumed by Codex 2's 36 | Opus |
| 45 | Take import: when a Maolan recording stops, verify the file, build its waveform cache, `asset.register` and `clip.place` in one transaction; salvage a take cut short by a crash at daemon start | Opus |
| 46 | Render parity library: compare `xyn-render` output with an engine bounce (null test, stated tolerance); Claude runs it in the VM | Opus |
| 47 | Count-in and metronome through the 43 boundary | Sonnet |
| 48 | Fixtures, benchmarks, contracts | Sonnet |

### Codex 3, chain 4: live PipeWire and approved sandboxing (prompts 24 to 31, cut from `main`)

| Block | Effort | Prompts |
|---|---|---|
| T | xhigh | 24, 25 |
| U | high | 26, 27, 28 |
| V | medium | 29, 30, 31 |

| # | Prompt | Model |
|---|---|---|
| 24 | S1 (approved 30 Nov): scanner and validator workers in their own PID namespace with a trusted init and reaper; the supervisor stays outside; process isolation reported separately | Opus |
| 25 | S2 (approved 30 Nov): refuse the scan with a typed error before the tool runs when the seccomp filter can't be installed; injected-failure test | Opus |
| 26 | Live Trace from a `pw-dump --monitor` child feeding the existing graph model; tests replay recorded streams | Opus |
| 27 | Patch apply: validated plan to `pw-link` changes, dry run, rollback on partial failure | Opus |
| 28 | Live Recall tap: opt-in PipeWire capture child into the ring, consent checks unchanged | Opus |
| 29 | Plugin paths on NixOS (`NIX_PROFILES`, `~/.vst3`, `~/.lv2`, `~/.clap`) and a registry file the daemon loads | Sonnet |
| 30 | `xyn-plugin-scan` and `xyn-trace` helper binaries for systemd | Sonnet |
| 31 | Contracts and READMEs | Sonnet |

No PipeWire in Codex Cloud: 26 to 28 are tested on recorded output, and Claude records real fixtures
from the VM.

### Claude (outside `crates/`)

| # | Task | Model |
|---|---|---|
| C1 | ADR 004 with the crash-boundary decision | Opus |
| C2 | `engine/maolan` adapter, first slice, and `xynd-maolan` | Opus |
| C3 | Nix: package it, swap the user unit from the preview, RT limits | Sonnet |
| C4 | VM test `daos-smoke` | Opus |
| C5 | Open the three Maolan patches upstream | Sonnet |
| C6 | Record real `pw-dump --monitor` and `pw-top` fixtures in the VM for Codex 3 | Sonnet |

## Order

1. Now, in parallel: C1, C2 (against `Session` directly), Codex 2 block N, Codex 3 block T, Codex 1 43.
2. When 31 lands: C2 links `xyn-daemon`, then C3 and C4. A passing `daos-smoke` is the 0.1 milestone's
   "audible audio" evidence, and should come before 15 Dec.
3. Then Codex 2 block O, Codex 1 44 to 46 and Codex 3 block U, which the design thread wires into
   the Iced shell.

Ethan's decisions, 30 Nov 2026 (23:09 UTC): **yes** to one `unsafe_code` exception, scoped to a new
`xyn-plugin-wrap` crate's `ffi` module, for 43; **yes**, Codex 1's input chain (37 to 42) waits behind
chain 6. Prompt files for all three chains are under `docs/agents/prompts/codex-{1,2,3}/`.

## Next chains (added 2026-12-01)

Codex 1's chains 6 (blocks Q to S), Codex 2's chain 3 (N to P) and Codex 3's chain 4 (T to V) are done; their PRs are #95 to #103 and #107 to #113. Codex 1 moves to chain 5 (the input chain, K to M), with Devin's Xyn Click fixes as 47a at the start of block L.

| Agent | Block | Effort | Prompts |
|---|---|---|---|
| Codex 2, chain 4 (on Ethan's PC) | W | high | 39, 40, 41: done (c2-review-fixes-8, c2-engine-context, c2-take-wiring) |
| | W4 | high | 42c 43's clip edits (done on c2-clip-edits) rebuilt on main, dropping Codex 2's 41a (main's #128 owns `instrument.set`); 42b Devin fixes on #122 to #124; 43a window fields (strip read-back, colour and order at create, `track.reorder`, audio input, effect names) |
| | X | xhigh | 44 strip plays live (pan, phase, swap, width, FX off, solo, meters); merges #105, #121 and the pattern thread's branch first |
| | X2 | high | 47 parity, contracts, daos-smoke; then Ethan tests |
| Claude, pattern playback thread | | | 41a instrument sound, 45 instrument tracks, 46 pattern clips, live loop, pattern/song mode (branch `claude/project-thread-0oavtk`, from c2-take-wiring) |
| Codex 3, chain 5 | Y | high | 32 review fixes (25c, 29a, 30a), 33 plug-in load plan and state checks |
| | Z | medium | 34 recording inputs from the Trace graph, 35 contracts |

Claude, alongside: the Maolan side of 40 (bundles with audio, loading a CLAP through 33's load plan), routing Xyn Click to a monitor path kept out of exports, recording through Maolan for 41, C5 (upstream patches) and C6 (pw-dump fixtures from the VM).
