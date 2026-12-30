# Status

Only results someone actually ran. Pending means not observed yet.

Spec: rev 0.3 (Rust-first, music-only). Branch `main`. Plain-language overview and what's left: [os-roadmap.md](os-roadmap.md).

## December D01–D03

| Item | State | Evidence |
|---|---|---|
| Flake skeleton, hosts vm / vbox / iso / desktop | Done (cloud) | `nix flake check --no-build`: all checks passed, 28 Nov 2026 |
| Pinned nixpkgs + musnix | Done, on 26.11 beta | `flake.lock`; re-lock when 26.11 final ships (ADR 016) |
| Rust workspace + pinned toolchain | Done (cloud) | rustc 1.99.1 = `rust-toolchain.toml`; `cargo fmt --check`, `clippy -D warnings`, `cargo test --locked` (10 tests) pass in Nix sandbox |
| `xyn-vm` full system (Plasma 6, PipeWire, musnix) | Builds (cloud) | `nix build .#nixosConfigurations.xyn-vm.config.system.build.toplevel` and `.system.build.vm` succeed |
| Audio stack in a booted guest (D02) | Pass (cloud, QEMU TCG) | `audio-smoke` test, 263 s: no PulseAudio, rtkit up, 48 kHz / 128 configured, `wpctl status` and `pw-dump` work, 1 kHz sine played and captured (RMS 0.058), `pw-jack jack_lsp` lists the graph |
| Generated audio fixtures (D03) | Done (cloud) | `nix build .#fixtures --rebuild`: byte-identical |
| Nix lint (nixfmt, statix, deadnix, shellcheck) | Pass (cloud) | `checks.lint` |
| CI workflow | Runs on GitHub for every PR (`scripts/check`) | Actions runs, Nov 2026; VM test job is manual |
| VirtualBox appliance boot on Windows (T01) | Partial: boots to Plasma; SSH and logs pending | founder's screenshot of `XynOS [Running]` at the Plasma desktop, 29 Nov 2026 |
| ISO build | Live only until T20. Booted to Plasma in diskless QEMU via BIOS. EFI menu verified | [Boot evidence](runbooks/boot-evidence/README.md) |
| Native desktop host | Not deployable | placeholder hardware config; needs `nixos-generate-config` on the machine plus approval |
| Audible check, real interface, latency | Pending | VM audio is functional only; latency numbers need native hardware (T07/T10) |

## Known behaviour

- Inside any VM PipeWire raises `min-quantum` to 1024 (upstream `cpu.vm.name` rule), so a guest runs at
  about 21 ms buffers regardless of the configured 128. Expected; native hardware uses 128.
- The cloud runner has no KVM, so `nix build .#checks.x86_64-linux.audio-smoke` refuses to run there;
  the result above came from running the test driver directly under TCG.
