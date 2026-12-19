# Maolan upstream queue

What XynOS offers back to Maolan ([maolan/engine](https://github.com/maolan/engine) and
[maolan/plugin-host](https://github.com/maolan/plugin-host), both BSD-2-Clause), under the upstream-first policy in
[docs/09-security-licensing.md](../../docs/09-security-licensing.md) and [ADR 004](../../docs/adr/004-audio-engine.md).
Each file below is ready to paste into GitHub: the first heading is the title, everything under it is the body.

| ID | Kind | Repo | What | Text | Status |
|----|------|------|------|------|--------|
| A | PR | engine | Offline bounce reads WAV clips at random access, not through the real-time rings | [pr-a-offline-bounce.md](pr-a-offline-bounce.md) | Drafted, not posted |
| B | PR | engine | `add_track` works when the JACK backend is open | [pr-b-jack-add-track.md](pr-b-jack-add-track.md) | Drafted, not posted |
| C | PR | plugin-host | Linux VST3: `ModuleEntry`, `IRunLoop`, editor painting | [pr-c-linux-vst3.md](pr-c-linux-vst3.md) | Drafted, not posted |
| D | Issue | engine | A compressed clip's first read ignores its start frame | [issue-d-stream-first-read.md](issue-d-stream-first-read.md) | Drafted, not posted |
| E | Issue | engine | A clip whose file fails to load plays as silence with no error | [issue-e-silent-clip-load.md](issue-e-silent-clip-load.md) | Drafted, not posted |
| F | Issue | engine | The ALSA backend always opens a capture device | [issue-f-alsa-capture.md](issue-f-alsa-capture.md) | Drafted, not posted |
| G | Issue | plugin-host | CLAP main-thread and restart requests, and VST3 `restartComponent`, are ignored | [issue-g-plugin-callbacks.md](issue-g-plugin-callbacks.md) | Drafted, not posted |
| H | Issue | engine | Offline renders of compressed or foreign-rate clips | [issue-h-offline-compressed.md](issue-h-offline-compressed.md) | Drafted, not posted |
| I | Issue | plugin-host | The VST3 scan skips symlinked bundles (NixOS) | [issue-i-vst3-symlinks.md](issue-i-vst3-symlinks.md) | Drafted, not posted |

When something is posted, put its link in the Status column. If upstream takes a patch, move the pin to the release
that contains it (ADR 004) and delete the patch file.

## Base and checks

The patches are in [spikes/maolan/patches/](../../spikes/maolan/patches/), made with `git diff` against the newest
releases on crates.io on 1 Dec 2026: `maolan-engine 0.4.29` (git `ccf60d7`) and `maolan-plugin-host 0.1.3` (git
`19da775`). A and B touch different files and apply on their own. Upstream `main` may have moved since then: apply with
`git apply --3way` and rerun the checks before opening a PR.

Checks run on 1 Dec 2026 on the patched trees, rustc 1.99.1, debug builds (Maolan's `AGENTS.md` routine):

- engine with A and B, features `audio,midi,plugins`: `cargo fmt --check` clean; `cargo test` 528 passed, 1 ignored;
  `cargo clippy --all-targets` has no warnings from the patches. One warning remains in untouched
  `src/midi/mtc.rs` (`manual_is_multiple_of`), present on stock 0.4.29 with this clippy.
- plugin-host with C: `cargo fmt --check` clean, 31 tests pass, `cargo clippy --all-targets` clean (needs libX11 to
  link the tests).

The audio evidence in the PR texts comes from the D04 spike ([SPIKE.md](../../spikes/maolan/SPIKE.md), findings F2, F4
and F6). The texts say which claims were measured and which were found by reading the code.

## Posting

The founder posts these from his own GitHub account (decided 1 Dec 2026). Contributions go in under the projects' own
BSD-2-Clause licence. Each text ends with a line saying an AI coding assistant helped prepare it; keep it.

Order: the six issues first, then the three pull requests. PR A says "I've opened a separate issue for that case":
post issue H before it and put H's link at the end of that sentence.

Issues: open "New issue" on the repo, paste the first heading as the title and the rest as the body.

Pull requests: upstream `main` was still the base above (`ccf60d7` and `19da775`) on 1 Dec 2026 at 05:25 UTC, so the
patches apply as they are and the checks above cover them. If `main` has moved, apply with `git apply --3way` and
rerun the checks on Linux (the engine's audio features don't build on Windows).

Easiest route: fork [maolan/engine](https://github.com/maolan/engine/fork) and
[maolan/plugin-host](https://github.com/maolan/plugin-host/fork) on github.com, and Claude pushes the three branches
to the forks. Each pull request is then "Compare & pull request" on the fork and a paste. Pushed on 1 Dec 2026, one
commit each on the upstream base:

| PR | Fork branch | Open the pull request |
|----|-------------|-----------------------|
| A | `ethanrxla/rxla-engine` `offline-bounce-random-access` | [compare](https://github.com/maolan/engine/compare/main...ethanrxla:rxla-engine:offline-bounce-random-access?expand=1) |
| B | `ethanrxla/rxla-engine` `jack-add-track` | [compare](https://github.com/maolan/engine/compare/main...ethanrxla:rxla-engine:jack-add-track?expand=1) |
| C | `ethanrxla/rxla-plugin-host` `linux-vst3` | [compare](https://github.com/maolan/plugin-host/compare/main...ethanrxla:rxla-plugin-host:linux-vst3?expand=1) |

By hand, from a Linux shell (the VM works), after forking:

```sh
git clone https://github.com/<your-account>/engine maolan-engine
cd maolan-engine
git checkout -b offline-bounce-random-access
git apply --3way ../XYN.OS/spikes/maolan/patches/maolan-engine-0.4.29-offline-random-access.patch
git commit -am "Offline bounce: read seekable clips at random access"
git push -u origin offline-bounce-random-access
```

Then open the pull request from the link `git push` prints and paste the PR text. B is the same from a fresh branch off
`main` with `maolan-engine-0.4.29-jack-add-track.patch`, and C the same on a fork of `plugin-host` with
`maolan-plugin-host-0.1.3-linux-vst3.patch`.
