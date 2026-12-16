"""Render the handles of an EQ curve as one sprite sheet.

    blender --background --python design/blender/eq_handle_sprites.py -- --scale 3 --out design/assets/skin

A handle marks one band on the curve. It is a glossy bead of size.eqHandle in the band's colour, in a black
socket one logical pixel wide. It is not a light: a light is a lens in a wide dark bezel and says on or off.

Four cells, left to right: the three band colours the mixer panel uses, then a band that is switched off.
Writes eq_handles@<scale>x.png and eq_handles@<scale>x.json into --out.
"""
import argparse
import sys
from pathlib import Path

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))
import xyn_common as xyn  # noqa: E402

PAD = 3
# state: (colour token, emission). A lit bead holds its colour on the dark display; a band switched off does not glow.
STATES = {
    "accent": ("color.accent.base", 0.55),
    "select": ("color.select.base", 0.55),
    "info": ("color.state.info", 0.55),
    "off": ("color.text.muted", 0.0),
}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scale", type=int, default=3, help="pixel density multiplier")
    args = xyn.script_args(parser)
    if args.scale < 1:
        parser.error("--scale must be at least 1")

    d = xyn.px("size.eqHandle")
    cell = d + 2 * PAD
    scene, centre = xyn.sprite_sheet(args, cell, cell, len(STATES), args.scale)
    # No noise filter. On a sheet this small it left one pixel of the empty top right corner 14% opaque, and at
    # 192 samples the beads are as close to a render of 768 samples without the filter as with it.
    scene.cycles.use_denoising = False

    for i, (state, (token, emission)) in enumerate(STATES.items()):
        xyn.round_socket(state + "Socket", d / 2, location=(centre(i), 0, 0))
        bpy.ops.mesh.primitive_uv_sphere_add(segments=48, ring_count=24, radius=d / 2, location=(centre(i), 0, 0.2))
        bead = xyn.smooth(bpy.context.object)
        bead.name = state
        bead.scale = (1, 1, 0.6)
        bead.data.materials.append(xyn.material(state, xyn.colour(token), roughness=0.25, emission=emission, coat=0.6))

    out = xyn.render_to(scene, args.out / f"eq_handles@{args.scale}x.png", alpha_floor=0.05)
    xyn.write_meta(args.out / f"eq_handles@{args.scale}x.json", image=out.name, scale=args.scale, cell=cell,
                   padding=PAD, diameter=d, states=list(STATES), tokens={state: values[0] for state, values in STATES.items()})
    print(f"[xyn] wrote {out}")


if __name__ == "__main__":
    main()
