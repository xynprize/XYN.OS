# Codex 3 prompt chain

You are Codex 3 on XynOS, a music-only operating system where the DAW is the OS (NixOS base, Rust-first, spec rev 0.3). Read `AGENTS.md`, `docs/02-architecture.md`, `docs/05-audio.md` (XynRecall, XynTrace), `docs/06-plugin-lab.md` (scanner), `docs/10-verification.md` (T04, T11, T12, T19, T26) and `docs/13-rust-tui.md` before the first prompt.

Your area is `xyn-recall`, `xyn-trace`, `xyn-plugin-scan` and, from prompt 14, a new `xyn-plugin-lab`. Codex 1 owns `xyn-meter`, `xyn-media`, `xyn-midi-file`, `xyn-render`, `xyn-midi-sched` and `xyn-test-signals`. Codex 2 owns the Control API crates (`xyn-model`, `xyn-protocol`, `xyn-control`, `xyn-script`, `xyn-cli`, `xyn-tui`). Claude owns `spikes/maolan`. Don't edit those. Read `docs/06-plugin-lab.md` and `docs/09-security-licensing.md` again before prompt 14.

## Effort blocks

Ethan sets your reasoning effort once per block. Run every prompt in a block back to back, then stop at the end of the block so he can change effort. Never pause mid-block to ask for an effort change.

| Block | Effort | Prompts | Status |
| --- | --- | --- | --- |
| A | xhigh | 01 | done |
| B | high | 02, 03, 04 | done |
| C | xhigh | 08 | done |
| D | high | 09, 10, 11, 12 | done |
| E | medium | 05, 06, 13, 07 | done |
| F | xhigh | 14, 15, 16 | done |
| G | high | 17, 18, 19, 20 | done |
| G2 | high | 20a | done |
| G3 | high | 20b | done |
| G4 | high | 20c | done |
| G5 | high | 20d | done |
| G6 | high | 20e | done |
| G7 | xhigh | 20f | done |
| G8 | medium | 20g | done |
| H | medium | 21, 22, 23 | done (ran before G3) |
| T | xhigh | 24, 25 | done |
| U | high | 26, 27, 28 | done |
| V | medium | 29, 30, 31 | done |
| Y | high | 32, 33 | next |
| Z | medium | 34, 35 | not started |

Chain 5 (added 2026-12-01) is blocks Y and Z, run in file order. 32 is cut from `origin/codex/c3-chain4-contracts`; each later prompt is cut from the one before. 32 fixes the CI red on #103 (a launcher fixture that needs `sleep` on PATH) and Devin's findings on #111 and #112; 33 is the load plan the engine checks before loading a plug-in; 34 derives recording inputs from the Trace graph; 35 is contracts.

Chain 4, live PipeWire (added 2026-11-30, see `docs/agents/wiring-plan.md`), is blocks T to V, run in file order. 24 is cut from `origin/main`; each later prompt is cut from the one before. Ethan approved S1 and S2 on 30 Nov 2026, so they come first. PipeWire is reached only through child processes (`pw-dump --monitor`, `pw-link`, `pw-record`), never library bindings. Tests use fake binaries on `PATH` and recorded streams; Claude records real ones in the VM.

- 24: S1, workers in a PID namespace with a trusted reaper.
- 25: S2, refuse the scan when the seccomp filter can't be installed.
- 26: live Trace from `pw-dump --monitor`.
- 27: apply a Patch plan through `pw-link`, dry run and rollback.
- 28: live Recall tap from `pw-record`.
- 29: plug-in paths on NixOS and the registry file the daemon loads.
- 30: `xyn-plugin-scan` and `xyn-trace` helper binaries.
- 31: contracts.

Chain 3 (added 2026-11-29) is blocks F to H, run in file order. 14 is cut from `origin/codex/c3-contracts`, the end of chain 2, with `origin/main` merged in; each later prompt is cut from the one before (21 from 20a's branch after 20b).

- 14: Plugin Lab build registry: immutable build records, complete-only publication, duplicate UIDs told apart by hash.
- 15: Plugin Lab A/B sessions: safe swap plans, never while recording, state carried over only when compatible and confirmed.
- 16: a sandbox the scanner applies itself: resource limits, closed descriptors, clean environment, Landlock where the kernel has it.
- 17: the three review fixes 09 skipped (#31, #32) and 13 Devin fixes on #42 to #48.
- 18: Lab measurements from captured buffers: measured versus reported latency, NaN and DC checks, tails, bypass null.
- 19: validator runner for pluginval and the VST3 validator, sandboxed, with typed options and parsed reports.
- 20: Trace latency and xrun stats from recorded `pw-top` and profiler output, attributed to a cycle, never "caused by".
- 20a: urgent sandbox fix (scans quarantined under a normal umask, #61), then Ethan's decision on two #45 findings: revoke stops capture without waiting on a stuck save, and a grant that expires mid-save leaves nothing published.
- 20b: Devin fixes for #59 and #61 to #63 (VST3 moduleinfo path, symlinks, Trace equality, correlation), plus two sandbox security findings for Ethan to decide.
- 21: Recall timeline view model, with "send to sampler" returning what `asset.register` needs.
- 22: valid-destination query for Patch drags.
- 23: contracts for chain 3.

The effort is also the first line of each prompt file.

## How to run the chain

1. At the start of each session, fetch, read `docs/agents/codex-3.md` (your notes file; create it on prompt 01) and find the first prompt not marked done there.
2. Each prompt names its branch. Branches are stacked: cut each new branch from the previous prompt's branch. 14 is cut from `origin/codex/c3-contracts`. If main moves, merge main into your branch; never rebase or force-push a pushed branch.
3. Finish the prompt, run the checks below, commit, push, and add a done entry to the notes file: prompt number, branch, head commit, checks with test count, new dependencies and licences, anything pending, how to roll back. Then start the next prompt in the block straight away.
4. Stop and wait for Ethan only at the end of a block, or for: a blocker below the prompt can't work around, a dependency with an unclear licence, any file outside your area (your four crates, `tests/fixtures/pipewire/`, `tests/fixtures/scan/`, `tests/fixtures/lab/`, `contracts/recall.md`, `contracts/trace.md`, `contracts/plugin-scan.md`, `contracts/plugin-lab.md` and your notes file), any paid service, or anything on his machines. Write the question in the notes file and carry on with the next prompt if it doesn't depend on the answer.

## Checks for every prompt

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --locked`. Give real output and counts. The workspace forbids `unsafe_code`; keep it that way. State the Big-O of new operations in doc comments. No allocation, locks, blocking or syscalls on any path marked real-time. Every new dependency: permissive licence compatible with AGPL-3.0-or-later, checked at the locked version, listed in the notes file. Lockfile changes only for dependencies you add.

## Blockers and workarounds

- No PipeWire, audio device or MIDI device in Codex Cloud. Everything is a pure library or a process supervisor tested with fixtures and fake inputs. Never claim live capture, live graph observation or real plugin scanning works.
- Engine: Maolan 0.4.29, patched upstream-first, is the engine (ADR 004, accepted 30 Nov 2026). Claude builds the adapter in `engine/maolan/`, outside this workspace, because it needs Nix and audio headers that Codex Cloud lacks. Never depend on Maolan, `engine/` or `spikes/maolan`; everything goes through the `EngineControl` trait and mock engines.
- No RXLA or third-party plugin binaries. Never obtain, download or imitate them. Scanner and validator tests use fake binaries built from this workspace. Never download pluginval or the VST3 SDK validator.
- No Nix in Codex Cloud. Report `scripts/check`, lint and VM tests as "pending: Claude runs scripts/check". Never claim they passed.
- Codex Cloud can't open pull requests (api.github.com is blocked). Push and move on; Claude opens the draft PR for each branch, stacked on the previous one. Don't retry api.github.com or look for another route.
- No fabricated numbers. A benchmark is labelled mock or cloud-only with the machine it ran on.
