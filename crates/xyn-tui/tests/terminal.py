"""Run with: python3 crates/xyn-tui/tests/terminal.py target/debug/xyn-tui."""

import fcntl
import json
import os
from pathlib import Path
import pty
import select
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time


def reply(connection, command, result):
    stream = connection.makefile("rb")
    with stream:
        size = struct.unpack(">I", stream.read(4))[0]
        request = json.loads(stream.read(size))
        assert request["command"] == command
        response = json.dumps({
            "requestId": request["requestId"], "status": "applied",
            "revision": 0, "result": result,
        }).encode()
        connection.sendall(struct.pack(">I", len(response)) + response)


def serve(listener, disconnect=None):
    with listener.accept()[0] as events:
        reply(events, "events.subscribe", {"sequence": 0})
        with listener.accept()[0] as snapshot:
            reply(snapshot, "project.get", {"tracks": {}, "patterns": {
                "pattern": {"name": "Verse", "steps": [100, 0], "notes": []},
            }})
        if disconnect is None:
            events.settimeout(5)
            assert events.recv(1) == b""
        else:
            assert disconnect.wait(5)


MIXER_CONTROLS = [
    (b"o", "solo", True, b"Solo on"),
    (b"l", "pan", 0.1, b"Pan +0.1"),
    (b"p", "phaseInvert", True, b"Phase on"),
    (b"v", "swapLR", True, b"Swap on"),
    (b"b", "stereoSeparation", -0.1, b"Separation -0.1"),
    (b"f", "fxOff", True, b"FX off"),
]


def serve_controls(listener, entered, release):
    def frame(peer, payload):
        data = json.dumps(payload).encode()
        peer.sendall(struct.pack(">I", len(data)) + data)

    track = {"name": "Fixture", "kind": "audio", "gainDb": 0, "armed": False,
             "effectChain": [], "effects": {}}
    with listener.accept()[0] as events:
        reply(events, "events.subscribe", {"sequence": 0})
        with listener.accept()[0] as snapshot:
            reply(snapshot, "project.get", {"tracks": {"fixture": track}})
        frame(events, {"type": "engine", "revision": 0, "sequence": 1,
                       "payload": {"status": "degraded", "reason": "Fixture clock"}})
        frame(events, {"type": "meters", "revision": 0, "sequence": 1,
                       "payload": {"tracks": {"fixture": {"channels": [{"samplePeak": 0.5}]}}}})
        for index, (_, key, value, _) in enumerate(MIXER_CONTROLS):
            with listener.accept()[0] as edit:
                with edit.makefile("rb") as stream:
                    size = struct.unpack(">I", stream.read(4))[0]
                    request = json.loads(stream.read(size))
                assert request["command"] == "track.set" and request["expectedRevision"] == index
                assert request["args"]["trackId"] == "fixture"
                actual = request["args"][key]
                assert abs(actual - value) < 0.00001
                if index == 0:
                    entered.set()
                    assert release.wait(5)
                track[key] = actual
                frame(edit, {"requestId": request["requestId"], "status": "applied",
                             "revision": index + 1})
            with listener.accept()[0] as snapshot:
                with snapshot.makefile("rb") as stream:
                    size = struct.unpack(">I", stream.read(4))[0]
                    request = json.loads(stream.read(size))
                payload = {"tracks": {"fixture": track},
                           "engineStatus": {"status": "degraded", "reason": "Fixture clock"}}
                frame(snapshot, {"requestId": request["requestId"], "status": "applied",
                                 "revision": index + 1, "result": payload})
        events.settimeout(5)
        assert events.recv(1) == b""


def set_size(slave, rows, columns):
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))


def check(binary, path, exit_key, resize=False, disconnect=None, controls=None):
    master, slave = pty.openpty()
    set_size(slave, 24, 80)
    before = termios.tcgetattr(slave)
    process = subprocess.Popen(
        [binary, "--socket", path], stdin=slave, stdout=slave, stderr=slave,
        env={**os.environ, "TERM": "xterm"},
    )
    received = bytearray()

    def expect(marker):
        deadline = time.monotonic() + 5
        while marker not in received:
            assert select.select([master], [], [], max(0, deadline - time.monotonic()))[0], received
            received.extend(os.read(master, 4096))

    try:
        if exit_key is not None or disconnect is not None:
            expect(b"Xyn Mixer")
            assert not termios.tcgetattr(slave)[3] & termios.ICANON
            if resize:
                received.clear()
                set_size(slave, 12, 60)
                os.kill(process.pid, signal.SIGWINCH)
                expect(b"Xyn Mixer")
            if resize:
                os.write(master, b"\t")
                expect(b"Step grid")
                os.write(master, b"\t")
                expect(b"Notes")
            if controls is not None:
                entered, release = controls
                expect(b"Engine degraded")
                expect(b"Peak -6.0 dBFS")
                for index, (key, _, _, marker) in enumerate(MIXER_CONTROLS):
                    received.clear()
                    os.write(master, key)
                    if index == 0:
                        assert entered.wait(5)
                        while select.select([master], [], [], 0.05)[0]:
                            received.extend(os.read(master, 4096))
                        assert b"Solo on" not in received
                        release.set()
                    expect(marker)
            if disconnect is None:
                os.write(master, exit_key)
            else:
                disconnect.set()
        assert process.wait(timeout=5) == (1 if exit_key is None else 0)
        expect(b"\x1b[?1049l")
        assert termios.tcgetattr(slave) == before
    finally:
        if process.poll() is None:
            process.kill()
            process.wait()
        os.close(master)
        os.close(slave)


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory() as directory:
        for number, (key, resize) in enumerate([(b"q", False), (b"\x03", False), (b"q", True)]):
            path = str(Path(directory) / f"control-{number}.sock")
            with socket.socket(socket.AF_UNIX) as listener:
                listener.bind(path)
                listener.listen()
                thread = threading.Thread(target=serve, args=(listener,), daemon=True)
                thread.start()
                check(binary, path, key, resize)
                thread.join(timeout=5)
                assert not thread.is_alive()
        check(binary, Path(directory) / "absent.sock", None)
        path = str(Path(directory) / "disconnect.sock")
        with socket.socket(socket.AF_UNIX) as listener:
            listener.bind(path)
            listener.listen()
            disconnect = threading.Event()
            thread = threading.Thread(target=serve, args=(listener, disconnect), daemon=True)
            thread.start()
            check(binary, path, None, disconnect=disconnect)
            thread.join(timeout=5)
            assert not thread.is_alive()
        path = str(Path(directory) / "controls.sock")
        with socket.socket(socket.AF_UNIX) as listener:
            listener.bind(path)
            listener.listen()
            entered = threading.Event()
            release = threading.Event()
            thread = threading.Thread(target=serve_controls, args=(listener, entered, release), daemon=True)
            thread.start()
            check(binary, path, b"q", controls=(entered, release))
            thread.join(timeout=5)
            assert not thread.is_alive()
    print("Terminal restored after quit, Ctrl-C, resize, connection failure and active connection loss.")
