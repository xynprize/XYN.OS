# The XynOS look in the OS (docs/design/13-os-look.md): the boot splash (Plymouth), the login screen (SDDM), Plasma's
# colours, wallpaper and splash, and the DAOS's own window (`xyn-shell`) in every desktop session.
# The pictures come from the finished boot clip (design/os); the window is the Iced shell (shell/).
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.xyn.look;
  plasma = config.xyn.desktop.session == "plasma";
  look = pkgs.callPackage ../../design/os { };
  shell = pkgs.callPackage ../../shell { };
  inherit (pkgs.kdePackages) plasma-workspace;
  wallpaper = "/run/current-system/sw/share/wallpapers/XynOS/contents/images/1920x1080.jpg";
in
{
  options.xyn.look = {
    enable =
      lib.mkEnableOption "the XynOS look (boot splash, login screen, Plasma colours and splash)"
      // {
        default = true;
      };
    bootSplash = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Play the boot clip's print, rise and swinging hand with Plymouth while the machine boots, and keep the
        kernel's and systemd's messages off the screen (they stay in the journal).
      '';
    };
    applyToUsers = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        At each user's next Plasma login after the look changes, apply it (colours, icons, splash, wallpaper) even
        if they already have settings of their own. Once per version of the look: a user's later changes stay
        until the look changes again. New users get the look from the system defaults either way.
      '';
    };
    shell = lib.mkOption {
      type = lib.types.bool;
      default = config.xyn.apps.engineService || config.xyn.apps.previewService;
      defaultText = lib.literalExpression "config.xyn.apps.engineService || config.xyn.apps.previewService";
      description = ''
        Open the XynOS shell window in each desktop session, on the socket of the control service this host
        runs. Closing the window ends it until the next login; it is reopened only if it fails.
      '';
    };
  };

  config = lib.mkIf (cfg.enable && config.xyn.desktop.enable) (
    lib.mkMerge [
      {
        environment.systemPackages = [ look ] ++ lib.optional cfg.shell shell;
      }

      (lib.mkIf plasma {
        services.displayManager.sddm.theme = "xyn";

        # System defaults, which KDE reads when a user has no setting of their own: the Xyn Dark colours
        # themselves (an application reads the colours, not the scheme's name), and the look-and-feel package,
        # whose defaults name the wallpaper and the splash.
        environment.etc."xdg/kdeglobals".text = ''
          ${builtins.readFile ../../design/kde/XynDark.colors}
          [KDE]
          LookAndFeelPackage=org.xynos.desktop
          widgetStyle=Breeze

          [Icons]
          Theme=breeze-dark
        '';
        environment.etc."xdg/ksplashrc".text = ''
          [KSplash]
          Engine=KSplashQML
          Theme=org.xynos.desktop
        '';
      })

      (lib.mkIf cfg.bootSplash {
        boot.plymouth = {
          enable = true;
          theme = "xyn";
          themePackages = [ look ];
        };
        boot.consoleLogLevel = lib.mkDefault 3;
        boot.kernelParams = [
          "quiet"
          "rd.udev.log_level=3"
          "udev.log_priority=3"
          "rd.systemd.show_status=auto"
          # With a serial console on the command line (virtual machines often have one) Plymouth otherwise shows
          # only text on every screen. The serial console still gets the boot messages.
          "plymouth.ignore-serial-consoles"
        ];
      })

      (lib.mkIf (plasma && cfg.applyToUsers) {
        systemd.user.services.xyn-look = {
          description = "Apply the XynOS look once for each version of it";
          wantedBy = [ "graphical-session.target" ];
          partOf = [ "graphical-session.target" ];
          after = [ "plasma-plasmashell.service" ];
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
          };
          script = ''
            marker="''${XDG_STATE_HOME:-$HOME/.local/state}/xyn/look"
            if [ "$(cat "$marker" 2>/dev/null)" = "${look}" ]; then exit 0; fi
            ${plasma-workspace}/bin/plasma-apply-lookandfeel --apply org.xynos.desktop
            # The wallpaper is set through the running desktop, which may still be starting.
            for _ in $(seq 30); do
              if ${plasma-workspace}/bin/plasma-apply-wallpaperimage ${wallpaper}; then break; fi
              sleep 1
            done
            mkdir -p "$(dirname "$marker")"
            echo "${look}" > "$marker"
          '';
        };
      })

      (lib.mkIf cfg.shell {
        assertions = [
          {
            assertion = config.xyn.apps.enable;
            message = "xyn.look.shell talks to the control service of xyn.apps; enable xyn.apps.";
          }
        ];
        systemd.user.services.xyn-shell = {
          description = "XynOS shell window";
          # Sample audition launches pw-play by name from the user service.
          path = [ pkgs.pipewire ];
          wantedBy = [ "graphical-session.target" ];
          partOf = [ "graphical-session.target" ];
          # xynd says it is ready once its socket is bound, so the window opens on a service that answers.
          after = [
            "graphical-session.target"
            "xynd.service"
            "xyn-control-preview.service"
          ];
          serviceConfig = {
            ExecStart = lib.getExe shell;
            Restart = "on-failure";
            RestartSec = 2;
          };
        };
      })
    ]
  );
}
