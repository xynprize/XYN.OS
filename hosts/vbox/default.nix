# VirtualBox appliance. Build: `nix build .#nixosConfigurations.xyn-vbox.config.system.build.virtualBoxOVA`
{ lib, modulesPath, ... }:
{
  imports = [
    (modulesPath + "/virtualisation/virtualbox-image.nix")
    ../test-guest-keys.nix
  ];

  networking.hostName = "xyn-vbox";

  image.baseName = lib.mkForce "xynos";

  # docs/08-development.md sizing for a 32 GB host: 6 vCPU, 8 GB RAM. Upstream defaults already set
  # ICH AC97 audio, audio out, USB/EHCI, VMSVGA and NAT; we add audio in for recording tests.
  virtualbox = {
    vmName = "XynOS";
    vmDerivationName = "xynos-vbox";
    memorySize = 8192;
    params = {
      cpus = 6;
      audioin = "on";
      vram = 128;
    };
  };

  xyn.desktop.autoLogin = true;
  # `VBoxManage guestcontrol` logs in through the `vbox` PAM service; without it NixOS falls back
  # to `other`, which denies everything, so the host could not run commands in the guest.
  security.pam.services.vbox = { };
  # Test guest: run `xynd` with the Maolan engine, so `xyn` and `xyn-tui` edit a project you hear.
  xyn.apps.engineService = true;
  xyn.apps.score = lib.mkDefault true;
  # Disposable guest: let `passwd` changes survive reboot and activation (base default is immutable).
  users.mutableUsers = true;
  # Test guest only; SSH stays key-only. Change after first boot with `passwd`.
  users.users.developer = {
    initialPassword = "xyn";
    # Read VirtualBox shared folders (/media/sf_*) for test audio copied from the host.
    extraGroups = [ "vboxsf" ];
  };
}
