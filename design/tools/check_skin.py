#!/usr/bin/env python3
"""Check the sprite sheets of the small keys and the EQ handles against the files that describe them.

Usage:
    python3 design/tools/check_skin.py            # the sheets in design/assets/skin
    python3 design/tools/check_skin.py DIR        # the same sheets in another folder

Needs Pillow and numpy. No Blender.

The interface never looks at a sheet to find out what is in it. It reads the JSON file beside the sheet: how large
a cell is, which state each cell holds and, for the keys, which size. So a sheet that does not match its file shows
the wrong cap, or a cap cut in half, and nothing else would say so. For each sheet this asks:

  1. Is the picture as large as its file says, cells times cell size times scale?
  2. Does every part stay inside its cell? The outermost pixels of every cell must be fully clear, or a part
     or its shadow shows in the cell beside it.
  3. Is every part in the middle of its cell and as large as its file says? A key's size is its whole box,
     socket included. A handle's is its bead, and its socket lies one logical pixel outside that.
  4. Does every cell hold the state its place names? The middle of a part has to be near the colour token of its
     state. And where the tokens of two states differ, the two cells have to differ the same way: a dark cap
     comes out a little lighter than its token because of its sheen, but a raised cap still has to be lighter
     than a pressed one. Two states whose tokens are almost one colour cannot be told apart like this (an empty
     socket and a pressed cap); the tool says which pairs it left out.

Exits 1 if an answer is no.
"""
import json
import sys
from pathlib import Path

import numpy as np
from PIL import Image

REPO = Path(__file__).resolve().parents[2]
TOKENS = REPO / "design" / "tokens" / "xyn.tokens.json"
SHEETS = ("strip_keys", "eq_handles")
SOLID = 0.5      # a pixel belongs to a part if it is at least this opaque
SLACK = 1.5      # a part's edges may lie this many picture pixels from where the file puts them
NEAR = 40        # the middle of a part may be this far from its token, of 255: a lit bead is lighter than its token
APART = 10       # two states are told apart by colour only if their tokens differ by at least this, of 255


def token(path):
    node = json.loads(TOKENS.read_text(encoding="utf-8"))
    for key in path.split("."):
        node = node[key]
    return node["$value"]


def rgb(path):
    value = token(path).lstrip("#")
    return np.array([int(value[i:i + 2], 16) for i in (0, 2, 4)], float)


def main():
    folder = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else REPO / "design" / "assets" / "skin"
    failed = 0

    def check(name, ok, detail):
        nonlocal failed
        failed += not ok
        print(f"{'ok  ' if ok else 'FAIL'} {name}: {detail}")

    for sheet in SHEETS:
        meta = json.loads((folder / f"{sheet}@3x.json").read_text(encoding="utf-8"))
        picture = np.asarray(Image.open(folder / meta["image"]).convert("RGBA")).astype(float)
        scale, cell, states, colours = meta["scale"], meta["cell"], meta["states"], meta["tokens"]
        sizes = meta.get("sizes") or [meta["diameter"]]
        ring = 0 if "sizes" in meta else 1                     # how far the socket lies outside the size the file gives
        count, side = len(sizes) * len(states), round(cell * scale)

        # 1. The size of the picture.
        tall, wide = picture.shape[:2]
        fits = (wide, tall) == (count * side, side)
        check(f"{sheet}: the picture is as large as its file says", fits,
              f"{wide} x {tall} for {count} cells of {cell:g} at {scale}x" + ("" if fits else f", which should be {count * side} x {side}"))
        if not fits:
            continue

        cells = [picture[:, i * side:(i + 1) * side] for i in range(count)]
        named = [(size, state) for size in sizes for state in states]

        # 2. Nothing reaches the edge of a cell.
        over = []
        for (size, state), part in zip(named, cells):
            edge = max(part[0, :, 3].max(), part[-1, :, 3].max(), part[:, 0, 3].max(), part[:, -1, 3].max())
            if edge > 0:
                over.append(f"{state} at {size:g} ({edge / 255:.0%} opaque at the edge)")
        check(f"{sheet}: every part stays inside its cell", not over, "; ".join(over) or f"the outermost pixels of all {count} cells are clear")

        # 3. Every part is in the middle of its cell and as large as the file says, with its socket.
        off = []
        for (size, state), part in zip(named, cells):
            solid = part[:, :, 3] >= SOLID * 255
            columns = np.flatnonzero(solid.any(axis=0))
            want = ((cell - size) / 2 - ring) * scale, ((cell + size) / 2 + ring) * scale      # the socket's left and right edge
            if not len(columns) or abs(columns[0] - want[0]) > SLACK or abs(columns[-1] + 1 - want[1]) > SLACK:
                got = f"{columns[0]} to {columns[-1] + 1}" if len(columns) else "nothing"
                off.append(f"{state} at {size:g} spans {got} of {side}, not {want[0]:g} to {want[1]:g}")
        check(f"{sheet}: every part is centred and as large as its file says", not off,
              "; ".join(off[:3]) or f"each spans what its file says, to within {SLACK} picture pixels")

        # 4. Every cell holds the state its place names.
        wrong, furthest, shown = [], 0.0, {}
        for (size, state), part in zip(named, cells):
            reach = round(size * scale / 4)                      # the middle half of the part
            middle = part[side // 2 - reach:side // 2 + reach, side // 2 - reach:side // 2 + reach, :3].reshape(-1, 3)
            shown[size, state] = np.median(middle, axis=0)
            off_own = float(np.abs(shown[size, state] - rgb(colours[state])).max())
            furthest = max(furthest, off_own)
            if off_own > NEAR:
                wrong.append(f"{state} at {size:g} is {off_own:.0f} of 255 from its token")
        told, alike = 0, set()
        for size in sizes:
            for n, a in enumerate(states):
                for b in states[n + 1:]:
                    gap = rgb(colours[a]) - rgb(colours[b])
                    channel = int(np.abs(gap).argmax())
                    if abs(gap[channel]) < APART:
                        alike.add(f"{a} and {b}")
                        continue
                    told += 1
                    seen = shown[size, a][channel] - shown[size, b][channel]
                    if seen * np.sign(gap[channel]) < abs(gap[channel]) / 2:
                        wrong.append(f"at {size:g}, {a} and {b} differ by {seen:+.0f} where their tokens differ by {gap[channel]:+.0f}")
        check(f"{sheet}: every cell holds the state its place names", not wrong,
              "; ".join(wrong[:3]) or f"each part is within {furthest:.0f} of 255 of its token, and {told} pairs of states differ as their tokens do"
              + (f" ({', '.join(sorted(alike))} are too alike in colour to tell apart by it)" if alike else ""))

    print(f"{failed} check(s) failed" if failed else "all checks passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
