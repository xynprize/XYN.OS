{
  config,
  lib,
  pkgs,
  ...
}:
let
  art = pkgs.callPackage ../../design/boot/art.nix { };
  recovery = pkgs.writeText "xyn-recovery" ''

    XynOS recovery

    Startup stopped. Note any errors above before restarting.
    If a disk check failed, boot recovery media. Back up your projects
    before repair. Check the filesystem only while it is unmounted.

    For a failed update, restart and select an earlier configuration.
    Press Ctrl+Alt+Del once to restart. ${
      if config.boot.loader.grub.enable then
        "Tap Esc for the boot menu."
      else
        "Hold Space for the boot menu."
    }
  '';
  # Keep the upstream emergency target and console ownership. A locked root
  # account cannot use sulogin. Show guidance without starting a shell.
  guidance = {
    description = "XynOS recovery";
    serviceConfig = {
      ExecStart = [
        ""
        "${pkgs.coreutils}/bin/cat ${recovery}"
      ];
      Type = "oneshot";
      RemainAfterExit = true;
      StandardOutput = "tty";
      ExecStartPre = lib.mkIf config.boot.plymouth.enable (
        lib.mkForce [
          ""
          "-${config.boot.plymouth.package}/bin/plymouth quit --wait"
        ]
      );
    };
  };
in
{
  # The pinned module also generates ID_LIKE=nixos, initrd-release, LSB
  # metadata and the loader's default and historical generation titles.
  system.nixos = {
    distroName = "XynOS";
    distroId = "xynos";
    vendorName = "XynOS";
    vendorId = "xynos";
    extraOSReleaseArgs.LOGO = "xynos";
  };
  environment.systemPackages = [ art ];
  services.getty.greetingLine = ''XynOS  /  \n  /  \l'';
  services.getty.helpLine = lib.mkOverride 90 "";

  boot.loader = {
    # systemd-boot accepts a held key even with timeout zero.
    timeout = lib.mkDefault (if config.boot.loader.grub.enable then 3 else 0);
    grub = {
      timeoutStyle = "hidden";
      splashImage = null;
      theme = "${art}/grub";
    };
  };
  boot.plymouth.logo = "${art}/logo.png";

  boot.initrd.systemd = lib.mkIf (config.boot.initrd.systemd.emergencyAccess == false) {
    storePaths = [ recovery ];
    services.emergency = guidance;
  };
  # Install media have no previous generations and provide their own recovery environment.
  systemd.services.emergency = lib.mkIf (
    config.systemd.enableEmergencyMode && config.system.nixos.variant_id != "installer"
  ) guidance;
}
