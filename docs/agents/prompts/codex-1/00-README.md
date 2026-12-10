# Codex 1 prompt chain (01 to 42)

Run these prompts in order, one after the other, without waiting for Ethan between them: 01, then 02, and so on to 14, with 04a between 04 and 05. Then chain 2 in the blocks below. If Codex 1 runs out of limits, Codex 2 picks up the first unfinished prompt from this folder. Your first prompt still applies (project goal, Control API scope, engineering rules, agent memory, never push to main, never merge).

## Chain 2 and 3 blocks

| Block | Effort | Prompts | Status |
|---|---|---|---|
| A | high | 15a, 16, 17 | done |
| B | medium | 15b, 18, 19 | done |
| D | xhigh | 21 | done |
| E | high | 20, 22, 23 | done |
| E2 | high | 23a | done |
| F | medium | 24, 25, 26 | done |
| G | high | 27 | done |
| G2 | high | 27b | done |
| H | xhigh | 28, 29 | done |
| I | high | 30, 31, 32, 33 | done |
| J | medium | 34, 35, 36 | done |
| Q | xhigh | 43, 44 | done |
| R | high | 45, 46 | done |
| S | medium | 47, 48 | done |
| K | xhigh | 37, 38 | done (#115, #116) |
| L | high | 47a, 39, 40, 40a | 39 done (#117); 47a, 40, 40a next |
| M | medium | 41, 42 | not started |

Chain 3 (added 2026-11-29) runs D, then E, then E2, then F. Block G (27) is Ethan's decision on the rejected-render report from #40, two new All Notes Off fixes on #41 and two test-signal fixes on #51. G2 (27b) is a Devin finding on 27's first fix, added after G started.

Chain 4 (added 2026-11-29) is blocks H to J, run in file order. 28 is cut from `origin/codex/c1-contracts` (the end of chain 3) with `origin/main` merged in; each later prompt is cut from the one before. New crates `xyn-take` and `xyn-sampler`; changes to `xyn-media` and `xyn-render`. Generated tones only.

- 28: crash-safe take writer: RT ring, RF64, periodic commits, discontinuities, atomic publish, crash salvage.
- 29: sampler voices: zones, trim, reverse, pitch, AHDSR, voice pool, stealing without clicks.
- 30: live waveform peaks while a take records, reused as the cache at finish.
- 31: onset detection and slicing into sampler zones.
- 32: sampler instrument tracks in the offline renderer.
- 33: export loop region, tail until silent, and stems, published all-or-nothing.
- 34: metronome and count-in, monitor-only.
- 35: Codex Cloud benchmarks for chain 4.
- 36: contracts and READMEs for chain 4. E2 (23a) fixes Devin's findings on #38, #40 and #41 at high effort before the medium block. Block C (20 alone) is folded into E as its first prompt, so the effort order is xhigh, then high, then medium with no switching back. 21 is a new crate cut from `main` and needs nothing from 20, so it can run first. In chain 3, go by the block table, not the file numbers: 21 runs before 20. 22 needs both 20's media fixes and 21's renderer, and 23 to 26 each build on the one before.

Chain 6, the wiring chain (added 2026-11-30, see `docs/agents/wiring-plan.md`), is blocks Q to S and runs **before** chain 5: Ethan chose on 30 Nov to put the input chain behind it, because a keyboard piano needs an engine that sounds. 43 is cut from `origin/main`; each later prompt is cut from the one before. New crate `xyn-plugin-wrap`, the only crate allowed `unsafe` (Ethan approved the exception on 30 Nov 2026), confined to its `ffi` module. Don't depend on Maolan or `engine/`; Claude owns the adapter.

- 43: Xyn Sampler as a plug-in Maolan's host can load (CLAP or LV2, checked from its source), in-process host tests.
- 44: `MeterBus` in `xyn-meter`: wait-free per-track peak, RMS and true peak for Codex 2's meter stream.
- 45: import a Maolan take as an asset and clip transaction; salvage crashed takes.
- 46: render parity compare (`xyn-render compare`), tolerance profiles, JSON report.
- 47: Xyn Click plug-in: metronome and count-in on host transport.
- 48: contracts and benchmarks, then return to chain 5.

Chain 5, the input chain (added 2026-11-30), is blocks K to M. Block L opens with 47a (added 2026-12-01): Devin's fixes on Xyn Click (#107), on its own branch from `codex/c1-wiring-contracts`. 37 is cut from `origin/main`, not from the chain 4 stack; each later prompt is cut from the one before. New crate `xyn-input`, owned by Codex 1: OS-native DAW keyboard shortcuts as input modes (Off, Studio, Piano, and Typing forced while a text field has focus), keyboard to piano on a low-latency evdev path, FL Studio and Pro Tools keymaps as data, keys bound to XynOS routes, view actions, XynScript files and recorded macros. It depends on `xyn-script` read-only and on no other agent's crate. Don't edit `docs/design/` (the UI session's) or `crates/xyn-tui`, and don't add Control API routes: 41 writes them up as a proposal for Codex 2. Generated or recorded fixture input only; no live device.

- 37: modes, key model, reserved chords, O(1) resolver.
- 38: piano notes from evdev timestamps through a preallocated ring, placed on exact frames; reader closed outside Piano.
- 39: TOML keymaps, FL Studio and Pro Tools presets, user overrides, gap list.
- 40: keys that run XynScript files, macro recorder that saves verified XynScript.
- 41: `contracts/input.md`, proposed routes and view ids, replay example.
- 42: benchmarks, README, close the chain.

Run every prompt in a block back to back, then stop at the end of the block so Ethan can set the effort for the next one. Never pause mid-block for effort. 15a and 15b stay on `codex/c1-xyn-cli` (draft PR #20). 16 to 19 are new crates on their own stack cut from `main`, so they don't wait on the Control API PRs. Chain 3's crates are `xyn-render`, `xyn-midi-sched` and `xyn-test-signals`, plus the contracts for Codex 1's media crates. Chain 4 adds `xyn-take` and `xyn-sampler`; chain 5 adds `xyn-input`. Codex 2 owns `xyn-model`, `xyn-protocol`, `xyn-control`, `xyn-script`, `xyn-cli` and `xyn-tui` from its own chain, except for the 15a and 15b fixes. Codex 3 owns `xyn-recall`, `xyn-trace`, `xyn-plugin-scan` and `xyn-plugin-lab`, and Claude owns `spikes/maolan`. Don't edit those outside 15a and 15b.

## Effort blocks

Ethan sets Codex's reasoning effort once per block, never between prompts. Do not pause to ask for an effort change.

| Block | Effort | Prompts | Status |
| --- | --- | --- | --- |
| A | mixed | 01 to 10, with 04a | done |
| B | high | 11, 12, 13, 14 | next |

Block B runs at high as one block. Each prompt builds on the one before (lexer, parser, lowering, then the CLI that runs scripts), so the order can't change. 11 and 14 alone would be fine at medium, but one setting for the whole block beats switching three times. Run 11 to 14 back to back without stopping.

The effort is also the first line of each prompt file.

## How to run the chain

1. At the start of each session, fetch, read `docs/agents/codex-1.md` (the notes file) and agent memory, and find the first prompt not marked done there.
2. Each prompt names its branch. Branches are stacked: cut each new branch from the previous prompt's branch (01 uses the existing `codex/c1-review-fixes`), so later work builds on earlier work before it merges. If main has moved, merge main into your branch; never rebase or force-push a branch you already pushed.
3. Finish the prompt, run the checks below, commit, push, and add a done entry to the notes file (prompt number, branch, head commit, checks with test count, anything pending). Then start the next prompt immediately.
4. Stop and wait for Ethan only for: a blocker in the list below that the prompt can't work around, a dependency with an unclear licence, anything outside `crates/`, `tests/fixtures/`, `contracts/` and the notes file, any paid service, or anything on his PC. Write the question in the notes file and move on to the next prompt if it doesn't depend on the answer.

## Checks for every prompt

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --locked`. Give real output and counts. Every new route or behaviour gets tests against the mock engine. Update `contracts/control-api.md` whenever a route or the engine trait changes. State the Big-O of new operations in doc comments. No allocation, locks or syscalls on the audio side.

## Blockers and workarounds

- Engine: Maolan 0.4.29, patched upstream-first, is the engine (ADR 004, accepted 30 Nov 2026). Claude builds the adapter in `engine/maolan/`, outside this workspace, because it needs Nix and audio headers that Codex Cloud lacks. Never depend on Maolan, `engine/` or `spikes/maolan`; everything goes through the `EngineControl` trait and mock engines.
- No RXLA test build. Never obtain, download or imitate RXLA binaries. Use the open CC0-1.0 test manifest from prompt 10 under `tests/fixtures/`.
- No Nix in Codex Cloud. Report `scripts/check`, lint and VM tests as "pending: Claude runs scripts/check". Never claim they passed.
- Codex Cloud cannot open pull requests (api.github.com is blocked). Push and move on; Claude opens the draft PR for each branch, stacked on the previous one. Do not retry api.github.com or look for another route.
