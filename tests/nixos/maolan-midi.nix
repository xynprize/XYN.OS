# D04 Maolan spike, MIDI input: a kernel virtual MIDI port stands in for a USB controller.
#
# snd-virmidi gives two rawmidi nodes, each backed by an ALSA sequencer port. With port A
# subscribed to port B, bytes written to midiC1D0 come out of midiC1D1, which is what a USB
# controller looks like to Maolan. The test arms a MIDI track on midiC1D1, writes 8 generated
# notes into midiC1D0 with amidi, and checks the take holds those 8 pitches, in order, as
# note-ons and note-offs.
# Functional evidence only: no timing claims from a VM (AGENTS.md).
#
# Run: nix build .#maolan-midi-vm -L
{
  pkgs,
  sharedModules,
  fixtures,
  spike,
}:
pkgs.testers.runNixOSTest {
  name = "xyn-maolan-midi";
  node.pkgsReadOnly = false;

  nodes.machine = {
    imports = sharedModules;
    xyn.desktop.enable = false;
    xyn.audio.realtimeKernel = false;

    # Card 0: loopback audio for the engine's clock. Card 1: one virtual MIDI port.
    boot.kernelModules = [
      "snd-aloop"
      "snd-virmidi"
    ];
    boot.extraModprobeConfig = ''
      options snd-aloop index=0 id=Loopback pcm_substreams=2
      options snd-virmidi index=1 midi_devs=2
    '';

    users.users.developer = {
      uid = 1000;
      initialPassword = "test";
      linger = true;
      extraGroups = [ "audio" ];
    };

    environment.systemPackages = [
      spike
      pkgs.alsa-utils
      (pkgs.writeShellScriptBin "xyn-spike-send-notes" ''
        # Eight separate notes, C4 to C5, each 200 ms on and 200 ms off, written to rawmidi
        # node $1 (for example hw:1,0).
        set -eu
        for n in 3C 3E 40 41 43 45 47 48; do
          amidi -p "$1" -S "90 $n 64"
          sleep 0.2
          amidi -p "$1" -S "80 $n 00"
          sleep 0.2
        done
      '')
    ];
    virtualisation.memorySize = 2048;
    virtualisation.cores = 2;
  };

  testScript = ''
    from datetime import timedelta

    FIX = "${fixtures}/sine-1k-18dbfs-5s.wav"

    def as_dev(cmd, timeout=timedelta(minutes=10)):
        rc, out = machine.execute(
            "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 RUST_LOG=warn sh -c "
            + "'" + cmd + "'",
            timeout=timeout,
        )
        print(out)
        return rc, out

    machine.wait_for_unit("multi-user.target")
    machine.succeed("mkdir -p /tmp/ev && chown developer /tmp/ev")
    print(machine.succeed("cat /proc/asound/cards; ls -l /dev/snd; amidi -l; aconnect -l"))
    # Card 1's two virtual ports, in client order: A (written by the test) feeds B (read by Maolan).
    machine.succeed("a=$(aconnect -l | awk '/Virtual Raw MIDI 1-0/ {print $2}' | tr -d :); "
                    + "b=$(aconnect -l | awk '/Virtual Raw MIDI 1-1/ {print $2}' | tr -d :); "
                    + "aconnect $a:0 $b:0 && aconnect -l")

    with subtest("virtual port delivers notes to its rawmidi node"):
        print(machine.succeed(
            "amidi -p hw:1,1 -d -t 8 > /tmp/ev/amidi.txt 2>&1 & sleep 1; "
            + "xyn-spike-send-notes hw:1,0; wait; cat /tmp/ev/amidi.txt"
        ))
        machine.succeed("grep -c '^90 ' /tmp/ev/amidi.txt | grep -qx 8")

    with subtest("MIDI record from a virtual controller"):
        as_dev(
            "xyn-maolan-spike midi-record --out /tmp/ev/midi --fixture " + FIX
            + " --device hw:Loopback,0,0 --input-device hw:Loopback,1,0"
            + " --period 1024 --midi /dev/snd/midiC1D1 --expect-pitches 60,62,64,65,67,69,71,72 --seconds 30"
            + " >/tmp/ev/midi.out 2>/tmp/ev/midi.log &"
        )
        machine.wait_until_succeeds("grep -q RECORDING /tmp/ev/midi.log", timeout=timedelta(minutes=5))
        as_dev("xyn-spike-send-notes hw:1,0")
        machine.wait_until_succeeds("grep -q stopped /tmp/ev/midi.log", timeout=timedelta(minutes=2))
        machine.wait_until_succeeds("test -s /tmp/ev/midi/evidence.jsonl", timeout=timedelta(minutes=2))
        print(machine.succeed("cat /tmp/ev/midi.log; cat /tmp/ev/midi/evidence.jsonl"))

    machine.succeed("cd /tmp/ev && cp midi/evidence.jsonl evidence-midi.jsonl && tar czf /tmp/evidence.tgz evidence-midi.jsonl midi.log midi/midi-take.mid 2>/dev/null || tar czf /tmp/evidence.tgz evidence-midi.jsonl midi.log")
    machine.copy_from_machine("/tmp/evidence.tgz")
  '';
}
