#!/usr/bin/env python3
"""Check that the relief of the hand and coins, seen from straight above, is the founder's drawing.

design/blender/hand_relief.py gives every traced shape of the drawing a height and nothing else. If that
is true, the relief looked at from straight above with no light on it is
design/brand/hand-coins-on-dark.svg again. The script's `flat` view renders exactly that, four times the
drawing's size, and this tool lays it over CairoSVG's rendering of the SVG file.

Usage:
    python3 design/tools/check_hand_relief.py             # renders the flat view first, then compares
    python3 design/tools/check_hand_relief.py flat.png    # compares a flat view rendered earlier

Needs Pillow, numpy and CairoSVG. To render the flat view it also needs Blender: either this Python has
the `bpy` module, or `blender` is on the PATH. With neither it exits 2 and says the check did not run.

It asks four questions:

  1. Did the script build the relief? It stops by itself if the triangles of a layer do not cover the
     area that layer's outlines enclose, to within half a square pixel, if any gold or bronze lies on
     none of the three coins, or if a coin shows less than half of its rim where it is said to lie on
     another. Its report is shown.
  2. Does every part show its own colour? Three pixels or more inside any flat colour of the drawing, the
     render must be that colour exactly. A part at the wrong height hides its neighbour or is hidden by
     it, and either one changes a colour well inside a shape.
  3. Do the edges fall in the same places? The two programs smooth an edge in slightly different ways,
     so single pixels along an edge differ a little. No pixel may be far off, and no patch of two pixels
     by two may be off in all four: a shape that is out of place, hidden or missing differs over a patch.
  4. Is it close overall? The mean difference must stay small.

Exits 1 if the render fails or a comparison falls outside its limit.
"""
import importlib.util
import io
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import cairosvg
import numpy as np
from PIL import Image

REPO = Path(__file__).resolve().parents[2]
SCRIPT = REPO / "design" / "blender" / "hand_relief.py"
DRAWING = REPO / "design" / "brand" / "hand-coins-on-dark.svg"
TOKENS = REPO / "design" / "tokens" / "xyn.tokens.json"
GROUND = "color.bg.well"    # the token the script gives the plate under the relief

SAMPLES = 16                # the limits below were set at this many samples per pixel
# Limits, set a little outside what the relief reached (50, 10 and 0.094).
FAR_OFF = 64                # no pixel may differ from the drawing by more than this, of 255
PATCH_OFF = 16              # no patch of 2 x 2 pixels may differ by more than this in all four
MOST_MEAN = 0.15            # mean difference from the drawing, of 255
INSIDE = 3                  # pixels inside a flat colour before the render must match it exactly


def render(folder):
    """Run the script's flat view into `folder`. Returns (picture path or None, the script's report, what went wrong)."""
    tail = ["--", "--view", "flat", "--samples", str(SAMPLES), "--cpu", "--out", str(folder)]
    if importlib.util.find_spec("bpy"):
        command = [sys.executable, str(SCRIPT)] + tail
    elif shutil.which("blender"):
        command = [shutil.which("blender"), "--background", "--python-exit-code", "1", "--python", str(SCRIPT)] + tail
    else:
        print("NOT RUN: this Python has no bpy module and there is no blender on the PATH, so the flat view cannot be rendered.")
        print("         Render it where Blender is and pass the picture: python3 design/tools/check_hand_relief.py flat.png")
        sys.exit(2)
    ran = subprocess.run(command, capture_output=True, text=True, stdin=subprocess.DEVNULL)
    report = [line[6:] for line in ran.stdout.splitlines() if line.startswith("[xyn] ") and "wrote" not in line and "rendering" not in line]
    picture = Path(folder) / "hand_relief_flat.png"
    if ran.returncode != 0 or not picture.exists():
        last = [line for line in (ran.stdout + ran.stderr).splitlines() if line.strip()][-1:]
        return None, report, last[0] if last else f"exit code {ran.returncode}"
    return picture, report, ""


def inside(mask, by):
    """The pixels of `mask` with at least `by` pixels of it on every side."""
    out = mask
    for _ in range(by):
        inner = np.zeros_like(out)
        inner[1:-1, 1:-1] = out[1:-1, 1:-1] & out[:-2, 1:-1] & out[2:, 1:-1] & out[1:-1, :-2] & out[1:-1, 2:]
        out = inner
    return out


def main():
    if len(sys.argv) > 2 or (len(sys.argv) == 2 and sys.argv[1].startswith("-")):
        sys.exit(__doc__)
    failed = []

    def check(name, ok, detail):
        print(f"{'ok  ' if ok else 'FAIL'} {name}: {detail}")
        if not ok:
            failed.append(name)

    with tempfile.TemporaryDirectory() as folder:
        if len(sys.argv) == 2:
            picture, report = Path(sys.argv[1]), []
            print(f"     comparing {picture}, rendered earlier; the script's own report is not checked")
        else:
            picture, report, wrong = render(folder)
            check("the script builds the relief and renders it from above", picture is not None, wrong or f"{SAMPLES} samples a pixel")
            for line in report:
                print(f"     {line}")
            if picture is None:
                print("1 check(s) failed")
                sys.exit(1)
        flat = np.asarray(Image.open(picture).convert("RGB")).astype(int)

    text = DRAWING.read_text(encoding="utf-8")
    width, height = (float(v) for v in re.search(r'viewBox="0 0 ([\d.]+) ([\d.]+)"', text).groups())
    times = flat.shape[1] / width
    check("the render is the drawing's shape", times == int(times) and times >= 1 and flat.shape[0] == height * times,
          f"{flat.shape[1]} x {flat.shape[0]} for a drawing of {width:g} x {height:g}")
    if failed:
        print(f"{len(failed)} check(s) failed")
        sys.exit(1)

    node = json.loads(TOKENS.read_text(encoding="utf-8"))
    for key in GROUND.split("."):
        node = node[key]
    ground = node["$value"]
    png = cairosvg.svg2png(bytestring=text.encode(), output_width=flat.shape[1], output_height=flat.shape[0], background_color=ground)
    drawn = np.asarray(Image.open(io.BytesIO(png)).convert("RGB")).astype(int)
    off = np.abs(flat - drawn).max(axis=2)

    colours = {"ground": ground, **dict(re.findall(r'<path id="([a-z-]+)" fill="(#[0-9A-Fa-f]{6})"', text))}
    wrong, counted = [], 0
    for name, code in colours.items():
        rgb = [int(code[i:i + 2], 16) for i in (1, 3, 5)]
        deep = inside((drawn == rgb).all(axis=2), INSIDE)
        counted += int(deep.sum())
        if not deep.any():
            wrong.append(f"{name} has no pixel {INSIDE} inside it")
        elif off[deep].max() > 0:
            wrong.append(f"{name}: {int((off[deep] > 0).sum()):,} of {int(deep.sum()):,} pixels differ, by up to {int(off[deep].max())}")
    check("every part shows its own colour", not wrong and len(colours) == 6,
          "; ".join(wrong) or f"{counted:,} pixels lie {INSIDE} or more inside one of the {len(colours)} flat colours, and all are exact")

    worst = np.unravel_index(off.argmax(), off.shape)
    check("no pixel is far off", off.max() <= FAR_OFF,
          f"the furthest is {int(off.max())} of 255, at ({worst[1] / times:.1f}, {worst[0] / times:.1f}) of the drawing; "
          f"{int((off > FAR_OFF).sum()):,} pixels are over {FAR_OFF}")
    patch = np.minimum(np.minimum(off[:-1, :-1], off[1:, :-1]), np.minimum(off[:-1, 1:], off[1:, 1:]))
    worst = np.unravel_index(patch.argmax(), patch.shape)
    check("no patch of 2 x 2 pixels is off", patch.max() <= PATCH_OFF,
          f"the worst is off by {int(patch.max())} or more in all four, at ({worst[1] / times:.1f}, {worst[0] / times:.1f}) of the drawing; "
          f"{int((patch > PATCH_OFF).sum()):,} patches are over {PATCH_OFF}")
    mean = float(np.abs(flat - drawn).mean())
    check("close overall", mean <= MOST_MEAN, f"mean difference {mean:.3f} of 255")

    print(f"{len(failed)} check(s) failed" if failed else "all checks passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
