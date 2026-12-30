# Live ISO. Build: `nix build .#nixosConfigurations.xyn-iso.config.system.build.isoImage`
# Live-only until T20. The Calamares profile autostarts a stock NixOS installer.
{
  lib,
  modulesPath,
  pkgs,
  ...
}:
let
  art = pkgs.callPackage ../../design/boot/art.nix { };
in
{
  imports = [ (modulesPath + "/installer/cd-dvd/installation-cd-graphical-base.nix") ];

  networking.hostName = "xyn-live";

  image.baseName = lib.mkForce "xynos-live";

  isoImage = {
    volumeID = "XYNOS_LIVE";
    appendToMenuLabel = " Live";
    splashImage = "${art}/live.png";
    efiSplashImage = "${art}/live.png";
    # The live EFI menu only loads fonts inside the theme directory.
    grubTheme = pkgs.runCommand "xyn-live-grub" { } ''
      mkdir -p "$out"
      cp ${art}/grub/* ${pkgs.grub2_efi}/share/grub/unicode.pf2 "$out/"
    '';
    syslinuxTheme = ''
      MENU TITLE XynOS Live
      MENU RESOLUTION 800 600
      MENU CLEAR
      MENU ROWS 6
      MENU COLOR SCREEN 37;40 #ffc6d1dc #00000000 none
      MENU COLOR TITLE 1;37;40 #ffff9e3d #00000000 none
      MENU COLOR UNSEL 37;40 #ffc6d1dc #00000000 none
      MENU COLOR SEL 7;37;40 #ff11171d #ffff9e3d none
    '';
  };

  # Use our normal SDDM and Plasma themes with the installation medium's user.
  services.displayManager.autoLogin = {
    enable = true;
    user = "nixos";
  };
  services.getty.helpLine = lib.mkForce ''
    XynOS Live. Changes are temporary. SSH is disabled.
    The local nixos and root accounts have empty passwords.
  '';
  services.desktopManager.plasma6.enableQt5Integration = false;
  environment.plasma6.excludePackages = [ pkgs.kdePackages.plasma-workspace-wallpapers ];
  programs.kde-pim.enable = false;
  users.mutableUsers = lib.mkForce true;
  services.openssh.enable = lib.mkForce false;
}
