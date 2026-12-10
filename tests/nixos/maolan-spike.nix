# D04 Maolan spike in a headless XynOS guest: device playback, capture and round-trip latency
# through ALSA snd-aloop, then the same through PipeWire's ALSA and JACK APIs.
#
# Functional evidence only. The guest runs under QEMU (often TCG), so timings are VM figures,
# never native ones (AGENTS.md). Scenario verdicts are recorded, not asserted: the derivation's
# $out holds evidence-*.jsonl and the captured WAVs whatever the verdicts are.
#
# Run: nix build .#checks.x86_64-linux.maolan-spike -L
{
  pkgs,
  sharedModules,
  fixtures,
  spike,
}:
pkgs.testers.runNixOSTest {
  name = "xyn-maolan-spike";
  node.pkgsReadOnly = false;

  nodes.machine = {
    imports = sharedModules;
    xyn.desktop.enable = false;
    xyn.audio.realtimeKernel = false;

    # Kernel loopback sound card: playback on device 0 comes back on capture device 1.
    boot.kernelModules = [ "snd-aloop" ];
    boot.extraModprobeConfig = "options snd-aloop index=0 id=Loopback pcm_substreams=2";

    users.users.developer = {
      uid = 1000;
      initialPassword = "test";
      linger = true;
      extraGroups = [ "audio" ];
    };

    # PipeWire loopback: a virtual sink whose audio comes back on a virtual source, so the
    # PipeWire path can be tested end to end without the snd-aloop card in the way.
    services.pipewire.extraConfig.pipewire."92-xyn-spike-loop"."context.modules" = [
      {
        name = "libpipewire-module-loopback";
        args = {
          "node.description" = "Xyn spike loop";
          "capture.props" = {
            "node.name" = "xyn-loop-sink";
            "media.class" = "Audio/Sink";
            "audio.position" = [
              "FL"
              "FR"
            ];
          };
          "playback.props" = {
            "node.name" = "xyn-loop-source";
            "media.class" = "Audio/Source";
            "audio.position" = [
              "FL"
              "FR"
            ];
          };
        };
      }
    ];

    environment.systemPackages = [
      spike
      pkgs.alsa-utils
      pkgs.jq
      (pkgs.writeShellScriptBin "xyn-spike-pw-defaults" ''
        set -eu
        for name in xyn-loop-sink xyn-loop-source; do
          id=$(pw-dump | jq -r --arg n "$name" '.[] | select(.info.props["node.name"] == $n) | .id')
          wpctl set-default "$id"
          wpctl set-volume "$id" 1.0
        done
        wpctl status
      '')
    ];
    virtualisation.memorySize = 3072;
    virtualisation.cores = 4;
  };

  testScript = ''
    from datetime import timedelta

    FIX = "${fixtures}/sine-1k-18dbfs-5s.wav"

    def as_dev(cmd, timeout=900):
        rc, out = machine.execute(
            "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 RUST_LOG=warn sh -c "
            + "'" + cmd + "'",
            timeout=timeout,
        )
        print(out)
        return rc, out

    def scenario(tag, scen, flags):
        as_dev(f"xyn-maolan-spike {scen} --out /tmp/ev/{tag} --fixture {FIX} {flags} 2>/tmp/ev/{tag}.log")

    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("default.target", "developer")
    machine.succeed("mkdir -p /tmp/ev && chown developer /tmp/ev")
    print(machine.succeed("cat /proc/asound/cards; aplay -l; arecord -l"))

    loop = "--device hw:Loopback,0,0 --input-device hw:Loopback,1,0"
    with subtest("ALSA loopback, PipeWire not running"):
        for period in (1024, 256):
            scenario(f"aloop-latency-{period}", "latency", f"{loop} --period {period}")
            scenario(f"aloop-record-{period}", "play-record", f"{loop} --period {period}")
            scenario(f"aloop-impulse-{period}", "impulse-record", f"{loop} --period {period}")
        scenario("aloop-render", "all", loop)

    with subtest("PipeWire session: ALSA pipewire PCM and JACK API"):
        as_dev("systemctl --user start pipewire.service wireplumber.service")
        machine.wait_for_unit("pipewire.service", "developer")
        machine.sleep(timedelta(seconds=3))
        as_dev("xyn-spike-pw-defaults")
        pw = "--device pipewire --input-device pipewire --period 1024"
        scenario("pw-alsa-latency", "latency", pw)
        scenario("pw-alsa-record", "play-record", pw)
        scenario("pw-alsa-impulse", "impulse-record", pw)
        as_dev("pw-jack xyn-maolan-spike jack-probe --out /tmp/ev/pw-jack --fixture " + FIX + " 2>/tmp/ev/pw-jack.log")

    machine.succeed("cd /tmp/ev && for f in */evidence.jsonl; do cp $f evidence-$(dirname $f).jsonl; done; ls -R /tmp/ev > /tmp/ev/listing.txt")
    machine.succeed("cd /tmp/ev && tar czf /tmp/evidence.tgz evidence-*.jsonl *.log */take.wav */session-impulse/audio/*.wav 2>/dev/null || tar czf /tmp/evidence.tgz evidence-*.jsonl *.log")
    machine.copy_from_machine("/tmp/evidence.tgz")
  '';
}
