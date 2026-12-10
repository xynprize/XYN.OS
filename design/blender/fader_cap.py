"""Render the mixer fader cap as a single transparent sprite.

    blender --background --python design/blender/fader_cap.py -- --scale 3 --out design/assets/skin

A console-style cap in satin metal: two finger ridges and an index line across the middle in color.cap.index.
Drawn at the token size (size.fader.capWidth x capHeight) times --scale, with PAD logical pixels of
margin for the shadow.
Writes fader_cap@<scale>x.png and fader_cap@<scale>x.json into --out.
"""
import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import xyn_common as xyn  # noqa: E402

PAD = 5
# Metal takes its brightness from what it reflects; this brings the cap face back to its token.
METAL_GAIN = 0.7


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scale", type=int, default=3, help="pixel density multiplier")
    args = xyn.script_args(parser)
    if args.scale < 1:
        parser.error("--scale must be at least 1")

    w, h = xyn.px("size.fader.capWidth"), xyn.px("size.fader.capHeight")
    scene, centre = xyn.sprite_sheet(args, w + 2 * PAD, h + 2 * PAD, 1, args.scale)

    xyn.socket("socket", w, h, 2.5)
    metal = xyn.material("cap", xyn.colour("color.cap.metal", gain=METAL_GAIN), metallic=0.85, roughness=0.38, crown=0.5)
    xyn.rounded_box("body", w, h, 4.4, 2.5, rim=1.5).data.materials.append(metal)
    # Two finger ridges, each its own little block so the edge light draws a line along its top.
    ridge_h = h * 0.27
    for side in (1, -1):
        y = side * (h / 2 - ridge_h / 2 - 2.0)
        ridge = xyn.rounded_box("ridge", w - 4, ridge_h, 1.6, 1.6, rim=0.9, location=(0, y, 4.2))
        ridge.data.materials.append(metal)
    index = xyn.rounded_box("index", w - 2, 2.0, 0.1, 0.8, location=(0, 0, 4.36))
    index.data.materials.append(xyn.material("index", xyn.colour("color.cap.index"), roughness=1.0, specular=0.0))

    out = xyn.render_to(scene, args.out / f"fader_cap@{args.scale}x.png", alpha_floor=0.05)
    xyn.write_meta(args.out / f"fader_cap@{args.scale}x.json", image=out.name, scale=args.scale,
                   capWidth=w, capHeight=h, padding=PAD)
    print(f"[xyn] wrote {out}")


if __name__ == "__main__":
    main()
