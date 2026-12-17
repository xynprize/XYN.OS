"""Render the small keys of a mixer strip as one sprite sheet.

    blender --background --python design/blender/strip_key_sprites.py -- --scale 3 --out design/assets/skin

The small keys are arm, effects, invert phase, swap left and right, and receive. One cap serves them all, and
the interface draws the letter or the mark on top.

Ten cells, left to right: the five states at size.mixerStrip.key (a slim strip), then the same five at
size.mixerStrip.keyWide (a wide strip and the track panel).

    up      the cap, raised
    down    the cap pressed in
    on      latched and lit in the accent colour: phase inverted, sides swapped, a receive key that is lit
    armed   latched and lit in the record colour
    off     no cap, only the empty socket: effects switched off, a receive key that is not lit

A key's size is its whole box, socket included: the cap is two pixels smaller and the black socket round it is
the key's outline. (The larger caps have their socket outside their size.) Two keys share the 32 pixels of a slim
strip and their outer edges lie on the fader slot's, so nothing of a key may reach past its box.

Every cell is the larger key plus PAD logical pixels of margin, and a key sits in the middle of its cell.
Writes strip_keys@<scale>x.png and strip_keys@<scale>x.json into --out.
"""
import argparse
import math
import sys
from pathlib import Path

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))
import xyn_common as xyn  # noqa: E402

PAD = 3
RADIUS = 3.0     # of the key's box, which is the outside of its socket
SIZES = ("size.mixerStrip.key", "size.mixerStrip.keyWide")
# state: (colour token, height of the cap, emission, gain on the colour, specular). The transport cap's finishes.
STATES = {
    "up": ("color.cap.base", 2.2, 0.0, 0.8, 0.14),
    "down": ("color.cap.pressed", 0.8, 0.0, 0.8, 0.08),
    "on": ("color.accent.base", 1.6, 0.12, 0.8, 0.5),
    "armed": ("color.state.record", 1.6, 0.12, 0.8, 0.5),
    "off": ("color.bg.well", 0.0, 0.0, 1.0, 0.0),
}
WALL = 1.2   # how far the socket of an empty key stands above its floor, so the key light shades the floor's top edge


def outline(width, height, radius, segments=8):
    """A rounded rectangle as points, anticlockwise from the right."""
    hw, hh = width / 2 - radius, height / 2 - radius
    points = []
    for cx, cy, start in ((hw, hh, 0), (-hw, hh, 90), (-hw, -hh, 180), (hw, -hh, 270)):
        for i in range(segments + 1):
            a = math.radians(start + 90 * i / segments)
            points.append((cx + radius * math.cos(a), cy + radius * math.sin(a)))
    return points


def wall(name, size, radius, height, location):
    """A black wall one logical pixel wide round an empty key, open in the middle."""
    import bmesh

    outer, inner = outline(size + 2, size + 2, radius + 1), outline(size, size, radius)
    bm = bmesh.new()
    rings = [[bm.verts.new((x, y, z)) for x, y in points] for points in (outer, inner) for z in (0.0, height)]
    low_out, top_out, low_in, top_in = rings
    count = len(outer)
    for i in range(count):
        j = (i + 1) % count
        bm.faces.new((top_out[i], top_out[j], top_in[j], top_in[i]))      # the top
        bm.faces.new((low_out[i], low_out[j], top_out[j], top_out[i]))    # the outside
        bm.faces.new((top_in[i], top_in[j], low_in[j], low_in[i]))        # the inside
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    bm.free()
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(obj)
    obj.location = location
    obj.data.materials.append(xyn.black(name))
    return obj


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scale", type=int, default=3, help="pixel density multiplier")
    args = xyn.script_args(parser)
    if args.scale < 1:
        parser.error("--scale must be at least 1")

    sizes = [xyn.px(path) for path in SIZES]
    cell = max(sizes) + 2 * PAD
    scene, centre = xyn.sprite_sheet(args, cell, cell, len(sizes) * len(STATES), args.scale)

    for row, size in enumerate(sizes):
        for at, (state, (token, depth, emission, gain, specular)) in enumerate(STATES.items()):
            name, place = f"{state}{size:.0f}", (centre(row * len(STATES) + at), 0, 0)
            inner = size - 2
            if depth:
                xyn.socket(name + "Socket", inner, inner, RADIUS - 1, location=place)
                cap = xyn.rounded_box(name, inner, inner, depth, RADIUS - 1, rim=min(0.8, depth * 0.5), location=place)
                cap.data.materials.append(xyn.material(name, xyn.colour(token, gain=gain), roughness=0.4, emission=emission,
                                                       specular=specular, crown=0.45))
            else:
                # The empty socket: a black wall one pixel wide round a matt floor in the well colour.
                wall(name + "Socket", inner, RADIUS - 1, WALL, place)
                floor = xyn.rounded_box(name, inner + 1, inner + 1, 0.2, RADIUS - 0.5, location=place)
                floor.data.materials.append(xyn.material(name, xyn.colour(token, gain=gain), roughness=1.0, specular=specular))

    out = xyn.render_to(scene, args.out / f"strip_keys@{args.scale}x.png", alpha_floor=0.05)
    xyn.write_meta(args.out / f"strip_keys@{args.scale}x.json", image=out.name, scale=args.scale, cell=cell,
                   padding=PAD, sizes=sizes, states=list(STATES), tokens={state: values[0] for state, values in STATES.items()})
    print(f"[xyn] wrote {out}")


if __name__ == "__main__":
    main()
