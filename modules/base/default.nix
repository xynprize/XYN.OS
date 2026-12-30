# Base system: Nix settings, locale and the unprivileged `developer` account (docs/08-development.md).
{ config, lib, ... }:
let
  cfg = config.xyn.base;
in
{
  imports = [
    ./boot.nix
    ./credits.nix
  ];

  options.xyn.base = {
    user = lib.mkOption {
      type = lib.types.str;
      default = "developer";
      description = "Primary unprivileged account. Owns the studio session and project data.";
    };
    authorizedKeys = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "SSH public keys allowed to log in as the primary user (deployment from WSL2).";
    };
  };

  config = {
    nix.settings = {
      experimental-features = [
        "nix-command"
        "flakes"
      ];
      # Signed substitutes only; never disable signature checks globally.
      require-sigs = true;
      trusted-users = [ "root" ];
    };
    # `nixos-rebuild --flake` fetches the musnix input over git (`git+https`), so every host
    # needs git to update itself from the repository.
    programs.git.enable = true;

    time.timeZone = lib.mkDefault "UTC";
    i18n.defaultLocale = lib.mkDefault "en_US.UTF-8";

    users.mutableUsers = lib.mkDefault false;
    users.users.${cfg.user} = {
      isNormalUser = true;
      description = "XynOS developer";
      # `audio` for ALSA/RT limits (musnix), `wheel` for approved activation only.
      extraGroups = [
        "audio"
        "wheel"
        "video"
      ];
      openssh.authorizedKeys.keys = cfg.authorizedKeys;
    };

    system.stateVersion = "26.11";
  };
}
