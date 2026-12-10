# Test guests run `xynd` with its silent engine (xyn.apps.previewService), and the installed `xyn` CLI drives it:
# boots a headless guest with the apps module, waits for the user service, then creates a
# track, plays, saves a project into ~/XynOS/Projects and checks that recording is refused.
#
# Run: nix build .#checks.x86_64-linux.control-preview -L
# Needs KVM for reasonable speed; without it QEMU falls back to TCG (slow but works).
{
  pkgs,
  sharedModules,
}:
pkgs.testers.runNixOSTest {
  name = "xyn-control-preview";

  # musnix adds a nixpkgs overlay, so the node needs its own pkgs instance.
  node.pkgsReadOnly = false;

  nodes.machine = {
    imports = sharedModules;

    xyn.desktop.enable = false;
    xyn.audio.realtimeKernel = false;
    xyn.apps.previewService = true;

    users.users.developer = {
      uid = 1000;
      initialPassword = "test";
      # Start the user's systemd manager (and so the service) at boot without a login.
      linger = true;
    };

    virtualisation.memorySize = 2048;
  };

  testScript = ''
    import json

    TRACK = "00000000-0000-4000-8000-000000000001"

    def as_dev(cmd):
        return machine.succeed(
            "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 sh -c "
            + "'" + cmd + "'"
        )

    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("default.target", "developer")
    machine.wait_for_unit("xyn-control-preview.service", "developer")
    machine.wait_for_file("/run/user/1000/xyn/control.sock")

    with subtest("the Xyn programs are installed"):
        for program in ["xyn", "xyn-tui", "xyn-render", "xyn-signal", "xyn-control-mcp"]:
            machine.succeed("command -v " + program)

    with subtest("xyn edits, plays and saves through the silent xynd"):
        created = json.loads(as_dev(
            "xyn call track.create "
            + "\"{\\\"trackId\\\":\\\"" + TRACK + "\\\",\\\"name\\\":\\\"Drums\\\"}\""
        ))
        assert created["status"] == "applied", created
        played = json.loads(as_dev("xyn call transport.play {}"))
        assert played["result"]["mode"] == "playing", played
        as_dev("xyn call project.save \"{\\\"path\\\":\\\"demo.json\\\"}\"")
        saved = json.loads(machine.succeed("cat /home/developer/XynOS/Projects/demo.json"))
        assert saved["project"]["tracks"][TRACK]["name"] == "Drums", saved

    with subtest("recording is refused without an audio engine"):
        as_dev(
            "xyn call track.set "
            + "\"{\\\"trackId\\\":\\\"" + TRACK + "\\\",\\\"arm\\\":true}\""
        )
        refusal = machine.fail(
            "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 "
            + "xyn call transport.record {} 2>&1"
        )
        print(refusal)
        assert "no audio engine" in refusal, refusal
  '';
}
