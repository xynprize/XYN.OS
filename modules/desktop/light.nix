{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.xyn.desktop;
  command = "${lib.getExe config.programs.sway.package} --config /etc/sway/xyn";
in
{
  config = lib.mkIf (cfg.enable && cfg.session == "light") {
    services.greetd = {
      enable = true;
      useTextGreeter = true;
      settings = {
        initial_session = lib.mkIf cfg.autoLogin {
          inherit (config.xyn.base) user;
          inherit command;
        };
        # After logout, and on hosts without automatic login, ask for credentials.
        default_session.command = "${pkgs.greetd}/bin/agreety --cmd '${command}'";
      };
    };

    programs.sway = {
      enable = true;
      xwayland.enable = true;
      # The NixOS module also supplies the GTK file chooser and wlroots portals.
      extraPackages = with pkgs; [
        foot
        wl-clipboard
      ];
    };

    environment.etc."sway/xyn".text = ''
      # Import the display environment and bind graphical-session.target to Sway.
      # The same xyn-shell.service starts in both sessions.
      include /etc/sway/config.d/nixos.conf
      default_border none
      default_floating_border normal
      floating_modifier Mod4
      focus_follows_mouse no
      for_window [window_type="dialog"] floating enable
      for_window [window_type="utility"] floating enable
      bindsym Mod4+Return exec foot
      bindsym Mod4+Tab focus next
      bindsym Mod4+Shift+space floating toggle
      bindsym Mod4+f fullscreen toggle
      bindsym Mod4+Shift+q kill
      bindsym Mod4+Shift+e exit
    '';
  };
}
