# XynOS — technical specification & implementation programme

**Revision:** 0.3 / 28 November 2026 — Rust-first, music-only scope  
**Target:** v1.0, 30 April 2027 (conditional release gate)  
**Status:** proposed engineering baseline, not an implemented OS.  
**Product:** XynOS — the computer is the studio.

XynOS is an open-source digital audio operating system (DAOS) built from NixOS modules. Its DAW is the desktop experience, not a separate branded product or app the user must launch. It is designed first for the founder's desktop: develop, compile, listen to, measure and use RXLA plugins without pirated software or additional commercial DAW purchases. It should grow into a fast beatmaking, recording, mixing and performance environment with an integrated musical programming language. **V1 has exactly one operating mode: Music.** Compose, Arrange, Mixer, Session, Patch, Recall, Lab and Terminal are views of that environment, not OS modes. Ordinary files, settings and application access support the studio; there is no separate desktop, developer, gaming, hobby, creative or AI mode.

## Development quick start

Status: the Nix foundation (D01–D03) is in progress; there is no DAW yet. See [docs/status.md](docs/status.md).

```
nix develop          # dev shell (any Linux with Nix, including WSL2); pinned Rust toolchain
scripts/check        # evaluate, Nix lint, cargo fmt/clippy/test, generated audio fixtures
scripts/test-vm      # headless VM: PipeWire plays and captures audio, pw-jack sees the graph (needs KVM)
scripts/build-vm --run   # QEMU desktop VM (login developer / xyn)
scripts/build-vbox   # VirtualBox .ova for Windows
scripts/build-iso    # live ISO (its installer writes stock NixOS, so don't install from it yet)
```

Windows: build in WSL2, test in VirtualBox, per the [runbook](docs/runbooks/windows-wsl-virtualbox.md).
How to contribute: [CONTRIBUTING.md](CONTRIBUTING.md).

## Start here

| File | Purpose |
|---|---|
| [AGENTS.md](AGENTS.md) | Mandatory development rules and handoff workflow |
| [CLAUDE.md](CLAUDE.md) | Claude-specific entry point to the shared rules |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Dev environment, layout, PR checklist |
| [Status](docs/status.md) | What is actually built and tested |
| [ADRs 016+](docs/adr/README.md) | Decisions after the spec register |
| [01 Product & scope](docs/01-product.md) | Vision, requirements, release scope, non-goals |
| [02 Architecture & decisions](docs/02-architecture.md) | System boundaries, engine decision, reuse/fork strategy |
| [03 DAW experience](docs/03-daw.md) | Track model, Compose, Arrange, Session, Mixer, Patch and UI |
| [04 XynScript](docs/04-xynscript.md) | Language, syntax, semantics, data structures and implementation |
| [xyn-score](docs/xyn-score.md) | Write songs and patterns and export Standard MIDI Files |
| [05 Audio engine & services](docs/05-audio.md) | Real-time safety, routing, Recall, Trace, latency and audio performance presets |
| [06 Plugin lab & RXLA](docs/06-plugin-lab.md) | Native editors, test builds, compatibility, measurements |
| [07 Project runtime](docs/07-runtime.md) | Project storage, version pinning, migration, recovery |
| [08 Development & infrastructure](docs/08-development.md) | Windows/WSL2/VMware, Git, Nix, CI, native testing |
| [09 Security & licensing](docs/09-security-licensing.md) | Trust boundaries, privacy, copyleft and upstream contributions |
| [10 Verification & release](docs/10-verification.md) | Acceptance tests, benchmarks, release checklist |
| [11 References & upstream catalogue](docs/11-references.md) | Repositories, official docs, design references and verification status |
| [12 Roadmap & dependency plan](docs/12-roadmap.md) | Schedule, agent ownership, critical path, risk and scope fallback |
| [13 Rust engineering & TUI](docs/13-rust-tui.md) | Cargo workspace, safety, terminal interaction and toolkit evaluation |
| [Design system](docs/design/README.md) | Visual principles, tokens, components, shell layout and the asset pipeline (proposed) |
| [Contracts](contracts/control-api.md) | Proposed stable API contract / command semantics |
| [Example scripts](examples/beat.xyn) | Illustrative language samples; not executable yet |
| [December](phases/01-december.md) | Foundation and engine selection |
| [January](phases/02-january.md) | Beatmaking and language |
| [February](phases/03-february.md) | Recording, mixing, routing |
| [March](phases/04-march.md) | Integrated OS and beta |
| [April](phases/05-april.md) | Stabilization and release |

## Decisions at a glance

- **Confirmed direction:** Rust-first Xyn-owned code, NixOS base, upstream-first, open source, music-only desktop, DAW is the OS, no physical hardware product, no requirement to buy another DAW, Windows + WSL2 development with a separate regular VM.
- **Preferred integration:** Musnix (import), PipeWire + WirePlumber (reuse), KDE Plasma (initial desktop foundation), Nix flakes (pin dependencies), one primary audio engine (select by Dec 15).
- **Candidate, not approved:** Maolan Engine first; SoundCraft and its derivative Transit as the second candidate family; Tracktion Engine as a C++ fallback; Sushi as an architectural reference and contingency. One engine only, evidence gate Dec 15.
- **Release discipline:** April date is a goal, not a forecast or permission to ship unsafe audio/storage code. If essential gates fail, label the release preview/beta or delay v1.0.

## Reading conventions

**MUST** = baseline requirement; **SHOULD** = target unless documented trade-off; **MAY** = optional. P0 = release-critical; P1 = target for April but may be cut; P2 = post-v1. All proposed APIs, schemas, commands using `xyn`, and UI wireframes are design contracts, not existing working software. Public links are collected in the reference catalogue with verification notes. Exact revisions and license compliance are to be locked during Phase 1; no third-party code is bundled here.

Rust is the default for new Xyn-owned code, not a requirement to rewrite Linux, Nix, PipeWire, KDE or existing RXLA plugins. Any C/C++ bridge must be justified by an ADR. XynShell includes an optional keyboard-first terminal UI (TUI) with the same control API as the graphical music workspace. See the new Rust/TUI specification. Revision 0.3 supersedes earlier engine and toolkit preferences.

## Licence

Xyn-owned code is licensed [AGPL-3.0-or-later](LICENSE) ([ADR 018](docs/adr/018-license.md)). Third-party
components keep their own licences. XynOS is built on NixOS; [CREDITS.md](CREDITS.md) credits the
projects it uses and says where the full generated lists live.
