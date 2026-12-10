# DAOS smoke test: the first end-to-end proof that XynOS makes sound (wiring plan, task C4).
#
# One tone goes through the whole chain: the `xyn` CLI sends Control API requests over the user's
# socket to `xynd` (the user service `xyn.apps.engineService` starts: Codex 2's daemon with the
# Maolan engine), the session validates and journals them, the Maolan adapter drives the
# engine, the engine plays through PipeWire's ALSA device into a null sink, and the test records
# that sink's monitor. Then the same clip is played 12 dB quieter and muted, to show that
# `track.set` reaches the engine audibly, and a clip trimmed into its source is checked to start
# at its offset. The engine captures from ALSA's `null` PCM (no microphone is opened). The test
# also checks that the audio thread runs real-time, and that a restarted service recovers the
# saved project into a fresh engine that plays it again.
#
# Functional evidence only. Under QEMU the levels are exact but timings are not native ones
# (AGENTS.md). Needs KVM to be quick; CI runs it in the manual `vm-test` job.
#
# Run: nix build .#checks.x86_64-linux.daos-smoke -L
{
  pkgs,
  sharedModules,
  fixtures,
}:
pkgs.testers.runNixOSTest {
  name = "xyn-daos-smoke";

  # musnix adds a nixpkgs overlay, so the node needs its own pkgs instance.
  node.pkgsReadOnly = false;

  nodes.machine = {
    imports = sharedModules;

    xyn.desktop.enable = false;
    xyn.audio.realtimeKernel = false;
    xyn.apps.engineService = true;

    users.users.developer = {
      uid = 1000;
      initialPassword = "test";
      linger = true;
      extraGroups = [ "audio" ];
    };

    # A null sink is the only output, so PipeWire's ALSA device plays into it.
    services.pipewire.extraConfig.pipewire."91-xyn-test-sink"."context.objects" = [
      {
        factory = "adapter";
        args = {
          "factory.name" = "support.null-audio-sink";
          "node.name" = "xyn-test-sink";
          "node.description" = "Xyn test sink";
          "media.class" = "Audio/Sink";
          "audio.position" = "FL,FR";
          "monitor.channel-volumes" = true;
        };
      }
    ];

    # `xyn` and the engine come from modules/apps, which every XynOS host imports.
    environment.systemPackages = [
      pkgs.sox
      pkgs.jq
    ];
    virtualisation.memorySize = 3072;
    virtualisation.cores = 4;
  };

  testScript = ''
    import json
    import math
    import re
    import shlex
    from datetime import timedelta

    FIX = "${fixtures}/sine-1k-18dbfs-5s.wav"
    PROJECTS = "/home/developer/XynOS/Projects"
    TRACK = "00000000-0000-4000-8000-0000000000a1"
    CLIP = "00000000-0000-4000-8000-0000000000c1"
    TRIMMED = "00000000-0000-4000-8000-0000000000a2"
    TRIM_CLIP = "00000000-0000-4000-8000-0000000000c2"

    def as_dev(cmd, timeout=120):
        return machine.succeed(
            "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 sh -c " + shlex.quote(cmd),
            timeout=timeout,
        )

    def xyn(route, args):
        out = as_dev("xyn call " + route + " " + shlex.quote(json.dumps(args)))
        response = json.loads(out)
        assert response["status"] == "applied", f"{route} was not applied: {response}"
        return response

    def capture(name):
        """Record the sink monitor while the project plays from the start; return sox stats."""
        wav = f"/tmp/{name}.wav"
        as_dev(
            "pw-record --target xyn-test-sink -P stream.capture.sink=true "
            + f"--rate 48000 --channels 2 {wav} > /tmp/{name}.log 2>&1 & echo $! > /tmp/rec.pid"
        )
        machine.sleep(timedelta(seconds=2))
        xyn("transport.seek", {"tick": 0})
        xyn("transport.play", {})
        machine.sleep(timedelta(seconds=6))
        state = xyn("transport.stop", {})["result"]
        as_dev("kill -INT $(cat /tmp/rec.pid)")
        machine.wait_until_fails("kill -0 $(cat /tmp/rec.pid)", timeout=timedelta(seconds=30))
        stat = as_dev(f"sox {wav} -n stat 2>&1")
        # sox estimates pitch from sample-to-sample deltas over interleaved channels, which reads
        # a stereo 1 kHz tone as about 707 Hz. Read it from one channel, inside the clip (play
        # starts about 2 s into the take and lasts 5 s).
        middle = as_dev(f"sox {wav} -n remix 1 trim 3 2 stat 2>&1")
        print(name, state, stat, middle)
        value = lambda text, label: float(re.search(label + r":\s+(\S+)", text).group(1))
        return {
            "rms": value(stat, r"RMS\s+amplitude"),
            "peak": value(stat, r"Maximum\s+amplitude"),
            "freq": value(middle, r"Rough\s+frequency"),
        }

    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("default.target", "developer")
    as_dev("systemctl --user start pipewire.service wireplumber.service")
    machine.wait_for_unit("pipewire.service", "developer")
    machine.wait_for_unit("wireplumber.service", "developer")
    machine.wait_until_succeeds(
        "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 pw-cli ls Node | grep -q xyn-test-sink",
        timeout=timedelta(seconds=60),
    )
    sink = as_dev("pw-dump | jq -r '.[] | select(.info.props[\"node.name\"] == \"xyn-test-sink\") | .id'").strip()
    as_dev(f"wpctl set-default {sink} && wpctl set-volume {sink} 1.0 && wpctl status")

    with subtest("a tone file in the project folder"):
        as_dev(f"mkdir -p {PROJECTS} && cp {FIX} {PROJECTS}/tone.wav && chmod 644 {PROJECTS}/tone.wav")
        sha = as_dev(f"sha256sum {PROJECTS}/tone.wav").split()[0]
        frames = int(as_dev(f"soxi -s {PROJECTS}/tone.wav").strip())
        assert frames == 240000, frames

    with subtest("xynd serves the socket with Maolan on PipeWire"):
        # Type=notify: active means the engine is open and the socket bound.
        machine.wait_for_unit("xynd.service", "developer")
        machine.succeed("test -S /run/user/1000/xyn/control.sock")
        print(as_dev("journalctl --user -u xynd --no-pager"))

    with subtest("the audio thread runs real-time with its memory locked"):
        pid = as_dev("systemctl --user show -p MainPID --value xynd").strip()
        limits = machine.succeed(f"cat /proc/{pid}/limits")
        threads = machine.succeed(f"ps -L -o cls=,rtprio=,comm= -p {pid}")
        print(limits, threads)
        assert re.search(r"Max realtime priority\s+95\s+95", limits), limits
        assert re.search(r"Max locked memory\s+unlimited\s+unlimited", limits), limits
        fifo = [line.split() for line in threads.splitlines() if line.split()[:1] == ["FF"]]
        assert fifo, f"no SCHED_FIFO thread: {threads}"
        log = as_dev("journalctl --user -u xynd --no-pager")
        assert "realtime priority not enabled" not in log, log
        assert "memory lock not enabled" not in log, log

    with subtest("build the project through the Control API"):
        xyn("track.create", {"trackId": TRACK, "name": "Tone"})
        xyn("asset.register", {"sha256": sha, "path": "tone.wav", "sampleRate": 48000, "frames": frames})
        xyn("audioClip.place", {
            "clipId": CLIP, "trackId": TRACK, "assetSha256": sha,
            "startSample": 0, "offsetSamples": 0, "lengthSamples": frames,
        })
        model = json.loads(as_dev("xyn get"))["result"]
        assert CLIP in model["audioClips"], model
        # Attach a project file, so later edits are journaled and the service recovers them.
        xyn("project.save", {"path": "smoke.xyn"})

    with subtest("the tone plays through the engine and PipeWire"):
        full = capture("tone")
        assert full["rms"] > 0.01, f"captured audio is silent: {full}"
        assert 900 <= full["freq"] <= 1100, f"not the 1 kHz tone: {full}"
        # -18 dBFS peak is 0.126; leave room for a pan law, but not for a missing or doubled signal.
        assert 0.03 <= full["peak"] <= 0.25, f"level far from the source: {full}"

    with subtest("track gain reaches the engine: -12 dB"):
        xyn("track.set", {"trackId": TRACK, "gainDb": -12.0})
        quiet = capture("quiet")
        change = 20 * math.log10(quiet["peak"] / full["peak"])
        print(f"gain change {change:.2f} dB")
        assert abs(change + 12) <= 1.5, f"expected -12 dB, measured {change:.2f} dB"

    with subtest("muting the track silences it"):
        xyn("track.set", {"trackId": TRACK, "muted": True})
        muted = capture("muted")
        assert muted["rms"] < 0.001, f"muted track still sounds: {muted}"

    with subtest("a trimmed clip starts at its offset"):
        # One second at -6 dBFS, then four at -18 dBFS. Trimmed past the first second, only the
        # quiet part may sound: a clip read from the top of its file would peak near 0.5.
        as_dev(
            f"cd {PROJECTS} && sox -n -r 48000 -c 1 -b 24 loud.wav synth 1 sine 1000 vol 0.5"
            + " && sox -n -r 48000 -c 1 -b 24 soft.wav synth 4 sine 1000 vol 0.126"
            + " && sox loud.wav soft.wav two.wav && rm loud.wav soft.wav && chmod 644 two.wav"
        )
        two_sha = as_dev(f"sha256sum {PROJECTS}/two.wav").split()[0]
        two_frames = int(as_dev(f"soxi -s {PROJECTS}/two.wav").strip())
        assert two_frames == 240000, two_frames
        xyn("track.create", {"trackId": TRIMMED, "name": "Trimmed"})
        xyn("asset.register", {"sha256": two_sha, "path": "two.wav", "sampleRate": 48000, "frames": two_frames})
        xyn("audioClip.place", {
            "clipId": TRIM_CLIP, "trackId": TRIMMED, "assetSha256": two_sha,
            "startSample": 0, "offsetSamples": 48000, "lengthSamples": 192000,
        })
        trimmed = capture("trimmed")
        assert trimmed["rms"] > 0.01, f"trimmed clip is silent: {trimmed}"
        assert trimmed["peak"] <= 0.25, f"the part before the trim played: {trimmed}"

    with subtest("recording is refused, not faked"):
        xyn("track.set", {"trackId": TRACK, "arm": True})
        # A failed call exits non-zero and reports `CODE at revision N: message` on stderr.
        status, out = machine.execute(
            "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 sh -c "
            + shlex.quote("xyn call transport.record '{}' 2>&1")
        )
        print(status, out)
        assert status != 0 and out.startswith("xyn: UNSUPPORTED") and "recording" in out, out

    with subtest("a restarted service recovers the project into a fresh engine"):
        # SIGTERM saves the attached project; the new process reopens it and rebuilds the engine.
        as_dev("systemctl --user restart xynd")
        machine.wait_for_unit("xynd.service", "developer")
        model = json.loads(as_dev("xyn get"))["result"]
        assert CLIP in model["audioClips"] and TRIM_CLIP in model["audioClips"], model
        # The tone track is still muted, so only the trimmed clip may sound, at its level.
        again = capture("recovered")
        assert again["rms"] > 0.01, f"the recovered project is silent: {again}"
        assert again["peak"] <= 0.25, f"the recovered project plays the wrong part: {again}"
        assert abs(again["peak"] - trimmed["peak"]) <= 0.02, f"{again} vs {trimmed}"

    print(as_dev("journalctl --user -u xynd --no-pager"))
    machine.succeed(
        "cd /tmp && tar czf /tmp/evidence.tgz tone.wav quiet.wav muted.wav trimmed.wav recovered.wav *.log"
    )
    machine.copy_from_machine("/tmp/evidence.tgz")
  '';
}
