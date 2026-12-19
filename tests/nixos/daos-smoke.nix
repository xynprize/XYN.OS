# DAOS smoke test: the first end-to-end proof that XynOS makes sound (wiring plan, task C4).
#
# One tone goes through the whole chain: the `xyn` CLI sends Control API requests over the user's
# socket to `xynd` (the user service `xyn.apps.engineService` starts: Codex 2's daemon with the
# Maolan engine), the session validates and journals them, the Maolan adapter drives the
# engine, the engine plays through PipeWire's ALSA device into a null sink, and the test records
# that sink's monitor. Then the same clip is played 12 dB quieter and muted, to show that
# `track.set` reaches the engine audibly, and a clip trimmed into its source is checked to start
# at its offset. No microphone is opened until a track is armed. The test
# also checks that the audio thread runs real-time, and that a restarted service recovers the
# saved project into a fresh engine that plays it again. Two faults first seen in the VirtualBox
# VM follow: the sink vanishing mid-play (a stop must still answer, and the sound come back with
# the sink, without reopening the project), and the sink arriving after xynd starts, as at login
# (the service waits for it instead of failing). It also checks that Maolan's plug-in host finds
# and loads the Xyn Sampler by its CLAP ID, as instrument tracks will.
#
# Along the way it records the real PipeWire graph for the Trace tool's replay tests (wiring plan,
# task C6): the `pw-dump --monitor` stream of the whole run (the engine's stream, five recordings
# coming and going, the service restart), and `pw-top -b` and `pw-profiler -J` while the tone
# plays. They go into the evidence tarball, which CI keeps as the `daos-smoke-evidence` artifact.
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

    SINK_LISTED = (
        "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 pw-cli ls Node"
        + " | grep -q xyn-test-sink"
    )
    # The same sink as the configuration's, made by a client; linger keeps it after pw-cli exits.
    SINK_PROPS = (
        "{ factory.name=support.null-audio-sink node.name=xyn-test-sink"
        + ' node.description="Xyn test sink" media.class=Audio/Sink audio.position=[FL FR]'
        + " monitor.channel-volumes=true object.linger=true }"
    )

    def restore_sink(after):
        """Bring the test sink back `after` seconds from now, in the background."""
        as_dev(
            f"(sleep {after}; pw-cli create-node adapter {shlex.quote(SINK_PROPS)})"
            + " > /tmp/sink.log 2>&1 &"
        )

    def sink_ready():
        machine.wait_until_succeeds(SINK_LISTED, timeout=timedelta(seconds=60))
        sink = as_dev(
            "pw-dump | jq -r '.[] | select(.info.props[\"node.name\"] == \"xyn-test-sink\") | .id'"
        ).strip()
        as_dev(f"wpctl set-default {sink} && wpctl set-volume {sink} 1.0")

    def journal():
        return as_dev("journalctl --user -u xynd --no-pager")

    def stat_value(stats: str, label: str) -> float:
        match = re.search(label + r":\s+(\S+)", stats)
        assert match is not None, f"missing {label} in SoX output: {stats}"
        return float(match.group(1))

    def capture(name, alongside=None):
        """Record the sink monitor while the project plays from the start; return sox stats.

        `alongside` is a command started in the background once the project plays."""
        wav = f"/tmp/{name}.wav"
        as_dev(
            "pw-record --target xyn-test-sink -P stream.capture.sink=true "
            + f"--rate 48000 --channels 2 {wav} > /tmp/{name}.log 2>&1 & echo $! > /tmp/rec.pid"
        )
        machine.sleep(timedelta(seconds=2))
        xyn("transport.seek", {"tick": 0})
        xyn("transport.play", {})
        if alongside:
            as_dev(alongside)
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
        return {
            "rms": stat_value(stat, r"RMS\s+amplitude"),
            "peak": stat_value(stat, r"Maximum\s+amplitude"),
            "freq": stat_value(middle, r"Rough\s+frequency"),
        }

    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("default.target", "developer")
    as_dev("systemctl --user start pipewire.service wireplumber.service")
    machine.wait_for_unit("pipewire.service", "developer")
    machine.wait_for_unit("wireplumber.service", "developer")
    sink_ready()
    print(as_dev("wpctl status"))
    # The live graph for Trace: the initial dump, then every change until the end of the test.
    as_dev("pw-dump --monitor --no-colors > /tmp/pw-monitor.json 2> /tmp/pw-monitor.log & echo $! > /tmp/monitor.pid")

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

    with subtest("Maolan's plug-in host loads the Xyn Sampler by its CLAP ID"):
        # Maolan finds a CLAP by its ID by running its plug-in host's scan, which opens every
        # module in the search path and creates and initialises each plug-in in it. Run that
        # scan as the engine does, with xynd's own environment: instrument tracks load the
        # sampler by this ID. Playing notes through it is the adapter's (instrument tracks).
        pid = as_dev("systemctl --user show -p MainPID --value xynd").strip()
        env = dict(
            line.split("=", 1)
            for line in machine.succeed(f"tr '\\0' '\\n' < /proc/{pid}/environ").splitlines()
            if "=" in line
        )
        host = env["MAOLAN_PLUGIN_HOST"]
        assert "/run/current-system/sw/lib/clap" in env["CLAP_PATH"].split(":"), env
        scan = json.loads(as_dev(
            f"CLAP_PATH={shlex.quote(env['CLAP_PATH'])} {host} --scan --format clap --path --system"
        ))
        print(json.dumps(scan, indent=1))
        found = [p for p in scan["data"] if p["id"] == "org.xynos.sampler"]
        assert len(found) == 1, f"the Xyn Sampler is not in the engine's CLAP scan: {scan}"
        module = found[0]["path"].split("::")[0]
        assert module.startswith("/run/current-system/sw/lib/clap/"), found
        # The module scanned alone lists its ports: no audio input and one stereo output.
        alone = json.loads(as_dev(f"{host} --scan --format clap --path {shlex.quote(module)}"))
        print(json.dumps(alone, indent=1))
        plugins = alone["data"]["plugins"]
        assert [p["id"] for p in plugins] == ["org.xynos.sampler"], alone
        assert plugins[0]["audio_inputs"] == [], alone
        assert [o["channel_count"] for o in plugins[0]["audio_outputs"]] == [2], alone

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
        full = capture(
            "tone",
            # pw-profiler -J writes its JSON to stdout and ignores -o.
            alongside="pw-top -b -n 4 > /tmp/pw-top.txt 2>&1 & "
            + "timeout -s INT 5 pw-profiler -J -n 1000"
            + " > /tmp/pw-profiler.json-stream 2> /tmp/pw-profiler.log &",
        )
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

    with subtest("hard-left pan reaches the live stereo output"):
        xyn("track.set", {"trackId": TRACK, "pan": -1.0})
        capture("hard-left")
        left = stat_value(as_dev("sox /tmp/hard-left.wav -n remix 1 stat 2>&1"), r"Maximum\s+amplitude")
        right = stat_value(as_dev("sox /tmp/hard-left.wav -n remix 2 stat 2>&1"), r"Maximum\s+amplitude")
        assert left > 0.01 and right < 0.001, f"hard-left output: left={left} right={right}"
        change = 20 * math.log10(left / quiet["peak"])
        assert abs(change - 3.01) <= 1.5, f"hard left vs centred: {change:.2f} dB"
        xyn("track.set", {"trackId": TRACK, "pan": 0.0})

    with subtest("removing a stopped clip silences its next playback"):
        xyn("audioClip.remove", {"clipId": CLIP})
        model = json.loads(as_dev("xyn get"))["result"]
        assert CLIP not in model["audioClips"] and sha in model["assets"], model
        removed = capture("removed")
        assert removed["peak"] < 0.001, f"removed clip still sounds: {removed}"
        xyn("project.undo", {})
        restored = capture("restored")
        assert abs(restored["peak"] - quiet["peak"]) < 0.003, f"undo did not restore the clip: {restored}"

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

    with subtest("arming opens the input; a take is placed, or recording is refused, not faked"):
        # No microphone is open until a track is armed; then a fresh engine opens the device's
        # capture side (PipeWire's default source), or stays silent if there is none.
        xyn("track.set", {"trackId": TRACK, "arm": True})
        before = len(json.loads(as_dev("xyn get"))["result"]["audioClips"])
        # A failed call exits non-zero and reports `CODE at revision N: message` on stderr.
        status, out = machine.execute(
            "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 sh -c "
            + shlex.quote("xyn call transport.record '{}' 2>&1")
        )
        print(status, out)
        if status == 0:
            machine.sleep(1)
            xyn("transport.stop", {})
            clips = json.loads(as_dev("xyn get"))["result"]["audioClips"]
            assert len(clips) == before + 1, clips
            # One undo takes the take off again, so the later checks see the project as it was.
            xyn("project.undo", {})
        else:
            assert out.startswith("xyn: UNSUPPORTED") and "no audio input" in out, out
        xyn("track.set", {"trackId": TRACK, "arm": False})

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

    with subtest("losing the sound device mid-play does not wedge the engine"):
        # With its sink gone, the engine's audio cycle never ends, and Maolan holds Stop until it
        # does. The adapter sees that, moves the project to a fresh engine that waits for a
        # device, and reports it stopped where it was. Before, every later call was refused
        # until the project was reopened.
        xyn("transport.seek", {"tick": 0})
        xyn("transport.play", {})
        machine.sleep(timedelta(seconds=1))
        as_dev("pw-cli destroy xyn-test-sink")
        machine.sleep(timedelta(seconds=1))
        # Back once the stuck stop has been noticed, so the fresh engine has to wait for it.
        restore_sink(after=3)
        # PipeWire can take a few seconds to settle after the sink goes, longer than the CLI's 3 s
        # wait for an answer, so this first stop may report a timeout on the client side.
        status, out = machine.execute(
            "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 sh -c "
            + shlex.quote("xyn call transport.stop '{}' 2>&1"),
            timeout=60,
        )
        print("stop with the sink gone:", status, out)
        assert "reopen the project" not in out, out
        sink_ready()
        machine.wait_until_succeeds(
            "runuser -u developer -- env XDG_RUNTIME_DIR=/run/user/1000 sh -c "
            + shlex.quote(
                "xyn call transport.stop '{}' | jq -e '.status == \"applied\" and .result.mode == \"stopped\"'"
            ),
            timeout=timedelta(seconds=30),
        )
        log = journal()
        assert "held behind an audio cycle that does not end" in log, log
        assert "a fresh engine holds the project" in log, log
        back = capture("device-back")
        assert back["rms"] > 0.01, f"no sound after the sink came back: {back}"
        assert abs(back["peak"] - trimmed["peak"]) <= 0.02, f"{back} vs {trimmed}"

    with subtest("the service waits for a sound device that comes after it, as at login"):
        # WirePlumber adds the sound card a moment after the user services start; until then
        # the `pipewire` PCM refuses its parameters. xynd used to fail once and be restarted.
        restarts = as_dev("systemctl --user show -p NRestarts --value xynd").strip()
        retries = journal().count("audio device not ready; retrying")
        as_dev("systemctl --user stop xynd")
        as_dev("pw-cli destroy xyn-test-sink")
        machine.wait_until_fails(SINK_LISTED, timeout=timedelta(seconds=30))
        as_dev("systemctl --user start --no-block xynd")
        restore_sink(after=3)
        machine.wait_for_unit("xynd.service", "developer")
        sink_ready()
        assert as_dev("systemctl --user show -p NRestarts --value xynd").strip() == restarts
        assert journal().count("audio device not ready; retrying") > retries, journal()
        late = capture("device-late")
        assert late["rms"] > 0.01, f"no sound from the late device: {late}"
        assert abs(late["peak"] - trimmed["peak"]) <= 0.02, f"{late} vs {trimmed}"

    print(journal())
    as_dev("kill -INT $(cat /tmp/monitor.pid)")
    machine.wait_until_fails("kill -0 $(cat /tmp/monitor.pid)", timeout=timedelta(seconds=30))
    # Both should have exited on their own; the driver runs commands with `set -e`.
    machine.succeed("pkill -INT -x pw-top || true; pkill -INT -x pw-profiler || true")
    print(machine.succeed("cd /tmp && ls -l pw-* && cat pw-monitor.log pw-profiler.log"))
    # The recordings are a by-product for Trace; only an empty monitor stream fails the test.
    machine.succeed("grep -q 'PipeWire:Interface:Node' /tmp/pw-monitor.json")
    machine.succeed(
        "cd /tmp && tar czf /tmp/evidence.tgz tone.wav quiet.wav hard-left.wav muted.wav trimmed.wav recovered.wav"
        + " device-back.wav device-late.wav"
        + " *.log pw-*.json* pw-top.txt"
    )
    # The PipeWire recordings again, in the log, for tools that can read CI logs but not
    # artifacts: base64 of a tar.gz between the two marker lines.
    print("BEGIN pipewire-recordings.tgz.b64")
    print(machine.succeed("cd /tmp && tar czf - pw-*.json* pw-top.txt | base64 -w 76"))
    print("END pipewire-recordings.tgz.b64")
    machine.copy_from_machine("/tmp/evidence.tgz")
  '';
}
