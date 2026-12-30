# Exercise the actual profiles without importing a second VM or running audio in CI.
{ pkgs, nixosConfigurations }:
let
  guest = nixosConfigurations.xyn-vbox.config;
  sessionConfig = guest.environment.etc."sway/config.d/nixos.conf".source;
  plasma =
    host:
    host.config.xyn.desktop.session == "plasma"
    && host.config.services.desktopManager.plasma6.enable
    && host.config.services.displayManager.sddm.enable
    && !host.config.services.greetd.enable;
in
assert plasma nixosConfigurations.xyn-desktop;
assert plasma nixosConfigurations.xyn-vm;
assert guest.virtualbox.memorySize == 3072;
assert guest.xyn.desktop.session == "light";
assert guest.services.greetd.settings.initial_session.user == guest.xyn.base.user;
assert guest.services.greetd.settings.default_session.user == "greeter";
assert !guest.services.displayManager.sddm.enable;
assert !guest.services.desktopManager.plasma6.enable;
assert !(guest.systemd.user.services ? xyn-look);
assert guest.systemd.user.services ? xyn-shell;
assert guest.systemd.user.services ? xynd;
assert guest.programs.sway.xwayland.enable;
assert guest.xdg.portal.enable;
pkgs.runCommand "xyn-desktop-sessions" { } ''
  export XDG_RUNTIME_DIR="$TMPDIR" WLR_BACKENDS=headless WLR_RENDERER=pixman
  substitute ${guest.environment.etc."sway/xyn".source} config \
    --replace-fail /etc/sway/config.d/nixos.conf ${sessionConfig}
  # Check syntax without launching the login wrapper's D-Bus session in the sandbox.
  ${pkgs.sway-unwrapped}/bin/sway --validate --config "$PWD/config"
  touch "$out"
''
