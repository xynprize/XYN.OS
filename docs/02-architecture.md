# 02 — Architecture and design decisions

## Logical architecture

```mermaid
flowchart TD
  UI[Rust XynShell / graphical DAW views] --> API[Rust Xyn Control API]
  CLI[Rust XynScript / CLI / TUI] --> API
  MIDI[MIDI mappings / authorized script clients] --> API
  API --> MODEL[Rust project service / undo / scheduler]
  MODEL --> ADAPTER[Rust primary engine adapter]
  ADAPTER --> RT[Selected engine / plugin host]
  RT <--> PW[PipeWire / JACK compatibility / ALSA]
  RECALL[XynRecall] <-->|opt-in taps| PW
  TRACE[XynTrace / Patch] <-->|graph and policy| PW
  LAB[Plugin Lab / isolated scanner] --> API
  MODEL --> STORE[Project files / SQLite index / assets]
  RUNTIME[XynRuntime / pinned Nix closures] --> MODEL
  PW --> HW[Desktop audio hardware]
  OS[NixOS / Musnix / systemd / KDE Wayland] -. configures .-> PW
  OS -. starts .-> API
```

One persistent per-user service owns authoritative project state, commands, engine lifecycle and transport. GUI is a session client, not the owner of recording. For v1 one active project engine per user; the system mixer is PipeWire, not another competing DAW transport. Recall and graph observation can run without an open song. UI attaches to engine-owned plugin editor windows where required. A plugin UI may demand the engine process's GUI message loop, therefore headless and native editor compatibility must be demonstrated, not assumed. Do not move audio processing into the desktop compositor.

## Decisions (ADR register)

| ADR | Status | Decision / rationale |
|---|---|---|
| 001 | Accepted direction | NixOS modules/flakes; do not fork nixpkgs wholesale. Upstream security fixes and reproducible build/rollback. |
| 002 | Accepted direction | Import Musnix for realtime configuration; not a DAW engine. Verify compatibility with pinned NixOS release. |
| 003 | Accepted direction | PipeWire + WirePlumber; ALSA devices and JACK compatibility. Avoid independent daemons competing for same hardware. |
| 004 | Proposed | [Maolan 0.4.29](adr/004-audio-engine.md), pinned, patched upstream-first; engine in the daemon process for 0.1, own process in 0.3. Tracktion fallback; Sushi reference/contingency. Founder accepts by Dec 15; evidence gates below. |
| 005 | Accepted direction | Rust-first Xyn-owned core, adapters, shell, TUI, language and services. Evaluate Iced/egui for GUI; Ratatui/Crossterm for TUI. C/C++ compatibility bridges require ADR and safe boundaries. |
| 006 | Accepted direction | DAW is OS experience, not separate product. KDE/Wayland foundation with integrated Music shell; ordinary supporting app windows available without a separate desktop mode. Custom compositor deferred. |
| 007 | Proposed | Local versioned control protocol (Unix socket, framed JSON-RPC or protobuf); gRPC only if Sushi selected; no direct remote engine port on LAN. |
| 008 | Proposed | Canonical logical model with stable UUIDs and independent file format; backend maps IDs to engine IDs. Engine may own derived runtime state; never two authoritative project models. |
| 009 | Accepted direction | Project version pins via Nix, separate mutable project/assets and backup; no automatic project code execution. |
| 010 | Accepted direction | Open source, upstream-first; no embedded products, no mandatory proprietary DAW/paid dependency. Copyleft review before distributing. |
| 011 | Accepted direction | Windows 11 + WSL2 agents + VMware guest; QEMU optional CI, native SSD for real timing. |
| 012 | Proposed | Use CPU-first DSP, GPU for UI and justified local offline audio processing only; no AI or distributed compute integration in v1. |
| 013 | Proposed | VST3 mandatory; LV2/CLAP capability gated; no AAX/AU on Linux. |
| 014 | Proposed | P0 functionality gate dominates date; April 30 candidate, preview if not ready. |
| 015 | Accepted direction | One Music operating environment. Musical views share transport/project state; optional audio performance presets change audio settings only. No alternate OS modes or mode manager in v1. |

## Engine selection — Rust-first (supersedes the earlier two-engine shortlist)

### Maolan (preferred spike)
[Engine](https://github.com/maolan/engine) · [DAW](https://github.com/maolan/maolan) · [documentation](https://doc.maolan.rs/) · [crate](https://docs.rs/crate/maolan-engine/latest). Upstream describes a modular Rust engine with audio/MIDI tracks, recording/export, routing, automation and isolated CLAP/VST3/LV2 processes on Unix. Investigate reusing existing GUI/editor host and command-line components. Native Linux editors, X11/XWayland focus and resizing, shared-memory worker deadlines, transport, delay compensation and state cloning must be demonstrated. Do not infer production maturity from the README. Audit exact BSD license and all dependencies at the selected revision.

### SoundCraft / Transit (second candidate family)
[SoundCraft](https://github.com/storytold/soundcraft) · [roadmap](https://github.com/storytold/soundcraft/blob/main/ROADMAP.md) · [Transit](https://github.com/transit-audio/transit). Both are Rust DAWs; Transit identifies itself as a fork of SoundCraft with a diverging engine and inherited plugin hosts. Record shared lineage; do not count their shared code or tests as independent proof. First audit both crate layouts and Linux backend/editor support; run one full spike on the stronger candidate, and only a differential spike on the other when it can resolve a material gap. Verify recording, automation, MIDI, transport, compensation, rendering, native editor lifecycle and headless extraction. Roadmap items are not implemented capabilities. Transit explicitly calls itself alpha. Verify license at pin; assess SoundCraft clean-room provenance and avoid importing proprietary assets or reverse-engineered code of uncertain rights.

### Tracktion Engine (C++ fallback)
[Tracktion](https://github.com/Tracktion/tracktion_engine), [JUCE](https://github.com/juce-framework/JUCE). Established sequenced document/clip/recording/automation and native hosting framework. Keep a bounded fallback spike. If Rust candidates fail hard gates, a narrow C ABI or separate C++ service may wrap Tracktion; Rust still owns Xyn API, UI, project orchestration and services. Tracktion GPLv3+ / commercial and JUCE pinned terms require review. No rewriting mature functionality solely for language purity.

### Sushi / Firewheel and other building blocks
[Elk Sushi](https://github.com/elk-audio/sushi) is a C++ API-oriented headless host with gRPC/OSC/JACK; upstream native plugin GUI gap and missing full DAW timeline make it a reference/contingency, not default. Preserve Elk links and upstream contribution opportunities. [Firewheel](https://github.com/BillyDM/firewheel) is a Rust audio graph building block, not a complete DAW; [CPAL](https://github.com/RustAudio/cpal) and [FunDSP](https://github.com/SamiPerttu/fundsp) may fill scoped gaps. Do not introduce a second engine or build a full engine from scratch for April. See [catalogue](11-references.md).

### Comparison plan (Dec 7–15)
Same locked fixture plugins, WAV/MIDI, guest, rate, block and expected outputs. Hard gates: reproducible pinned Linux build; audio/MIDI playback and render; real native VST3 editor and parameter change; state roundtrip; input capture; restart/reconnect proof; viable license path. Record partial/blocked/failed separately, with log, screenshot, render and source commit. Evaluate sidechain, plugin delay compensation, automation/timeline, plugin crash isolation and deadline behavior; a gap must have a credible bounded implementation/test estimate before acceptance. Score only gate-passing engines 0–5, normalized weighted total: plugin/editor lab 25%, recording/timeline/automation 25%, persistent API 15%, RT reliability/diagnostics 15%, maintenance/delivery effort 10%, Rust integration and safety 5%, licensing fit 5%. No unmeasured scores. VM results are functional only. Prefer Rust when gates and practical workload are comparable; do not select an unusable Rust engine just for Rust. Architect records ADR 004 and obtains owner approval by Dec 15; otherwise select fallback if qualified, or release preview/replan if no candidate qualifies. Use one primary engine; any second requires explicit independent use case, timing budget, license and ADR. Keep shared API and project state independent of backend.

## Processes, data and ownership

| Process/module | Responsibility | Boundary |
|---|---|---|
| xyn-session | Model, transport commands, persistence, event journal | per-user, one writer |
| xyn-engine | Adapter, RT graph, audio I/O, plugin host | control thread + RT threads; can be same process initially if ADR explains crash boundary |
| xyn-shell | Compose/Arrange/Session/Mixer/Patch/Lab/Recall/Terminal, supporting app windows | attach/reconnect via API |
| xyn-script | REPL, parser, type/units, command translation | no RT execution |
| xyn-recall | bounded capture buffers and export workers | explicit authorized sources |
| xyn-trace | PipeWire registry observation and diagnostic graph | read-only default; changes validated |
| xyn-plugin-scan | disposable scanner, manifest and quarantine | separate process, timeout, restricted FS |
| xyn-lab | build registry, test runner and metrics | isolated test project; no production hot replace |
| xyn-runtime | immutable environment resolver and GC roots | user approval for code/install |

## Repository layout (target)

```
flake.nix / flake.lock / Cargo.toml / Cargo.lock / rust-toolchain.toml / AGENTS.md / CLAUDE.md
hosts/{vm,desktop,iso}/
modules/{audio,desktop,services,security}/
packages/{engine,shell,script,recall,trace,lab}/
engine/{adapters,rt,tests}/
core/{model,commands,storage}/
shell/{compose,arrange,session,mixer,patch,terminal,tui}/
xynscript/{lexer,parser,units,runtime,repl}/
services/{recall,trace,runtime,lab}/
contracts/  docs/  phases/  examples/
upstream/{patches,licenses}/  scripts/  tests/  benchmarks/
```

Avoid nested forks as unpinned checkout. Use Nix inputs/fixed source hashes, local overlays and small patch sets; separate fork repo only if meaningful modifications cannot be upstreamed immediately. API contract before parallel GUI/language work; schema changes require tests and migration.
