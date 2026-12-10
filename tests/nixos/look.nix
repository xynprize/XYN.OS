# The XynOS look on a booted guest (modules/look, docs/design/13-os-look.md): the boot splash plays from the first
# boot image, the login screen is XynOS's, logging in reaches a Plasma desktop in Xyn Dark with the XynOS wallpaper
# and splash, and the shell window opens on the control service and shows a track made with `xyn`.
# Screenshots of each step are left in the result: boot-*.png, login.png, desktop.png, shell-track.png.
#
# Run: nix build .#checks.x86_64-linux.look-vm -L -o look-vm
# Needs KVM: a whole Plasma session under TCG takes very long.
{
  pkgs,
  sharedModules,
}:
pkgs.testers.runNixOSTest {
  name = "xyn-look";

  # musnix adds a nixpkgs overlay, so the node needs its own pkgs instance.
  node.pkgsReadOnly = false;

  nodes.machine = {
    imports = sharedModules;

    # The login screen is what is tested, so no automatic login here (test guests log in by themselves).
    xyn.desktop.autoLogin = false;
    xyn.audio.realtimeKernel = false;
    # The silent service: the shell needs a control service, not sound.
    xyn.apps.previewService = true;

    users.users.developer = {
      uid = 1000;
      initialPassword = "xyn";
    };

    # The test machinery raises the kernel's console level for its serial log; on the screen the boot is to be
    # as quiet as on a real machine. The messages are still in the journal.
    boot.consoleLogLevel = pkgs.lib.mkForce 3;

    # QEMU's display, from the first boot image, so that Plymouth has a screen before the root disk is mounted.
    boot.initrd.kernelModules = [ "bochs" ];

    virtualisation = {
      memorySize = 4096;
      cores = 4;
      resolution = {
        x = 1280;
        y = 800;
      };
    };
  };

  testScript = ''
    import json
    import shlex
    import time

    TRACK = "00000000-0000-4000-8000-000000000001"

    def as_dev(cmd):
        return machine.succeed(
            "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 sh -c "
            + "'" + cmd + "'"
        )

    def call(route, args):
        """A command to the control service through `xyn`, as the developer; its answer."""
        machine.succeed("echo " + shlex.quote(json.dumps(args)) + " > /tmp/xyn-args.json")
        return json.loads(as_dev("xyn call " + route + " \"$(cat /tmp/xyn-args.json)\""))

    def transport_mode():
        # The session reports no transport until the engine has acknowledged one: stopped, as the shell reads it.
        transport = call("project.get", {})["result"].get("transport")
        return transport["mode"] if transport else "stopped"

    def wait_for_mode(mode):
        for _ in range(30):
            if transport_mode() == mode:
                return
            time.sleep(0.5)
        raise AssertionError("the transport did not become " + mode)

    with subtest("the boot splash plays while the guest boots"):
        machine.start()
        # Screenshots twice a second while it boots, before the guest can answer commands: the splash plays from
        # the first boot image until the login manager starts.
        for shot in range(40):
            machine.screenshot(f"boot-{shot:02d}")
            time.sleep(0.5)
        machine.succeed("grep -x 'Theme=xyn' /etc/plymouth/plymouthd.conf")
        # The theme's pictures are in the first boot image (its /etc/plymouth/themes links to this store path).
        machine.succeed(
            "${pkgs.zstd}/bin/zstd -dc < /run/booted-system/initrd | ${pkgs.cpio}/bin/cpio -t 2>/dev/null"
            + " | grep -q 'plymouth-initrd-themes/xyn/p215.png$'"
        )
        # And Plymouth was started from it, before the root disk was mounted.
        machine.succeed("journalctl -b -o cat _PID=1 | grep -q 'Started Show Plymouth Boot Screen'")

    with subtest("the login screen is XynOS's"):
        machine.wait_for_unit("display-manager.service")
        machine.wait_until_succeeds("pgrep -f sddm-greeter", timeout=120)
        machine.succeed("grep -qx 'Current=xyn' /etc/sddm.conf.d/00-nixos.conf")
        time.sleep(10)
        machine.screenshot("login")

    with subtest("logging in reaches the desktop in Xyn Dark"):
        # The password field has the focus and the user field offers the only user.
        machine.send_chars("xyn\n")
        machine.wait_until_succeeds("pgrep -u developer plasmashell", timeout=180)
        machine.wait_for_unit("xyn-look.service", "developer", timeout=180)
        machine.wait_for_file("/home/developer/.local/state/xyn/look")
        scheme = as_dev("${pkgs.kdePackages.kconfig}/bin/kreadconfig6 --file kdeglobals --group General --key ColorScheme").strip()
        assert scheme == "XynDark", scheme
        splash = as_dev("${pkgs.kdePackages.kconfig}/bin/kreadconfig6 --file ksplashrc --group KSplash --key Theme").strip()
        assert splash == "org.xynos.desktop", splash

    with subtest("the shell window opens on the control service"):
        machine.wait_for_unit("xyn-control-preview.service", "developer")
        machine.wait_for_unit("xyn-shell.service", "developer", timeout=120)
        time.sleep(15)
        machine.screenshot("desktop")
        # Still running: the shell gives up and exits when the service does not answer.
        machine.succeed("pgrep -u developer -f bin/xyn-shell")
        created = call("track.create", {"trackId": TRACK, "name": "Drums", "kind": "instrument"})
        assert created["status"] == "applied", created
        time.sleep(3)
        machine.screenshot("shell-track")
        machine.succeed("pgrep -u developer -f bin/xyn-shell")

    with subtest("the playlist shows the clips, and Space plays and stops"):
        pattern = "00000000-0000-4000-8000-0000000000a1"
        made = call("pattern.create", {"patternId": pattern, "name": "Beat", "lengthSteps": 16})
        assert made["status"] == "applied", made
        made = call("pattern.setSteps", {"patternId": pattern, "steps": [100, 0, 0, 0] * 4})
        assert made["status"] == "applied", made
        for bar in range(4):
            placed = call("clip.place", {
                "clipId": "00000000-0000-4000-8000-0000000000c" + str(bar),
                "trackId": TRACK,
                "patternId": pattern,
                "bar": bar,
            })
            assert placed["status"] == "applied", placed
        time.sleep(3)
        machine.screenshot("playlist")
        # The window has the keyboard: Space plays, and Space again stops.
        assert transport_mode() == "stopped"
        machine.send_key("spc")
        wait_for_mode("playing")
        time.sleep(2)
        machine.screenshot("playing")
        machine.send_key("spc")
        wait_for_mode("stopped")
        machine.succeed("pgrep -u developer -f bin/xyn-shell")
  '';
}
