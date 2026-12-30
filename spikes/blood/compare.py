"""Run only against a new, disposable NullEngine daemon."""
import json
import os
from pathlib import Path
import select
import socket
import statistics
import subprocess
import sys
import tempfile
import time
from contextlib import ExitStack


def line(proc):
    if not select.select([proc.stdout], [], [], 3)[0]:
        raise TimeoutError("no frame from observer")
    return json.loads(proc.stdout.readline())


def sample(proc):
    root = Path(f"/proc/{proc.pid}")
    memory = dict(row.split()[:2] for row in (root / "smaps_rollup").read_text().splitlines()[1:])
    return int(memory["Pss:"]), int(memory["Rss:"]), int((root / "schedstat").read_text().split()[0])


def check_framing(client):
    with tempfile.TemporaryDirectory() as tmp, socket.socket(socket.AF_UNIX) as listener:
        listener.settimeout(3)
        listener.bind(str(Path(tmp) / "control.sock"))
        listener.listen()
        for size in (0, 8193, 4):
            with subprocess.Popen([client], cwd=tmp, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE) as proc:
                try:
                    with listener.accept()[0] as peer:
                        peer.settimeout(3)
                        with peer.makefile("rb") as reader:
                            length = int.from_bytes(reader.read(4), "big")
                            request = json.loads(reader.read(length))
                            assert request["command"] == "events.subscribe"
                            assert request["args"]["kinds"] == ["transport", "engine"]
                            peer.sendall(size.to_bytes(4, "big"))
                            if size == 4:
                                peer.sendall(b"{}")
                                peer.shutdown(socket.SHUT_WR)
                            assert proc.wait(timeout=3) > 0 and not proc.stdout.read()
                finally:
                    proc.kill()


def compare(runtime, clients):
    directory = runtime / "xyn"
    path = directory / "control.sock"
    for _ in range(300):
        if path.exists():
            break
        time.sleep(.01)
    starts = {client: [] for client in clients}
    for i in range(32):
        for client in clients[::(-1 if i % 2 else 1)]:
            start = time.perf_counter_ns()
            with subprocess.Popen([client], cwd=directory, stdout=subprocess.PIPE) as proc:
                try:
                    ack = line(proc)
                    elapsed = (time.perf_counter_ns() - start) / 1e6
                    assert ack["status"] == "applied" and ack["requestId"] == "watch", ack
                    if i >= 2:
                        starts[client].append(elapsed)
                finally:
                    proc.terminate()
    with ExitStack() as stack:
        watches = []
        for client in clients:
            proc = stack.enter_context(subprocess.Popen([client], cwd=directory, stdout=subprocess.PIPE))
            stack.callback(proc.terminate)
            ack = line(proc)
            watches.append(proc)
        time.sleep(1)
        before = list(map(sample, watches))
        start = time.monotonic()
        time.sleep(15)
        after = list(map(sample, watches))
        duration = time.monotonic() - start
        for client, (_, _, cpu), (pss, rss, end) in zip(clients, before, after):
            print(client.name, client.stat().st_size, "bytes", statistics.median(starts[client]),
                  "ms", pss, "KiB PSS", rss, "KiB RSS", (end-cpu)/1e7/duration, "% CPU")
        with socket.socket(socket.AF_UNIX) as sock:
            sock.connect(str(path))
            msg = json.dumps(dict(apiVersion=1, requestId="fixture", command="transport.seek",
                                  expectedRevision=ack["revision"], args={"tick": 960})).encode()
            sock.sendall(len(msg).to_bytes(4, "big") + msg)
            events = list(map(line, watches))
            assert events[0] == events[1] and events[0]["type"] == "transport", events
            print(events[0])


if __name__ == "__main__":
    _, daemon, blood, rust = sys.argv
    for binary in (blood, rust):
        check_framing(Path(binary).resolve())
    print("both clients rejected empty, oversized and truncated frames")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "projects").mkdir()
        with subprocess.Popen([daemon, "--projects", root / "projects"],
                              env={"HOME": tmp, "XDG_RUNTIME_DIR": tmp}) as server:
            try:
                compare(root, [Path(blood).resolve(), Path(rust).resolve()])
            finally:
                server.terminate()
