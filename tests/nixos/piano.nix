# Evaluate both branches without a guest or access to a real keyboard.
{ lib }:
let
  rules =
    settings:
    (lib.evalModules {
      specialArgs.pkgs.writeTextFile = file: file.text;
      modules = [
        ../../modules/piano.nix
        {
          options.services.udev.packages = lib.mkOption {
            type = lib.types.listOf lib.types.str;
            default = [ ];
          };
        }
        settings
      ];
    }).config.services.udev.packages;
  selected = {
    path = "pci-0000:00:14.0-usb-0:3:1.0";
    serial = "Example_Keyboard_123";
  };
  select = keyboard: rules { xyn.piano = { inherit keyboard; }; };
  rejected = keyboard: !(builtins.tryEval (builtins.deepSeq (select keyboard) true)).success;
in
assert rules { } == [ ];
assert
  select selected == [
    ''
      SUBSYSTEM=="input", KERNEL=="event*", ENV{ID_INPUT_KEYBOARD}=="1", ENV{ID_PATH}=="${selected.path}", ENV{ID_SERIAL}=="${selected.serial}", SYMLINK+="input/xyn-piano", TAG+="uaccess"
    ''
  ];
assert rejected [
  selected
  selected
];
assert rejected (selected // { path = "*"; });
assert rejected (selected // { serial = "a|b"; });
assert rejected (selected // { serial = ""; });
true
