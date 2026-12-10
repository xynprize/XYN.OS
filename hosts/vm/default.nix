# Generic x86_64 test guest (VirtualBox, VMware or QEMU). Disposable: the Git repo is authoritative.
{ lib, modulesPath, ... }:
{
  imports = [
    (modulesPath + "/profiles/qemu-guest.nix")
    ../test-guest-keys.nix
  ];

  networking.hostName = "xyn-vm";

  boot.loader.systemd-boot.enable = true;
  boot.loader.efi.canTouchEfiVariables = false;

  # Matches the label the installer runbook creates on the guest disk.
  fileSystems."/" = {
    device = "/dev/disk/by-label/nixos";
    fsType = "ext4";
  };
  fileSystems."/boot" = {
    device = "/dev/disk/by-label/boot";
    fsType = "vfat";
    options = [ "umask=0077" ];
  };

  virtualisation.virtualbox.guest.enable = lib.mkDefault true;
  virtualisation.vmware.guest.enable = lib.mkDefault true;

  xyn.desktop.autoLogin = true;
  # Test guest: run `xynd` with the Maolan engine, so `xyn` and `xyn-tui` edit a project you hear.
  xyn.apps.engineService = true;
  # Disposable guest: let `passwd` changes survive reboot and activation (base default is immutable).
  users.mutableUsers = true;

  # Test guests only: a known console password so the VM is usable before SSH keys are added.
  # SSH stays key-only (modules/security). Change it after first boot with `passwd`.
  users.users.developer.initialPassword = "xyn";

  # `nix build .#nixosConfigurations.xyn-vm.config.system.build.vm` (QEMU runner) settings.
  virtualisation.vmVariant = {
    virtualisation = {
      memorySize = 4096;
      cores = 4;
      diskSize = 8192;
      # The runner is a shell script, so these expand at run time. Silent and output-only unless
      # set: scripts/build-vm --run points XYN_VM_AUDIODEV at the host's PulseAudio server (WSLg or
      # pipewire-pulse), and XYN_VM_MIC=1 switches to the duplex codec so the guest can record.
      qemu.options = [
        "-audiodev \"\${XYN_VM_AUDIODEV:-none},id=snd0\""
        "-device intel-hda"
        "-device \${XYN_VM_HDA:-hda-output},audiodev=snd0"
      ];
    };
  };
}
