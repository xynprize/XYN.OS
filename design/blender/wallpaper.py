"""Render an original XynOS wallpaper: a step-sequencer landscape in token colours.

    blender --background --python design/blender/wallpaper.py -- --width 3840 --height 2160 --samples 256

Rows of steps recede into the dark; lit steps glow amber, one playing column glows violet.
Kept dark and low-contrast on the left so panels and text stay readable on top of it.
Deterministic for a given --seed. Writes xyn_wallpaper_<width>x<height>.png into --out.
"""
import argparse
import math
import random
import sys
from pathlib import Path

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))
import xyn_common as xyn  # noqa: E402

COLUMNS, ROWS = 32, 18
PITCH_X, PITCH_Y = 1.0, 1.3
PLAYING_COLUMN = 21


def step(x, y, height, mat):
    bpy.ops.mesh.primitive_cube_add(size=1, location=(x, y, height / 2))
    obj = bpy.context.object
    obj.scale = (0.8, 1.04, height)
    bpy.ops.object.transform_apply(scale=True)
    bevel = obj.modifiers.new("Bevel", "BEVEL")
    bevel.width, bevel.segments = 0.06, 3
    obj.data.materials.append(mat)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--width", type=int, default=3840)
    parser.add_argument("--height", type=int, default=2160)
    parser.add_argument("--seed", type=int, default=7)
    args = xyn.script_args(parser)
    rng = random.Random(args.seed)

    scene = xyn.reset_scene(args.width, args.height, args.samples, transparent=False, force_cpu=args.cpu)
    xyn.world_light(scene, 0.02, xyn.colour("color.select.fill"))

    off = xyn.material("StepOff", xyn.colour("color.bg.control"), metallic=0.5, roughness=0.3)
    off_alt = xyn.material("StepOffAlt", xyn.colour("color.bg.raised"), metallic=0.5, roughness=0.3)
    lit = xyn.material("StepOn", xyn.colour("color.accent.base"), roughness=0.4, emission=1.4)
    soft = xyn.material("StepSoft", xyn.colour("color.accent.pressed"), roughness=0.4, emission=0.5)
    playing = xyn.material("StepPlaying", xyn.colour("color.select.base"), roughness=0.4, emission=1.6)

    bpy.ops.mesh.primitive_plane_add(size=400, location=(0, 0, 0))
    bpy.context.object.data.materials.append(xyn.material("Floor", xyn.colour("color.bg.well"), metallic=0.8, roughness=0.25))

    for row in range(ROWS):
        density = rng.choice((0.05, 0.1, 0.15, 0.25))
        for col in range(COLUMNS):
            # Groups of four leave a wider gap, as in the step sequencer.
            x = (col - COLUMNS / 2) * PITCH_X + (col // 4) * 0.35 - 1.2
            y = row * PITCH_Y
            on = rng.random() < density or (col % 4 == 0 and rng.random() < density * 1.5)
            if col == PLAYING_COLUMN:
                mat, height = playing, 0.34
            elif on:
                mat, height = (soft, 0.3) if rng.random() < 0.25 else (lit, 0.36)
            else:
                mat, height = (off_alt if (col // 4) % 2 else off), 0.22
            step(x, y, height, mat)

    xyn.area_light("Key", (-10, -6, 14), energy=3000, size=14, rgba=xyn.colour("color.select.base"))
    xyn.area_light("Back", (14, 30, 6), energy=2500, size=10, rgba=xyn.colour("color.accent.base"))

    data = bpy.data.cameras.new("Camera")
    data.lens = 35
    data.dof.use_dof = True
    data.dof.focus_distance = 9.5
    data.dof.aperture_fstop = 0.2
    cam = bpy.data.objects.new("Camera", data)
    scene.collection.objects.link(cam)
    cam.location = (7.5, -6.5, 3.4)
    scene.camera = cam
    xyn.aim(cam, (3.5, 6, 0))

    out = xyn.render_to(scene, args.out / f"xyn_wallpaper_{args.width}x{args.height}.png")
    print(f"[xyn] wrote {out}")


if __name__ == "__main__":
    main()
