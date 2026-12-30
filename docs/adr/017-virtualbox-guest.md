# ADR 017 — VirtualBox as the Windows test hypervisor

**Status:** Proposed (28 Nov 2026). Amends ADR 011, which names VMware Workstation Pro as primary.

## Context

The founder asked for testing on the Windows PC through WSL and VirtualBox. ADR 011 and
[08 Development](../08-development.md) already list VirtualBox as the fallback hypervisor.

## Decision

- WSL2 (Ubuntu + Nix) stays the build host, as the spec says. It is not the test OS.
- VirtualBox is the regular test guest on Windows. The flake builds an appliance with
  `scripts/build-vbox` (`nixosConfigurations.xyn-vbox`, 6 vCPU, audio in/out enabled).
- Test a smaller Wayland session on VirtualBox. Keep Plasma as the shared default under ADR 006.
  Both sessions run the same Music shell and per-user audio service. Choose the session at
  image build time, with no switch in the running studio.
- The generic `xyn-vm` host also enables VMware guest tools, so moving to VMware later needs no
  module changes.
- QEMU (`xyn-vm` `system.build.vm` and the NixOS test driver) is used for automated tests in
  Linux/KVM environments.

## Consequences

- Cage's single-application model is awkward for independent editors and supporting tools.
  Labwc offers floating windows, but would need separate output configuration and additional
  test tooling. Sway has a packaged NixOS session target, Xwayland, GTK file chooser portal
  and IPC for scale, focus and window checks. Use it without a panel or background desktop.
  Keep the guest's greeter out of automatic login and require authentication after logout.
- A smaller guest budget is for running the studio. Build closures in WSL before deployment.

- VirtualBox's emulated audio (AC'97 / Intel HDA through the Windows host) adds its own latency and
  is only good for functional checks: sound plays, routing works, nothing crashes. Latency and
  xrun numbers come only from native hardware (T07/T10), never from a VM.
- VirtualBox 7 can conflict with Hyper-V/WSL2 on the same host and fall back to slower execution
  (the "turtle" icon). See the [Windows runbook](../runbooks/windows-wsl-virtualbox.md).
