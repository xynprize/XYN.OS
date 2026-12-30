# Desktop foundation (ADR 006). The VirtualBox test guest can use a smaller Wayland session (ADR 017).
# There is one Music environment; this module does not add modes or a separate DAW launcher.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.xyn.desktop;
in
{
  options.xyn.desktop = {
    enable = lib.mkEnableOption "the Music desktop session" // {
      default = true;
    };
    session = lib.mkOption {
      type = lib.types.enum [
        "plasma"
        "light"
      ];
      default = "plasma";
      description = "Wayland session for the Music shell. Light uses Sway and greetd.";
    };
    autoLogin = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Log the primary user straight into the studio session (test guests only).";
    };
  };

  imports = [ ./light.nix ];

  config = lib.mkIf cfg.enable {
    services = lib.mkIf (cfg.session == "plasma") {
      displayManager.sddm = {
        enable = true;
        wayland.enable = true;
      };
      desktopManager.plasma6.enable = true;

      displayManager.autoLogin = lib.mkIf cfg.autoLogin {
        enable = true;
        inherit (config.xyn.base) user;
      };
    };

    # Supporting tools that serve music work (graph view, levels, diagnostics). No general-purpose bundles.
    environment.systemPackages = with pkgs; [
      qpwgraph
      pavucontrol
      helvum
    ];
  };
}
