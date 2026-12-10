# Codex 2 prompt chain (15 to 30)

You are Codex 2 on XynOS, a music-only operating system where the DAW is the OS (NixOS base, Rust-first, spec rev 0.3). Chain 1 (15 to 21) is done; see `docs/agents/codex-2.md`. Chain 2 (22 to 30) starts below. Read `AGENTS.md`, `contracts/control-api.md`, `docs/03-daw.md`, `docs/05-audio.md`, `docs/07-runtime.md`, `docs/09-security-licensing.md`, `docs/10-verification.md` and `docs/13-rust-tui.md` before the first prompt.

Your area is the Control API crates: `xyn-model`, `xyn-protocol`, `xyn-control` (including the MCP bridge), `xyn-script`, `xyn-cli` and `xyn-tui`. Codex 1 owns `xyn-meter`, `xyn-media`, `xyn-midi-file` and its new `xyn-render`, `xyn-midi-sched` and `xyn-test-signals`. Codex 3 owns `xyn-recall`, `xyn-trace` and `xyn-plugin-scan`, including its patch planner. Claude owns `spikes/maolan`. Don't edit those. Don't map the model to Codex 1's `RenderPlan` yet; that adapter comes after both sides merge.

## Effort blocks

Ethan sets your reasoning effort once per block. Run every prompt in a block back to back, then stop at the end of the block so he can change effort. Never pause mid-block to ask for an effort change.

| Block | Effort | Prompts | Status |
| --- | --- | --- | --- |
| A | xhigh | 15, 16 | done |
| B to B4 | high | 16a to 16g, 17, 18, 19 | done |
| C | medium | 20, 21 | done |
| D | xhigh | 22, 23 | done |
| E | high | 24, 25, 26, 27 | done |
| E2 | high | 27a | done |
| E3 | high | 27b | done |
| F | medium | 28, 29, 30 | done |
| N | xhigh | 31, 32 | next |
| O | high | 33, 34, 35, 36 | not started |
| P | medium | 37, 38 | not started |

Chain 3, the daemon chain (added 2026-11-30, see `docs/agents/wiring-plan.md`), is blocks N to P, run in file order. 31 is cut from `origin/main`; each later prompt is cut from the one before. New crate `xyn-daemon` with the `xynd` binary. The Maolan adapter is Claude's and lives outside this workspace; it calls `xyn_daemon::run`, so never name an engine type in `xyn-daemon`. Don't edit `modules/`, `hosts/` or `crates/xyn-preview` (Claude switches the systemd unit).

- 31: `xyn-daemon` library and `xynd`: one control thread owns the session, per-client readers, `BUSY` on overload.
- 32: lifecycle: writer lock, journal recovery, stale socket, sd_notify, clean save on SIGTERM.
- 33: `engine.status` and `engine.restart`, `ENGINE_UNAVAILABLE` while the engine is failed.
- 34: model to `RenderPlan`, `render.export` and `render.stems` off the control thread.
- 35: solo, pan, input monitor, colour, order, height, fold, bus kind, main output, insert mix, phase, swap L/R, separation, track FX-off.
- 36: meter frames on `events.subscribe` from Codex 1's `MeterBus` (skip if 44 hasn't landed).
- 37: routes for Recall, Trace, Patch, the scanner and Plugin Lab; plug-in registry at restore.
- 38: CLI, XynScript and TUI parity, contracts.

Chain 2 in one line each:

- 22: live event stream (`events.subscribe`) with replay, per-subscriber bounded queues and MCP notifications.
- 23: per-connection capability scopes for agents, and `project.preview` dry-run with a diff.
- 24: five Devin review fixes on chains 20 and 21 (PRs #36 and #37): two script lowering bugs and three TUI bugs.
- 25: piano-roll note edits with stable note IDs, 4096 notes per pattern, linked and independent pattern duplicates.
- 26: session view model: scenes, slots and quantized launch plans (model and mock only).
- 27: `.xyn` project bundle, named snapshots restored as a copy, missing-plugin placeholders, asset audit.
- 27a: Devin review fixes for #54 to #58, red and security items first.
- 27b: move the #56 fixture under `crates/` (Nix build break), then two MCP fixes on #54.
- 28: one action registry for labels, help, completion, TUI keys and MCP descriptions.
- 29: loop region, markers and meter-aware bar placement.
- 30: TUI step grid, note list and a transport bar driven by acknowledged events.

Each prompt is stacked on the one before it in this order. 22 starts from `origin/codex/c2-tui` (chain 21's head), because its PRs are still being opened; merge `origin/main` into it first. The effort is also the first line of each prompt file.

## How to run the chain

1. At the start of each session, fetch, read `docs/agents/codex-2.md` (your notes file) and find the first prompt not marked done there.
2. Each prompt names its branch. Branches are stacked: cut each new branch from the previous prompt's branch. 22 is cut from `origin/codex/c2-tui`. If main moves, merge main into your branch; never rebase or force-push a pushed branch.
3. Finish the prompt, run the checks below, commit, push, and add a done entry to the notes file: prompt number, branch, head commit, checks with test count, new dependencies and licences, anything pending, how to roll back. Then start the next prompt in the block straight away.
4. Stop and wait for Ethan only at the end of a block, or for: a blocker below the prompt can't work around, a dependency with an unclear licence, any file outside your area (the crates above, `tests/fixtures/` files you add, `contracts/control-api.md` and your notes file), any paid service, or anything on his machines. Write the question in the notes file and carry on with the next prompt if it doesn't depend on the answer.

## Checks for every prompt

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --locked`. Give real output and counts. Every new route or behaviour gets tests against the mock engine and goes into `contracts/control-api.md`. Every model change bumps the project schema version with a migration test from the previous version. State the Big-O of new operations in doc comments. No allocation, locks or syscalls on the audio side. New dependencies: permissive licence compatible with AGPL-3.0-or-later, checked at the locked version. Rust tests and code read fixtures only from under `crates/`: the Nix build sees nothing else, so a passing plain cargo run doesn't prove it builds.

## Blockers and workarounds

- Engine: Maolan 0.4.29, patched upstream-first, is the engine (ADR 004, accepted 30 Nov 2026). Claude builds the adapter in `engine/maolan/`, outside this workspace, because it needs Nix and audio headers that Codex Cloud lacks. Never depend on Maolan, `engine/` or `spikes/maolan`; everything goes through the `EngineControl` trait and mock engines.
- No RXLA test build. Never obtain, download or imitate RXLA binaries; use the CC0-1.0 test manifests under `tests/fixtures/`.
- No Nix, audio device or PipeWire in Codex Cloud. Report `scripts/check`, lint and VM tests as "pending: Claude runs scripts/check". Never claim they passed, and never claim audio behaviour.
- Codex Cloud can't open pull requests (api.github.com is blocked). Push and move on; Claude opens the draft PR for each branch, stacked on the previous one. Don't retry api.github.com or look for another route.
- No fabricated numbers. A benchmark is labelled mock or cloud-only with the machine it ran on.
