# The XynOS look on a booted guest (modules/look, docs/design/13-os-look.md): the boot splash plays from the first
# boot image, the login screen is XynOS's, logging in reaches a Plasma desktop in Xyn Dark with the XynOS wallpaper
# and splash, and the shell window opens on the control service and shows a track made with `xyn`.
# Screenshots of each step are left in the result: boot-*.png, login.png, desktop.png, shell-track.png, playlist.png, playing.png, hint.png, hint-play.png, rack.png, roll.png.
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
    from typing import Any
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

    with subtest("XynOS identity, recovery and compatibility"):
        machine.succeed(
            ". /etc/os-release && test \"$ID\" = xynos && test \"$ID_LIKE\" = nixos "
            "&& test \"$NAME\" = XynOS && test \"$LOGO\" = xynos "
            "&& test -s /run/current-system/sw/share/icons/hicolor/scalable/apps/$LOGO.svg"
        )
        machine.succeed("hostnamectl | grep 'Operating System: XynOS'")
        machine.succeed("grep -F XynOS /etc/issue && ! grep -i nixos /etc/issue")
        machine.succeed("test -f /etc/NIXOS && nixos-version && nixos-rebuild --help >/dev/null")
        machine.succeed("grep -F NixOS /etc/xynos/credits/CREDITS.md && test -s /etc/xynos/credits/LICENSE")
        machine.succeed("systemctl show emergency.service -p ExecStart | grep 'xyn-recovery'")
        machine.fail("systemctl show emergency.service -p ExecStart | grep sulogin")
        # Read the drop-in and its note from the booted image. The vendor unit
        # still contains sulogin, so the empty ExecStart must precede the replacement.
        initrd_file = (
            "${pkgs.zstd}/bin/zstd -dc < /run/booted-system/initrd | "
            "${pkgs.cpio}/bin/cpio -i --to-stdout --quiet "
        )
        override = machine.succeed(initrd_file + "'nix/store/*-unit-emergency.service/emergency.service'")
        starts = [line for line in override.splitlines() if line.startswith("ExecStart=")]
        assert len(starts) == 2 and starts[0] == "ExecStart=", starts
        assert "/bin/cat " in starts[1] and starts[1].endswith("-xyn-recovery"), starts
        note = machine.succeed(initrd_file + "'nix/store/*-xyn-recovery'")
        for phrase in ("XynOS recovery", "Back up your projects", "unmounted", "Ctrl+Alt+Del"):
            assert phrase in note, note

    with subtest("the login screen is XynOS's"):
        machine.wait_for_unit("display-manager.service")
        machine.wait_until_succeeds("pgrep -f sddm-greeter", timeout=120)
        machine.succeed("grep -qx 'Current=xyn' /etc/sddm.conf.d/00-nixos.conf")
        # On cold storage the greeter process can precede the QML view by a
        # minute. Wait for its daemon handshake before typing into that view.
        machine.wait_until_succeeds(
            "journalctl -b -o cat | grep -F 'Message received from daemon: HostName'",
            timeout=180,
        )
        time.sleep(3)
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
        # Check the running service PATH, since the login shell can see extra players.
        as_dev(
            r"""pid=$(systemctl --user show xyn-shell.service -p MainPID --value)
            path=$(tr "\000" "\n" < /proc/$pid/environ | sed -n "s/^PATH=//p")
            PATH="$path" command -v pw-play"""
        )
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

    with subtest("the hint line names what the pointer is over"):
        # The tablet takes absolute places, 0 to 32767 across the 1280 × 800 screen. The pointer goes in steps to
        # a place, so that the window sees it move onto what lies there; the hint row then names it. The places
        # are the window's as it opens maximized, its 1920 by 1080 page scaled by two thirds under a 29-pixel title
        # bar: the first clip of Drums, then the Play key.
        qmp = machine.qmp_client
        assert qmp is not None, "the driver has a QMP session once the machine runs"
        # The driver types the arguments as strings only; the event list is what QMP takes.
        send: Any = qmp.send

        def point(x, y):
            for step in range(1, 5):
                fx = x * step / 4
                fy = y * step / 4
                send("input-send-event", {"events": [
                    {"type": "abs", "data": {"axis": "x", "value": int(fx * 32767 / 1280)}},
                    {"type": "abs", "data": {"axis": "y", "value": int(fy * 32767 / 800)}},
                ]})
                time.sleep(0.2)
            time.sleep(1)

        point(520, 113)
        machine.screenshot("hint")
        point(275, 57)
        machine.screenshot("hint-play")
        machine.succeed("pgrep -u developer -f bin/xyn-shell")

    with subtest("F6 shows the channel rack and F7 the piano roll, from what the session holds"):
        # The pattern placed above is Drums' row in the rack: a hit on each beat.
        machine.send_key("f6")
        time.sleep(2)
        machine.screenshot("rack")
        notes = [
            {"noteId": "00000000-0000-4000-8000-0000000000d" + str(n), "startTick": 960 * n, "lengthTicks": 480,
             "pitch": 36 + 3 * n, "velocity": 100}
            for n in range(4)
        ]
        added = call("note.add", {"patternId": pattern, "notes": notes})
        assert added["status"] == "applied", added
        machine.send_key("f7")
        time.sleep(2)
        machine.screenshot("roll")
        machine.send_key("f5")
        machine.succeed("pgrep -u developer -f bin/xyn-shell")

    with subtest("windows move by their title bars, and F9 closes and opens the mixer"):
        def button(down):
            send("input-send-event", {"events": [
                {"type": "btn", "data": {"down": down, "button": "left"}},
            ]})
            time.sleep(0.3)

        # F5 above brought the playlist forward over everything; F9 brings the mixer forward. Then its title bar,
        # at (1500, 676) of the page, is dragged 600 left and 400 up.
        machine.send_key("f9")
        time.sleep(1)
        point(1000, 480)
        button(True)
        point(600, 213)
        button(False)
        time.sleep(1)
        machine.screenshot("moved")
        # The mixer is in front, so F9 closes it, and F9 again opens it.
        machine.send_key("f9")
        time.sleep(1)
        machine.screenshot("mixer-closed")
        machine.send_key("f9")
        machine.succeed("pgrep -u developer -f bin/xyn-shell")
        layout = machine.succeed("cat /home/developer/.config/xyn/windows.json")
        assert '"mixer"' in layout, layout
  '';
}
