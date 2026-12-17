"""Render deterministic fixtures through xynd and the installed xyn-render."""

import hashlib
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time
import wave


AUDIO = "00000000-0000-4000-8000-000000000001"
CLIP = "00000000-0000-4000-8000-000000000002"
INSTRUMENT = "00000000-0000-4000-8000-000000000003"
PATTERN = "00000000-0000-4000-8000-000000000004"
PATTERN_CLIP = "00000000-0000-4000-8000-000000000005"


def frame(stream):
    size = struct.unpack(">I", stream.read(4))[0]
    return json.loads(stream.read(size))


def connect(path, route, args):
    peer = socket.socket(socket.AF_UNIX)
    peer.settimeout(10)
    peer.connect(str(path))
    data = json.dumps(
        {"apiVersion": 1, "requestId": str(time.monotonic_ns()),
         "command": route, "args": args}
    ).encode()
    peer.sendall(struct.pack(">I", len(data)) + data)
    return peer


def run(output):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        projects = root / "projects"
        projects.mkdir()
        source = projects / "tone.wav"
        with wave.open(str(source), "wb") as wav:
            wav.setparams((1, 2, 48000, 0, "NONE", ""))
            wav.writeframes(struct.pack("<4800h", *([512, -512] * 2400)))
        digest = hashlib.sha256(source.read_bytes()).hexdigest()
        socket_path = root / "xyn/control.sock"
        daemon = subprocess.Popen(
            [output / "xynd", "--projects", projects],
            env={**os.environ, "XDG_RUNTIME_DIR": str(root),
                 "XYN_RENDER_BIN": str(output / "xyn-render")},
        )
        try:
            until = time.monotonic() + 5
            while not socket_path.exists():
                assert daemon.poll() is None and time.monotonic() < until
                time.sleep(0.01)

            def call(route, **args):
                with connect(socket_path, route, args) as peer, peer.makefile("rb") as stream:
                    reply = frame(stream)
                assert reply["status"] == "applied", reply
                return reply

            with connect(socket_path, "events.subscribe", {"kinds": ["render"]}) as peer:
                with peer.makefile("rb") as stream:
                    assert frame(stream)["status"] == "applied"

                    def finished(identifier):
                        while True:
                            event = frame(stream)["payload"]
                            if event["jobId"] == identifier and event["phase"] in (
                                "cancelled", "completed", "failed"
                            ):
                                return event

                    call("track.create", trackId=AUDIO, name="Audio")
                    call("asset.register", sha256=digest, path="tone.wav",
                         sampleRate=48000, frames=4800)
                    call("audioClip.place", clipId=CLIP, trackId=AUDIO, assetSha256=digest,
                         startSample=0, offsetSamples=0, lengthSamples=4800)
                    for name in ("first", "second"):
                        job = call("render.export", path=name)["result"]["jobId"]
                        assert call("project.get")["result"]["tracks"][AUDIO]["name"] == "Audio"
                        result = finished(job)
                        assert result["phase"] == "completed", result
                    difference = (projects / "first/mix.wav").read_bytes()
                    assert difference == (projects / "second/mix.wav").read_bytes()
                    assert (projects / "first/mix.wav.json").exists()

                    call("track.create", trackId=INSTRUMENT, name="Sampler", kind="instrument")
                    call("pattern.create", patternId=PATTERN, name="Steps", lengthSteps=4)
                    call("pattern.setSteps", patternId=PATTERN, steps=[64, 0, 32, 0])
                    call("clip.place", clipId=PATTERN_CLIP, trackId=INSTRUMENT,
                         patternId=PATTERN, startTick=0)
                    unsupported = call("render.export", path="unsupported")["result"]["jobId"]
                    result = finished(unsupported)
                    assert result["error"]["code"] == "UNSUPPORTED", result
                    assert INSTRUMENT in result["error"]["message"], result
                    assert not (projects / "unsupported").exists()

                    stem = call("render.stems", path="stems", trackIds=[AUDIO, INSTRUMENT],
                                samplerAssets={INSTRUMENT: digest})["result"]["jobId"]
                    result = finished(stem)
                    assert result["phase"] == "completed", result
                    assert (projects / f"stems/{INSTRUMENT}.wav").exists()
                    assert (projects / f"stems/{AUDIO}.wav.json").exists()

                    call("loop.set", startTick=0, endTick=960 * 4 * 32, enabled=True)
                    job = call("render.export", path="cancelled", range="loop",
                               samplerAssets={INSTRUMENT: digest})["result"]["jobId"]
                    call("render.cancel", jobId=job)
                    assert finished(job)["phase"] == "cancelled"
                    assert not (projects / "cancelled").exists()
        finally:
            daemon.terminate()
            assert daemon.wait(timeout=5) == 0


if __name__ == "__main__":
    run(Path(sys.argv[1]).resolve())
    print("Offline mix, stems, typed refusal and cancel passed through xynd.")
