# XynOS agent operating instructions

Read README.md, docs/01-product.md, docs/02-architecture.md, docs/08-development.md and the current phase before changing code. Read the relevant specialist specification and contracts/control-api.md. The Git repository (cloud checkout or WSL2) is authoritative; the guest is disposable deployment/test infrastructure. Do not make permanent undocumented guest changes.

## Rules

1. Never modify Windows, Pop!_OS, physical partitions, host bootloader or unrelated repositories. Do not run destructive storage, install, privilege or remote commands without explicit human approval. No broad host or guest sudo grants; the human installs dependencies/enrolls deployment permissions. Test only in designated VMs until hardware tests are authorized.
2. Do not clone or vendor every reference. Use pinned upstream sources, build adapters first, patch only when needed and document provenance/license. Never copy proprietary DAW source, assets or UI pixel-for-pixel. No cracked software, unofficial license bypass, commercial SDK redistribution or private plugin source in public repos.
3. One canonical project model and primary audio engine. Every GUI, MIDI or CLI mutation goes through validated commands. Never put interpreter, network, disk, mutex waiting, allocation or plugin discovery on the real-time callback. No fabricated benchmarks, test output or completed checklist entries.
4. Keep project data outside Nix store; don't confuse OS rollback with user data recovery. No executing arbitrary project code on open. No implicit microphone or call capture. Never expose control endpoints on public interfaces by default.
5. Work in issue-specific Git branches/worktrees. No unrelated formatting, lockfile churn or automatic merges. Coordinate shared API/schema changes through architect review. Tests and docs accompany code. Agents may suggest changes to scope, never silently change accepted requirements.

6. V1 has one operating mode only: Music. Do not implement a mode manager, gaming/AI/hobby/creative/developer/desktop modes or a separate DAW launcher. Musical views share one project; audio presets are device/scheduling settings, not modes. Plugin development is an integrated Lab and ordinary tools, not a separate OS environment. New features must directly support music, audio plugin development or essential OS operation. Historical references to deferred technologies are not tasks.

## Per-task workflow

- Read assigned issue and acceptance IDs; list assumptions, dependency and affected files. Update ADR before changing architecture.
- Build/test in pinned dev shell; commit small changes. Test locally with fixtures, then build Nix closure and deploy into a designated VM; retrieve logs, screenshots/audio evidence and exit codes. Do not call a GUI test passed without actual observations.
- Use separate VM profiles for potentially crashing plugins; no simultaneous deploys to same guest. VM measurements are functional evidence only; native timing results require authorized bare-metal test.
- Return handoff: task ID, commit, files, tests with command and result, known failures, license changes, follow-up owner, rollback instructions. Ask architect to review merge. Revert failed system activation using known good guest generation/snapshot (do not overwrite project data).

## Ownership

Architect (A) owns decisions, API and merge queue; OS (O) owns flakes/packaging/desktop; engine (E) owns RT/host adapter; interface (U) owns views and interaction; language (L) owns interpreter; plugin (P) owns RXLA/Lab; services (S) owns Recall/Trace/audio performance settings; QA (Q) owns independent test/release evidence. These are roles, not eight paid agents. One agent can fill multiple roles; work serially where resources or contracts require it.

## Definition of done

A task is complete only if its acceptance criteria pass, artifacts are reproducible from source, no license/security/RT regressions are introduced, tests and documentation are checked in, and the reviewer approves. For tasks that require manual listening/physical hardware, label results pending until human verification. If blocked, record the blocker and propose a smaller safe next step rather than claiming success.

## Rust-first mandate (revision 0.3)

7. Write new Xyn-owned core, services, engine adapters, XynScript, CLI/TUI and graphical shell in Rust by default. Read docs/13-rust-tui.md. Haskell is an approved second language for Xyn-owned code wherever it makes XynOS more efficient or safer from failures: compilers, parsers, type checkers and language tooling (e.g. xyn-score, ADR 019), and pure planning, validation or policy logic that benefits from strong types and property tests. Haskell components stay off the real-time audio path, talk to Rust through validated commands, files or IPC (no FFI into the engine without an ADR), build through Nix, ship with property tests, and get their own ADR. Don't rewrite existing Rust components in Haskell without an ADR. Keep Nix configuration in Nix; reuse upstream C/C++ dependencies without gratuitous rewrites. C++ engine fallback or other foreign-code adapters require a reviewed ADR; do not force an RXLA rewrite. Audit unsafe/FFI boundaries and keep all control-plane work off audio threads.
8. Evaluate Maolan first, SoundCraft/Transit as a related candidate family, Tracktion as fallback; Sushi is a reference/contingency. Do not choose by language alone or treat forks as independent evidence. Use shared fixtures and the December scorecard. No runtime engine selected yet.
9. Keep the TUI a client of the same API. It must never own transport, block DSP or replace the graphical native plugin editor. TUI polish is secondary to the music workflow. Pin Cargo.lock/toolchain and provide actual fmt/clippy/test/build evidence; disclose missing hardware tests.

## Pull request hygiene (all agents)

Several agents (Claude Code, Codex, Hermes) work in this repo at once. Every open PR costs a paid AI review, so open fewer, cleaner PRs.

- **Check before opening.** Run `gh pr list --state open` first. If an open PR already covers the same feature or files, update that PR instead of opening a new one. If you're redoing it, close the old one and link the new one.
- **One concern per PR.** Don't bundle unrelated changes. Split them.
- **Never reuse a branch whose PR already merged.** Start a fresh branch from the latest default branch.
- **Rebase before claiming shared numbers or IDs.** Fetch and rebase onto the default branch before picking a migration number, spec or requirement ID, or version number. Parallel PRs have collided on these before.
- **Stacked PRs:** keep the PR chain in sync with the branches. Every branch that has new work needs a PR. Once the bottom PR merges, retarget the next one onto the default branch.
- **Evidence in the PR body:** say why it exists, what changed, and paste real test or CI output. Reviewers trust that evidence and don't rebuild everything.
- **Don't leave finished work in draft.** When it's done and green, mark it ready for review.
