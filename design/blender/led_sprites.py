"""Render the small status light as one sprite sheet.

    blender --background --python design/blender/led_sprites.py -- --scale 3 --out design/assets/skin

Four cells, left to right: off, on, solo, record. A domed lens in a dark bezel, size.led across,
with PAD logical pixels of margin. Writes leds@<scale>x.png and leds@<scale>x.json into --out.
"""
import argparse
import sys
from pathlib import Path

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))
import xyn_common as xyn  # noqa: E402

PAD = 3
STATES = {"off": None, "on": "color.state.play", "solo": "color.state.solo", "record": "color.state.record"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scale", type=int, default=3, help="pixel density multiplier")
    args = xyn.script_args(parser)
    if args.scale < 1:
        parser.error("--scale must be at least 1")

    d = xyn.px("size.led")
    cell = d + 2 * PAD
    scene, centre = xyn.sprite_sheet(args, cell, cell, len(STATES), args.scale)

    bezel = xyn.material("bezel", xyn.colour("color.cap.pressed"), roughness=0.32, specular=0.5)
    for i, (state, token) in enumerate(STATES.items()):
        bpy.ops.mesh.primitive_cylinder_add(vertices=64, radius=d / 2, depth=0.8, location=(centre(i), 0, 0.4))
        xyn.smooth(bpy.context.object, bevel=0.3).data.materials.append(bezel)
        bpy.ops.mesh.primitive_uv_sphere_add(segments=48, ring_count=24, radius=d / 2 - 1.0, location=(centre(i), 0, 0.7))
        lens = xyn.smooth(bpy.context.object)
        lens.scale = (1, 1, 0.5)
        lens.data.materials.append(
            xyn.material(state, xyn.colour(token), roughness=0.2, emission=1.0, coat=0.6) if token
            else xyn.material(state, xyn.colour("color.bg.well"), roughness=0.16, coat=0.6)
        )

    out = xyn.render_to(scene, args.out / f"leds@{args.scale}x.png", alpha_floor=0.05)
    xyn.write_meta(args.out / f"leds@{args.scale}x.json", image=out.name, scale=args.scale, cell=cell,
                   padding=PAD, diameter=d, states=list(STATES))
    print(f"[xyn] wrote {out}")


if __name__ == "__main__":
    main()
