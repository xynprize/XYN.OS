"""Render one octave of the piano-roll keyboard, seen from above, as a sprite that tiles vertically.

    blender --background --python design/blender/key_sprites.py -- --scale 3 --out design/assets/skin

The keyboard lies on its side: C at the bottom, B at the top, keys pointing right. The sprite is
size.pianoRoll.keys wide and twelve rows (size.pianoRoll.row) tall. Black keys sit exactly on their
rows, so the picture lines up with the note grid. The interface draws key names and the lit state on top.
Writes keys@<scale>x.png and keys@<scale>x.json into --out.
"""
import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import xyn_common as xyn  # noqa: E402

BLACK_ROWS = (1, 3, 6, 8, 10)
BLACK_LENGTH = 0.62  # of the key column width
OVERHANG = 8.0  # keys run past the left edge so their back ends are never seen


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scale", type=int, default=3, help="pixel density multiplier")
    args = xyn.script_args(parser)
    if args.scale < 1:
        parser.error("--scale must be at least 1")

    width, row = xyn.px("size.pianoRoll.keys"), xyn.px("size.pianoRoll.row")
    octave = 12 * row
    scene, _ = xyn.sprite_sheet(args, width, octave, 1, args.scale, ambient=0.14, key=2.7, edge=1.6)

    bed = xyn.rounded_box("bed", width + 40, octave + 40, 0.2, 0.5)
    bed.data.materials.append(xyn.black("bed"))
    white = xyn.material("white", xyn.colour("color.key.white"), roughness=0.35)
    black = xyn.material("black", xyn.colour("color.key.black", gain=0.8), roughness=0.3, specular=0.16)

    # White keys: C D E share the lower five rows, F G A B the upper seven.
    edges = [i * 5 * row / 3 for i in range(3)] + [5 * row + i * 7 * row / 4 for i in range(5)]
    for lo, hi in zip(edges, edges[1:]):
        key = xyn.rounded_box("white", width + OVERHANG, hi - lo - 0.8, 3.0, 1.2, rim=0.7,
                              location=(-OVERHANG / 2, (lo + hi) / 2 - octave / 2, 0.2))
        key.data.materials.append(white)
    length = width * BLACK_LENGTH
    for r in BLACK_ROWS:
        key = xyn.rounded_box("black", length + OVERHANG, row - 3.0, 6.0, 1.4, rim=1.0,
                              location=(-width / 2 + length / 2 - OVERHANG / 2, (r + 0.5) * row - octave / 2, 0.2))
        key.data.materials.append(black)

    out = xyn.render_to(scene, args.out / f"keys@{args.scale}x.png")
    xyn.write_meta(args.out / f"keys@{args.scale}x.json", image=out.name, scale=args.scale, width=width,
                   rowHeight=row, rows=12, bottomNote="C", blackRows=list(BLACK_ROWS), blackLength=BLACK_LENGTH)
    print(f"[xyn] wrote {out}")


if __name__ == "__main__":
    main()
