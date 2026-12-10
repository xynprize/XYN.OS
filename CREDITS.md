# Credits

XynOS is free and open source. It stands on a lot of other people's open-source work, and this file
says whose. Every image ships a copy of it, with the generated lists below, in `/etc/xynos/credits/`.

## Built on NixOS

XynOS is built with the [Nix](https://nixos.org) package manager from [NixOS](https://nixos.org)
modules and the [Nixpkgs](https://github.com/NixOS/nixpkgs) package collection. Almost everything
below the XynOS studio itself, from the boot loader to the kernel, the audio stack and the desktop,
comes from NixOS and Nixpkgs, maintained by thousands of contributors.

XynOS is an independent project. It is not made, affiliated with or endorsed by the NixOS
Foundation or the NixOS project. NixOS is a registered trademark of the NixOS Foundation. XynOS uses
the name only to say what it is built on, does not use the NixOS logo, and will follow the
Foundation's trademark policy once it is published.

## Licences

- **XynOS's own code** (the Rust crates in `crates/`, the Nix modules, scripts and docs in this
  repository) is licensed [AGPL-3.0-or-later](LICENSE).
- **Everything else keeps its own licence.** A XynOS image is a collection of separately licensed
  programs, not one program under one licence. The lists below say which licence each part uses.

## Projects XynOS uses directly

| Project | What XynOS uses it for | Licence |
|---|---|---|
| [Nix](https://nixos.org) | builds and updates the whole system | LGPL-2.1-or-later |
| [Nixpkgs / NixOS](https://github.com/NixOS/nixpkgs) | modules and packages for the base system | MIT (the Nix code); each package keeps its own |
| [musnix](https://github.com/musnix/musnix) | realtime audio settings | BSD-3-Clause |
| [Linux](https://kernel.org) | kernel | GPL-2.0-only |
| [PipeWire](https://pipewire.org) | audio and MIDI graph, JACK and Pulse compatibility | MIT |
| [WirePlumber](https://pipewire.org) | PipeWire session manager | MIT |
| [ALSA utilities](https://www.alsa-project.org) | sound card tools | GPL-2.0-or-later |
| [JACK example tools](https://jackaudio.org) | latency measurement | GPL-2.0-or-later |
| [SoX](https://sox.sourceforge.net/) | audio test fixtures and diagnostics | GPL-2.0-or-later |
| [qpwgraph](https://gitlab.freedesktop.org/rncbc/qpwgraph), [Helvum](https://gitlab.freedesktop.org/pipewire/helvum), [pavucontrol](https://freedesktop.org/software/pulseaudio/pavucontrol/) | audio graph and level tools | GPL-2.0-or-later, GPL-3.0-only, GPL-2.0-or-later |
| [KDE Plasma](https://kde.org/plasma-desktop/) and [SDDM](https://github.com/sddm/sddm) | current desktop and login screen (being replaced by the XynOS interface) | GPL, LGPL, BSD and MIT parts |
| [Rust](https://www.rust-lang.org) crates | libraries compiled into the XynOS studio, such as [Symphonia](https://github.com/pdeljanov/Symphonia) for audio decoding | see `THIRD-PARTY-RUST.md` |

Research spikes in `spikes/` (for example the Maolan engine spike)
are not part of the image. If one is adopted, it is added here and to the generated lists.

## Full lists

These are generated from the pinned sources, so they stay current without hand editing:

| File (in the image under `/etc/xynos/credits/`) | Covers | Made by |
|---|---|---|
| `THIRD-PARTY-RUST.md` | every third-party Rust crate in the XynOS binaries, with its licence text | `nix build .#third-party-notices` |
| `system-packages.json` | every package installed system-wide, with version, licences and homepage | the `xyn.credits` NixOS module |
| `LICENSE` | XynOS's own licence | this repository |

For a complete software bill of materials of an image (every library in the runtime closure, in
SPDX and CycloneDX), run `scripts/sbom` (see `licensing/README.md`).

## Source code

All of XynOS is built from source pinned in `flake.lock` and `Cargo.lock`, so anyone can rebuild
the same system from this repository. Thank you to everyone whose work this is.
