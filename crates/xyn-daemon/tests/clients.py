"""Check the built xynd, xyn and xyn-tui against one real native socket."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "xyn-tui/tests"))
from terminal import check


def smoke(output):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        socket = root / "xyn/control.sock"
        daemon = subprocess.Popen(
            [output / "xynd", "--projects", root / "projects"],
            env={**os.environ, "XDG_RUNTIME_DIR": str(root)},
        )
        try:
            until = time.monotonic() + 5
            while not socket.exists():
                assert daemon.poll() is None
                assert time.monotonic() < until, "xynd did not bind"
                time.sleep(0.01)

            def call(*args):
                return json.loads(subprocess.check_output(
                    [output / "xyn", "--socket", socket, *args], timeout=5
                ))

            track_id = "00000000-0000-4000-8000-000000000001"
            created = call("call", "track.create", json.dumps({"trackId": track_id, "name": "Drums"}))
            assert created["status"] == "applied"
            assert call("get")["result"]["tracks"][track_id]["name"] == "Drums"
            check(output / "xyn-tui", socket, b"q", resize=True)
        finally:
            daemon.terminate()
            daemon.wait(timeout=5)


if __name__ == "__main__":
    smoke(Path(sys.argv[1]).resolve())
    print("xyn and xyn-tui used the same live xynd socket.")
