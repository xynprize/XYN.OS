# 09 — Security, licensing, upstream and sustainability

## Open-source policy

XynOS open source, desktop-first, no mandatory purchase. No cracks, pirated samples, unauthorized SDKs, vendor activation bypass or telemetry by default. Do not present an entire NixOS distribution as one uniform license: each component retains its own license. Proposed Xyn-specific application code AGPL-3.0-or-later (subject to compatibility audit, exact upstream license and human approval); permissive option for independent Nix modules/tools if desired. Do not commit license headers until decision is approved. Maintain SPDX expressions, copyrights, NOTICE, SBOM, source and build instructions corresponding to shipped binaries, and upstream patch provenance. Verify bundled assets/fonts/sample licenses separately; trademark review for Xyn and upstream names before public release. Do not claim affiliation with Elk, NixOS or other projects.

| Component | Documented license / action |
|---|---|
| Nixpkgs | MIT repo; packages separate. Linux kernel GPL-2.0-only with relevant exceptions; check actual files. |
| Musnix | BSD-3-Clause; preserve notices. |
| Sushi | AGPLv3; Elk also offers commercial terms. Elk's licensing guidance says its copyleft position applies to hosted plugins; clarify directly before public proprietary RXLA distribution. |
| Tracktion Engine | GPLv3 or later / commercial; inspect submodules and JUCE revision. |
| JUCE | Current upstream dual AGPLv3/commercial; a commercial JUCE license may be required for distributed closed-source RXLA plugins. Read full pinned license and third-party terms; do not assume prior JUCE terms carry over. |
| PipeWire | MIT (inspect component notices); WirePlumber separate. |
| Rhai | MIT/Apache-2.0 per upstream. |
| VST3 SDK | Current upstream MIT; historical SDK versions differ. Verify selected revision and trademark usage. |
| CLAP / LV2 | SDK/license audit at pinned revision; CLAP MIT, LV2 components vary. |
| Ardour / LMMS | Copyleft; reference or fork with compliance, never wholesale combine without review. |
| REAPER, FL Studio, Pro Tools, Ableton, Studio One, Bitwig | Proprietary; workflow inspiration/independent tests only, no copying proprietary source/assets. |

### Credits and notices

How this is done in practice (see [`CREDITS.md`](../CREDITS.md) and [`licensing/README.md`](../licensing/README.md)):

- `CREDITS.md` credits Nix, NixOS, Nixpkgs and every upstream XynOS uses directly, and says each component keeps its own licence.
- Rust: `nix build .#third-party-notices` generates notices for every shipped crate with cargo-about. The `rust-notices` check fails on any licence not accepted in `licensing/about.toml`; review a new licence here before accepting it.
- Images: the `xyn.credits` module ships `CREDITS.md`, `LICENSE`, the Rust notices and a package licence list in `/etc/xynos/credits/` for the About XynOS view.
- SBOM: `scripts/sbom` writes SPDX/CycloneDX for a host's full runtime closure. Run it for each release and publish it with the image.
- NixOS name: NixOS is an EU-registered trademark of the NixOS Foundation (June 2026) and its usage policy is still being drafted. Until it is published, use the name only descriptively ("built on NixOS"), never in the product name or branding, never with the NixOS logo, and with the non-affiliation line from `CREDITS.md`. Re-check when the policy lands.
- Before distributing a public ISO or OVA: GPL and LGPL packages need their corresponding source available. Decide how (mirror the sources for the exact `flake.lock`, or a written offer) and record it here before the first public image.

Open source does not automatically solve license incompatibility. AGPL/GPL combined work compatibility depends on exact terms and architecture; process separation not automatic exemption. No definitive legal advice here. Before release review source offers/network obligations, transitive deps, plugin-host relationship and any commercial terms. Public distro should work with open test plugins, RXLA independently installed only if rights allow. Never bundle private RXLA repos/keys/licensed content without approval. If Sushi's policy conflicts with proprietary plans, seek written clarification, alternative engine or commercial license only if budget/owner approves. See [R09, R11–R14](11-references.md).

## Upstream-first policy

1. Package unmodified source and submit minimal repro with commit, platform and logs before fork.
2. Track patch queue in `upstream/patches/` with reason, upstream issue/PR, status, tests and license. Fork only for sustained divergence; preserve history and remotes; pin known-good revisions.
3. General fixes: Musnix settings/docs, Sushi desktop packaging, API consistency, graph diagnostics, editor support discussions, CLAP proposal, test and documentation. Avoid imposing Xyn-only features on upstream. Tracktion integration fixes where relevant. Engage Elk forum and JUCE/Tracktion community before major design changes; do not claim maintainers agreed.
4. Review upstream updates monthly; isolated update PR with reproducible tests. Critical security fixes prioritized; archive old versions for trusted offline project use, not globally pin vulnerable OS forever.

## Trust boundaries

Local session service accepts only current user by default; peer auth and permission checks, capability-scoped script/MIDI clients, no public gRPC/OSC. SSH guest keys dedicated, NAT/private networking, no agent host administrator access. Third-party plugin executes native code: quarantine scanner, timeout, restricted test process, validate artifacts and checksums; isolate runtime where feasible, documented overhead and limits. Untrusted `.xyn` projects, scripts and plugins are data until explicit trust, no auto-eval flake/code. Path traversal, symlinks, archive bomb, malformed project/IPC fuzzing, resource quotas. Script engine no shell/network arbitrary file unless future opt-in permission model; audio and secrets not logged. File permissions per user; project backups encrypted where appropriate.

Recall privacy: selected sources only, explicit indicator and off/clear; microphone/calls excluded by default; no automatic upload or disk persistence; consent for recording others and applicable copyright. AI assistant and remote inference integration are excluded from v1. No API keys in source or project archive. No always-on telemetry; opt-in sanitized diagnostics. Security hardening must not disable host mitigations for latency; document actual tradeoffs and preserve safe defaults.

## Cost policy

Target zero additional software license cost for core open-source dev/production. Existing Windows/hardware/agent subscription not assumed free; storage, electricity, CI, distribution, commercial plugin obligations may cost money. Use local builds and open fixtures; no paid service procurement without approval. No hardware product development.

Rust candidate licenses must be verified against exact locked commits: Maolan is reported BSD-2-Clause; SoundCraft/Transit report permissive MIT/Apache-2.0 terms, but confirm root, individual crates, inherited sources, SDKs and assets before importing. Ratatui, Crossterm, Iced, egui and other crates must enter the SBOM with SPDX/license evidence. Rust memory safety is not plugin process isolation or a legal boundary. Audit unsafe/FFI blocks, panic/unwind behavior, shared-memory validation and third-party plugin processes; cargo audit/deny or equivalent pinned tools augment, not replace, review. No final Xyn license selection until upstream dependency analysis.
