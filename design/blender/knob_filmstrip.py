"""Render a 3D knob as a vertical filmstrip sprite (frame 0 = minimum, on top).

    blender --background --python design/blender/knob_filmstrip.py -- --size 96 --frames 64

The knob turns through the token sweep (270 degrees) while the lights stay still,
which is the reason to render it in 3D at all: highlights and shadow stay put, as on hardware.
Writes knob_<size>.png and knob_<size>.json (frame size, count, sweep) into --out.
"""
import argparse
import json
import math
import sys
import tempfile
from pathlib import Path

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import xyn_common as xyn  # noqa: E402


def build_knob():
    """Unit knob: radius 1 at the skirt, sitting on z = 0. Returns the object to rotate."""
    body_mat = xyn.material("KnobBody", xyn.colour("color.bg.control"), metallic=0.6, roughness=0.38)
    cap_mat = xyn.material("KnobCap", xyn.colour("color.bg.raised"), metallic=0.2, roughness=0.55)
    mark_mat = xyn.material("KnobMark", xyn.colour("color.accent.base"), roughness=0.4, emission=2.5)

    bpy.ops.object.empty_add(location=(0, 0, 0))
    pivot = bpy.context.object

    bpy.ops.mesh.primitive_cone_add(vertices=96, radius1=0.92, radius2=0.74, depth=0.7, location=(0, 0, 0.35))
    body = xyn.smooth(bpy.context.object, bevel=0.05)
    body.data.materials.append(body_mat)

    bpy.ops.mesh.primitive_cylinder_add(vertices=96, radius=0.62, depth=0.06, location=(0, 0, 0.72))
    cap = xyn.smooth(bpy.context.object, bevel=0.02)
    cap.data.materials.append(cap_mat)

    # Grip ridges around the skirt so rotation is visible even without the pointer.
    for i in range(24):
        a = 2 * math.pi * i / 24
        bpy.ops.mesh.primitive_cube_add(size=1, location=(0.86 * math.sin(a), 0.86 * math.cos(a), 0.3))
        ridge = bpy.context.object
        ridge.scale = (0.05, 0.1, 0.5)
        ridge.rotation_euler = (0, 0, -a)
        ridge.data.materials.append(body_mat)
        ridge.parent = pivot

    # Pointer at 12 o'clock when rotation is zero.
    bpy.ops.mesh.primitive_cube_add(size=1, location=(0, 0.42, 0.76))
    mark = bpy.context.object
    mark.scale = (0.09, 0.36, 0.04)
    mark.data.materials.append(mark_mat)

    for obj in (body, cap, mark):
        obj.parent = pivot
    return pivot


def stitch(frames, size, path):
    """Stack frame PNGs top to bottom into one RGBA strip."""
    strip = np.zeros((size * len(frames), size, 4), dtype=np.float32)
    for i, frame in enumerate(frames):
        image = bpy.data.images.load(str(frame))
        pixels = np.empty(size * size * 4, dtype=np.float32)
        image.pixels.foreach_get(pixels)
        # Blender stores rows bottom-up; the strip is built bottom-up too, so frame 0 goes last.
        row = (len(frames) - 1 - i) * size
        strip[row : row + size] = pixels.reshape(size, size, 4)
        bpy.data.images.remove(image)
    out = bpy.data.images.new("strip", width=size, height=size * len(frames), alpha=True)
    out.pixels.foreach_set(strip.ravel())
    out.filepath_raw = str(path)
    out.file_format = "PNG"
    out.save()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--size", type=int, default=96, help="frame edge in pixels (render 2x or 3x the token size)")
    parser.add_argument("--frames", type=int, default=int(xyn.token("audio.knob.filmstripFrames")))
    args = xyn.script_args(parser)
    if args.frames < 1 or args.size < 1:
        parser.error("--frames and --size must be at least 1")

    sweep = float(xyn.token("audio.knob.sweepDegrees"))
    start = float(xyn.token("audio.knob.startDegrees"))

    scene = xyn.reset_scene(args.size, args.size, args.samples, transparent=True, force_cpu=args.cpu)
    xyn.world_light(scene, 0.35)
    xyn.top_camera(scene, ortho_scale=2.5)
    xyn.shadow_catcher()
    xyn.area_light("Key", (-3, 3.5, 6), energy=450, size=4)
    xyn.area_light("Rim", (3.5, -2.5, 3), energy=120, size=3, rgba=xyn.colour("color.select.base"))
    pivot = build_knob()

    frames = []
    with tempfile.TemporaryDirectory() as tmp:
        for i in range(args.frames):
            value = i / max(args.frames - 1, 1)  # a one-frame strip shows the minimum
            # Positive screen rotation is clockwise, which is negative Z when seen from above.
            pivot.rotation_euler = (0, 0, -math.radians(start + sweep * value))
            frames.append(xyn.render_to(scene, Path(tmp) / f"{i:04d}.png"))
        strip = args.out / f"knob_{args.size}.png"
        stitch(frames, args.size, strip)

    meta = {"image": strip.name, "frameWidth": args.size, "frameHeight": args.size, "frames": args.frames,
            "orientation": "vertical", "startDegrees": start, "sweepDegrees": sweep}
    (args.out / f"knob_{args.size}.json").write_text(json.dumps(meta, indent=2) + "\n")
    print(f"[xyn] wrote {strip}")


if __name__ == "__main__":
    main()
