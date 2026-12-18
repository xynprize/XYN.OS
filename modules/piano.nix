# Raw keyboard access is a host choice, independent of the project and keymap.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  keyboard = config.xyn.piano.keyboard;
  # udev matches patterns. Accept literal properties only, including USB port
  # and interface so two keyboards with identical serials cannot both match.
  property = lib.types.strMatching "[a-zA-Z0-9._:+-]+";
in
{
  options.xyn.piano.keyboard = lib.mkOption {
    default = null;
    type = lib.types.nullOr (
      lib.types.submodule {
        options = {
          path = lib.mkOption {
            type = property;
            description = "Exact udev ID_PATH of the chosen keyboard.";
          };
          serial = lib.mkOption {
            type = property;
            description = "Exact udev ID_SERIAL of the chosen keyboard.";
          };
        };
      }
    );
    description = "Grant the active local seat raw input from one Piano keyboard. Disabled by default.";
  };

  config = lib.mkIf (keyboard != null) {
    # After persistent input identification and before seat-late applies ACLs.
    services.udev.packages = [
      (pkgs.writeTextFile {
        name = "xyn-piano-keyboard";
        destination = "/lib/udev/rules.d/71-xyn-piano.rules";
        text = ''
          SUBSYSTEM=="input", KERNEL=="event*", ENV{ID_INPUT_KEYBOARD}=="1", ENV{ID_PATH}=="${keyboard.path}", ENV{ID_SERIAL}=="${keyboard.serial}", SYMLINK+="input/xyn-piano", TAG+="uaccess"
        '';
      })
    ];
  };
}
