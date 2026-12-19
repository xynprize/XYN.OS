"""Stand the founder's hand-and-coins drawing up as a relief and render it.

    blender --background --python design/blender/hand_relief.py -- --view still --out design/preview

The drawing is his, traced shape for shape into design/brand/src/hand-coins.paths.json. Nothing is redrawn
here. Every traced shape keeps its outline and is only given a height: the hand and the cuff are low slabs,
every line of the drawing is a ridge standing on them, and each coin is a disc that leans on the coin it
covers, with its own lines raised on its face. Seen from straight above the relief is the drawing again, and
`--view flat` renders exactly that so design/tools/check_hand_relief.py can compare the two.

Views:
  still  the whole drawing as cast metal on a black ground, seen from in front and above, in the colours the
         founder chose: a slate hand, silver lines, bronze coins with gold figures
  close  the same scene with the camera down among the three coins
  flat   from straight above, unlit, every part in its flat colour: the picture the relief was built from

Writes hand_relief_<view>.png into --out (.jpg with --jpeg). Needs only Blender's own Python (bpy, mathutils,
numpy).
"""
import argparse
import json
import math
import re
import sys
from collections import deque
from pathlib import Path

import bpy
import numpy as np
from mathutils import Vector
from mathutils.geometry import delaunay_2d_cdt

sys.path.insert(0, str(Path(__file__).resolve().parent))
import xyn_common as xyn  # noqa: E402

SOURCE = xyn.REPO / "design" / "brand" / "src" / "hand-coins.paths.json"

UNIT = 0.01      # one pixel of the picture, in Blender units
FLATNESS = 0.02  # a curve is followed to within this many pixels

# Heights above the plate, in pixels of the picture. The picture is 664 wide, so the whole relief is about a
# twentieth as deep as it is wide. These numbers are the only thing this script adds to the drawing.
CUFF, HAND = 5.0, 6.0
LINE = 8.0             # every outline and hatch stroke: a ridge 2 above the hand
COIN_THICK = 10.0      # a coin, from its underside to its face
COIN_LINE = 1.6        # the figures, dots and rim on a coin's face
COIN_GAP = 0.5         # the least room between a coin's underside and the lines of the coin it leans on
GROUND = 4000.0        # the ground under the relief is this wide, so that none of its edges is ever in the frame
COINS = ("back", "middle", "front")   # the order they lie in: each one on top of the one before

# Tokens for each part, the colouring the founder chose (the same table as HAND_ON_DARK in build_brand.py).
TOKENS = {"plate": "color.bg.well", "cuff": "color.bg.raised", "hand": "color.bg.chassis", "line": "color.step.onA",
          "coin": "color.step.softB", "line-coin": "color.step.onB"}


# ---- The drawing: paths to rings of points ----

def rings(d):
    """The closed outlines of one traced layer as lists of points. Curves are cut into short straight pieces."""
    out, cur, pos, start = [], None, (0.0, 0.0), (0.0, 0.0)
    for cmd, body in re.findall(r"([MclzZ])([^MclzZ]*)", d):
        n = [float(v) for v in re.findall(r"-?\d*\.?\d+", body)]
        if cmd == "M":
            pos = start = (n[0], n[1])
            cur = [pos]
        elif cmd == "l":
            for i in range(0, len(n), 2):
                pos = (pos[0] + n[i], pos[1] + n[i + 1])
                cur.append(pos)
        elif cmd == "c":
            for i in range(0, len(n), 6):
                p0 = pos
                p1, p2, p3 = ((p0[0] + n[i + j], p0[1] + n[i + j + 1]) for j in (0, 2, 4))
                bend = max(math.hypot(p0[0] - 2 * p1[0] + p2[0], p0[1] - 2 * p1[1] + p2[1]),
                           math.hypot(p1[0] - 2 * p2[0] + p3[0], p1[1] - 2 * p2[1] + p3[1]))
                pieces = max(1, math.ceil(math.sqrt(0.75 * bend / FLATNESS)))
                for j in range(1, pieces + 1):
                    t = j / pieces
                    u = 1 - t
                    cur.append(tuple(u * u * u * a + 3 * u * u * t * b + 3 * u * t * t * c + t * t * t * e
                                     for a, b, c, e in zip(p0, p1, p2, p3)))
                pos = p3
        else:
            while len(cur) > 1 and math.hypot(cur[0][0] - cur[-1][0], cur[0][1] - cur[-1][1]) < 1e-6:
                cur.pop()
            # Two points closer than the triangulation can tell apart would be merged there anyway.
            ring = [p for i, p in enumerate(cur) if math.hypot(p[0] - cur[i - 1][0], p[1] - cur[i - 1][1]) > 1e-4]
            if len(ring) > 2:
                out.append(ring)
            pos = start
    return out


def ring_area(ring):
    """Signed area. A hole turns the other way from the outline round it, so a layer's areas add up to its ink."""
    x, y = np.array(ring).T
    return float(np.dot(x, np.roll(y, -1)) - np.dot(np.roll(x, -1), y)) / 2


# ---- Where each coin ends ----

EDGE_STEPS = 1440   # a coin's edge is looked for at this many angles round it
EDGE_SPAN = 41      # the steady edge at an angle: the middle value of this many nearest known angles (ten degrees)
EDGE_BULGE = 2.5    # the drawn edge is followed until it stands this many pixels outside the steady edge
HAIR = 0.3          # how far, in pixels, a cut is kept clear of an outline it runs beside


def directions():
    angle = np.arange(EDGE_STEPS) * (2 * math.pi / EDGE_STEPS)
    return np.stack([np.cos(angle), np.sin(angle)], axis=1)


def round_coin(coin, reach):
    """The ring of points `reach` pixels outside a coin's face circle, one for each angle."""
    centre = np.array([coin["cx"], coin["cy"]])
    return [tuple(p) for p in centre + (coin["r"] + np.broadcast_to(reach, EDGE_STEPS))[:, None] * directions()]


def coin_reach(gold_a, gold_b, coin, beneath):
    """How far one coin reaches beyond its face circle, in pixels, at each of EDGE_STEPS angles round it.

    Where the coin lies on the hand or the plate, the trace has already cut it off `rim` pixels outside its face,
    and it reaches that far. Where it lies on another coin the two were traced as one shape, so the drawing has to
    say where the upper one ends: at the outer edge of its rim line. That edge is followed wherever the rim has
    one. Where the rim is broken, the edge runs straight on from one end of the break to the other. Where a line
    of the coin beneath runs into the rim, the edge is carried across at the middle value of the nearest angles
    that have an edge of their own.

    Returns the reach, the angles at which the coin lies on another, and how many of those follow the drawing.
    """
    centre, face, rim = np.array([coin["cx"], coin["cy"]]), coin["r"], coin["rim"]
    aim = directions()
    reach = np.full(EDGE_STEPS, float(rim))
    probe = centre + (face + rim + 0.5) * aim                 # just outside the trace's cut
    over = np.zeros(EDGE_STEPS, bool)
    for other in beneath:
        over |= np.hypot(probe[:, 0] - other["cx"], probe[:, 1] - other["cy"]) < other["r"] + other["rim"]
    drawn = np.full(EDGE_STEPS, np.nan)
    run, off = gold_b - gold_a, gold_a - centre
    for i in np.flatnonzero(over):
        u = aim[i]
        across = u[0] * run[:, 1] - u[1] * run[:, 0]
        with np.errstate(divide="ignore", invalid="ignore"):
            radius = (off[:, 0] * run[:, 1] - off[:, 1] * run[:, 0]) / across
            along = (off[:, 0] * u[1] - off[:, 1] * u[0]) / across
        hit = (along >= 0) & (along < 1) & (radius > 0) & np.isfinite(radius)
        cross = list(np.sort(radius[hit])[::-1] - face)       # where the ray enters and leaves gold, outside first
        if len(cross) % 2:
            cross.append(-face)                               # the centre of the coin is gold itself
        # The rim is the outermost gold that begins within a rim's width of the face. If that gold ends inside the
        # face circle it is a line on the face, not the rim, and the rim is broken at this angle.
        for outer, inner in zip(cross[0::2], cross[1::2]):
            if inner < rim + 0.5:
                if outer > 0:
                    drawn[i] = outer
                break
    if not np.isfinite(drawn).any():
        return reach, over, 0
    broken = np.flatnonzero(over & np.isnan(drawn))
    # Gold that runs on more than half a rim's width past the usual edge is a line of the coin beneath.
    drawn[drawn > np.nanmedian(drawn) + rim / 2] = np.nan
    known, where = np.flatnonzero(np.isfinite(drawn)), np.flatnonzero(over)
    steady = np.empty(len(where))
    for n, i in enumerate(where):
        apart = np.abs((known - i + EDGE_STEPS // 2) % EDGE_STEPS - EDGE_STEPS // 2)
        steady[n] = np.median(drawn[known[np.argsort(apart, kind="stable")[:EDGE_SPAN]]])
    follow = np.isfinite(drawn[where]) & (drawn[where] <= steady + EDGE_BULGE)
    reach[where] = np.where(follow, drawn[where], steady)
    sure = where[follow]
    reach[broken] = np.interp(broken, sure, drawn[sure], period=EDGE_STEPS)
    return reach, over, int(follow.sum())


def coin_faces(coins, reach, over):
    """The height of each coin's face, as a function of the place in the picture.

    The first coin lies flat on the lines of the hand. Each later one rests on those lines at the side away from
    the coins beneath it and leans on them, tilted just enough for its underside to clear their lines. A leaning
    coin keeps its outline and every line on its face: seen from above nothing moves.
    """
    faces = {}
    for n, name in enumerate(COINS):
        coin = coins[name]
        centre, far = np.array([coin["cx"], coin["cy"]]), coin["r"] + coin["rim"]
        mine = np.array(round_coin(coin, np.where(over[name], reach[name], coin["rim"]) + HAIR))
        down, slope = np.zeros(2), 0.0
        under = []                                            # (place, height of the lines there) wherever this coin covers another
        for low in COINS[:n]:
            other = coins[low]
            middle, cut = np.array([other["cx"], other["cy"]]), other["r"] + other["rim"] + HAIR
            theirs = np.array(round_coin(other, other["rim"] + HAIR))
            both = np.concatenate([mine[np.hypot(*(mine - middle).T) < cut],
                                   theirs[np.hypot(*(theirs - centre).T) < coin["r"] + reach[name].max() + HAIR]])
            if len(both):
                down += centre - middle
                under += [(q, faces[low](*q) + COIN_LINE) for q in both]
        if under:
            down /= np.hypot(*down)
            slope = max((top + COIN_GAP - LINE) / (far - (q - centre) @ down) for q, top in under)
        faces[name] = (lambda x, y, c=centre, d=down, m=slope, f=far:
                       LINE + COIN_THICK + m * (f - ((x - c[0]) * d[0] + (y - c[1]) * d[1])))
    return faces


def coin_at(cover):
    """Which coin a point of the coin layers belongs to, given the outlines that go round it: the topmost coin
    whose edge goes round it, or the coin whose cut goes round it when no coin beneath reaches that far."""
    for n in range(len(COINS) - 1, -1, -1):
        if "edge " + COINS[n] in cover:
            return COINS[n]
        if "cut " + COINS[n] in cover and not any("cut " + low in cover for low in COINS[:n]):
            return COINS[n]
    return None


# ---- One triangulation of a layer and whatever cuts it ----

def overlay(groups):
    """Triangulate several sets of rings together. Returns the points, the triangles, and for each triangle the
    set of group names whose shapes cover it. A shape covers a point when an odd number of its rings go round it,
    which for these traced layers is the same as filling them the usual way."""
    names = [name for name, _ in groups]
    points, faces, owner = [], [], []
    far = [(-2000.0, -2000.0), (3000.0, -2000.0), (3000.0, 3000.0), (-2000.0, 3000.0)]
    for bit, (_, group) in enumerate(list(groups) + [("", [far])]):
        for ring in group:
            faces.append(list(range(len(points), len(points) + len(ring))))
            points += [Vector(p) for p in ring]
            owner.append(bit)
    longest = max(len(f) for f in faces)
    verts, edges, tris, _, edge_from, _ = delaunay_2d_cdt(points, [], faces, 0, 1e-5, True)
    # Crossing an edge that belongs to a ring of a group goes into or out of that group.
    flip = {}
    for (a, b), came in zip(edges, edge_from):
        mask = 0
        for ident in came:
            ring, side = ident // longest - 1, ident % longest   # Blender numbers each face's edges in a block of its own
            assert 0 <= ring < len(faces) and side < len(faces[ring]), "edge numbering is not the one this script expects"
            if owner[ring] < len(names):
                mask ^= 1 << owner[ring]
        if mask:
            flip[(min(a, b), max(a, b))] = mask
    beside = {}
    for t, tri in enumerate(tris):
        for i in range(3):
            a, b = tri[i], tri[(i + 1) % 3]
            beside.setdefault((min(a, b), max(a, b)), []).append(t)
    corner = min(range(len(verts)), key=lambda i: verts[i].x + verts[i].y)
    start = next(t for t, tri in enumerate(tris) if corner in tri)
    state = [-1] * len(tris)
    state[start] = 0                                         # the far corner is outside everything
    queue = deque([start])
    while queue:
        t = queue.popleft()
        tri = tris[t]
        for i in range(3):
            key = (min(tri[i], tri[(i + 1) % 3]), max(tri[i], tri[(i + 1) % 3]))
            for other in beside[key]:
                if state[other] < 0:
                    state[other] = state[t] ^ flip.get(key, 0)
                    queue.append(other)
    assert min(state) >= 0, "the triangulation is not in one piece"
    cover = [frozenset(name for bit, name in enumerate(names) if s >> bit & 1) for s in state]
    return [(v.x, v.y) for v in verts], [tuple(t) for t in tris], cover


def triangle_area(points, tri):
    (ax, ay), (bx, by), (cx, cy) = (points[i] for i in tri)
    return abs((bx - ax) * (cy - ay) - (cx - ax) * (by - ay)) / 2


def relief_parts(data):
    """Every part of the relief as (name, colour token, height, points, triangles, underside), with the areas that
    prove nothing was lost: each layer's triangles cover exactly what its rings enclose. The height is a number,
    or for a coin a function of the place; only a coin has an underside."""
    layers = {name: rings(d) for name, d in data["layers"].items()}
    coins = dict(zip(COINS, data["coins"]))
    gold = layers["line-coin"]
    gold_a = np.array([p for ring in gold for p in ring])
    gold_b = np.array([p for ring in gold for p in ring[1:] + ring[:1]])
    reach, over, report = {}, {}, []
    for n, name in enumerate(COINS):
        reach[name], over[name], followed = coin_reach(gold_a, gold_b, coins[name], data["coins"][:n])
        on = int(over[name].sum())
        # A coin that lies on another shows its rim across it. If most of that rim is not there, the coins are in
        # the wrong order or the rim was not found, and no edge made up here would be the drawing's.
        assert not on or 2 * followed > on, (f"{name} coin: its rim is drawn at only {followed} of the {on} angles "
                                              "where it is said to lie on another coin")
        report.append(f"{name} coin: lies on no other coin" if not on else
                      f"{name} coin: lies on another at {on} of {EDGE_STEPS} angles; "
                      f"there its edge follows the drawn rim at {followed} and is carried across at {on - followed}")
    faces = coin_faces(coins, reach, over)
    for name in COINS[1:]:
        ends = [faces[name](*q) for q in round_coin(coins[name], coins[name]["rim"])]
        report.append(f"{name} coin: leans on the coin beneath it, its face {min(ends):.1f} to {max(ends):.1f} above the plate")
    parts = []
    for layer, height in (("cuff", CUFF), ("hand", HAND), ("line", LINE)):
        points, tris, cover = overlay([(layer, layers[layer])])
        mine = [t for t, c in zip(tris, cover) if layer in c]
        parts.append((layer, TOKENS[layer], height, points, mine, None))
        report.append(check_area(layer, layers[layer], points, mine))
    # Beside a rim's own edge the gold is cut a hair outside it and the bronze a hair inside, under the gold, so
    # the rim is never nicked and no strip of the lower coin's face is lifted with it.
    for layer, lift, side in (("coin", 0.0, -HAIR), ("line-coin", COIN_LINE, HAIR)):
        groups = [(layer, layers[layer])]
        for name in COINS:
            cut = coins[name]["rim"] + HAIR
            groups.append(("edge " + name, [round_coin(coins[name], np.where(over[name], reach[name] + side, cut))]))
            groups.append(("cut " + name, [round_coin(coins[name], cut)]))
        points, tris, cover = overlay(groups)
        sorted_out, stray = {name: [] for name in COINS}, 0.0
        for t, c in zip(tris, cover):
            if layer in c:
                name = coin_at(c)
                if name:
                    sorted_out[name].append(t)
                else:
                    stray += triangle_area(points, t)
        assert stray < 1e-6, f"{layer}: {stray:.4f} square pixels lie on none of the coins"
        for name in COINS:
            parts.append((f"{layer}-{name}", TOKENS[layer], lambda x, y, f=faces[name], up=lift: f(x, y) + up, points, sorted_out[name],
                          lambda x, y, f=faces[name]: f(x, y) - COIN_THICK))
        every = [t for name in COINS for t in sorted_out[name]]
        report.append(check_area(layer, layers[layer], points, every))
        report.append(f"{layer}: " + ", ".join(f"{name} {sum(triangle_area(points, t) for t in sorted_out[name]):.1f}" for name in COINS) + " square pixels")
    return parts, {name: round_coin(coins[name], reach[name]) for name in COINS}, report


def check_area(layer, layer_rings, points, tris):
    want = abs(sum(ring_area(r) for r in layer_rings))
    got = sum(triangle_area(points, t) for t in tris)
    assert abs(got - want) < 0.5, f"{layer}: the triangles cover {got:.2f} square pixels, the drawing {want:.2f}"
    return f"{layer}: {len(tris)} triangles cover {got:.2f} square pixels, the drawing {want:.2f}"


# ---- Geometry ----

def place(size, x, y, z):
    """A point of the picture (pixels, y down) in the scene (y up, centred, z out of the plate)."""
    return ((x - size[0] / 2) * UNIT, (size[1] / 2 - y) * UNIT, z * UNIT)


def solid(name, size, points, tris, top, mat, under=None, dark=None, foot=-1.0):
    """A part as a block: its triangles at the height `top`, and a wall down from every edge of its outline.
    `top` is one height for the whole part, or a function that gives the height at a place.

    A leaning coin is given `under`, the height of its underside at a place. Its wall is its own metal down to
    there and `dark` from there to the plate: the drawing does not show what is under a coin, so that space is
    left unlit instead of being filled with gold."""
    used = sorted({i for tri in tris for i in tri})
    slot = {i: n for n, i in enumerate(used)}
    high = top if callable(top) else (lambda x, y: top)
    verts = [place(size, *points[i], high(*points[i])) for i in used]
    if under:
        verts += [place(size, *points[i], max(under(*points[i]), foot)) for i in used]
    verts += [place(size, *points[i], foot) for i in used]
    step = len(used)
    faces, shared = [], {}
    for tri in tris:
        a, b, c = (slot[i] for i in tri)
        (ax, ay, _), (bx, by, _), (cx, cy, _) = verts[a], verts[b], verts[c]
        if (bx - ax) * (cy - ay) - (cx - ax) * (by - ay) < 0:
            b, c = c, b                                       # anticlockwise from above, so the face looks up
        faces.append((a, b, c))
        for p, q in ((a, b), (b, c), (c, a)):
            shared[(min(p, q), max(p, q))] = shared.get((min(p, q), max(p, q)), 0) + 1
    own = len(faces)
    for a, b, c in faces[:own]:
        for p, q in ((a, b), (b, c), (c, a)):
            if shared[(min(p, q), max(p, q))] == 1:           # an edge of the outline: the part is to its left
                faces.append((p, p + step, q + step, q))      # so this wall faces outwards
    own = len(faces)
    if under:
        for p, low, q_low, q in faces[len(tris):own]:         # the same walls again, from the underside to the plate
            faces.append((low, low + step, q_low + step, q_low))
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(verts, [], faces)
    mesh.update()
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(obj)
    obj.data.materials.append(mat)
    if under:
        obj.data.materials.append(dark)
        for face in mesh.polygons[own:]:
            face.material_index = 1
    return obj


def ground(mat):
    """The plate the relief lies on, at height 0."""
    half = GROUND * UNIT / 2
    mesh = bpy.data.meshes.new("plate")
    mesh.from_pydata([(-half, -half, 0), (half, -half, 0), (half, half, 0), (-half, half, 0)], [], [(0, 1, 2, 3)])
    mesh.update()
    obj = bpy.data.objects.new("plate", mesh)
    bpy.context.scene.collection.objects.link(obj)
    obj.data.materials.append(mat)
    return obj


# ---- Materials ----

def flat_colour(name, token):
    """The token colour and nothing else: no light, no shading. The colour is given as its display values, which
    flat_view writes out untouched, so a pixel that two colours share is mixed the way a 2D renderer mixes it."""
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    nodes.clear()
    glow = nodes.new("ShaderNodeEmission")
    code = xyn.token(token).lstrip("#")
    glow.inputs["Color"].default_value = tuple(int(code[i:i + 2], 16) / 255 for i in (0, 2, 4)) + (1.0,)
    out = nodes.new("ShaderNodeOutputMaterial")
    links.new(glow.outputs[0], out.inputs["Surface"])
    return mat


def lit_material(name, token, metallic, roughness, specular=0.5, gain=1.0, round_edges=0.7):
    """A surface in the token colour whose edges are rounded in the shading only, by `round_edges` pixels, so
    every ridge catches a line of light while its outline stays exactly as traced."""
    mat = xyn.material(name, xyn.colour(token, gain=gain), metallic=metallic, roughness=roughness, specular=specular)
    if round_edges:
        nodes, links = mat.node_tree.nodes, mat.node_tree.links
        bevel = nodes.new("ShaderNodeBevel")
        bevel.samples = 6
        bevel.inputs["Radius"].default_value = round_edges * UNIT
        links.new(bevel.outputs["Normal"], nodes["Principled BSDF"].inputs["Normal"])
    return mat


# How each part is finished when it is lit. Every part is metal in its token colour: the slate goes to gunmetal
# and the silver and gold lines are the most polished. The ground is matt and gives nothing back, so it stays as
# black as its token.
FINISH = {
    "plate": dict(metallic=0.0, roughness=1.0, specular=0.0, round_edges=0),
    "cuff": dict(metallic=1.0, roughness=0.5),
    "hand": dict(metallic=1.0, roughness=0.45),
    "line": dict(metallic=1.0, roughness=0.25),
    "coin": dict(metallic=1.0, roughness=0.5),
    "line-coin": dict(metallic=1.0, roughness=0.2),
}


def materials(view):
    if view == "flat":
        return {part: flat_colour(part, token) for part, token in TOKENS.items()}
    return {part: lit_material(part, token, **FINISH[part]) for part, token in TOKENS.items()}


# ---- Scenes ----

def build(view, data, scene, mats=None):
    """Put the relief and its ground into the scene, in the materials of the view or in the ones given."""
    size = data["size"]
    parts, outlines, report = relief_parts(data)
    mats = mats or materials(view)
    ground(mats["plate"])
    dark = xyn.black("under the coins")
    for name, token, height, points, tris, under in parts:
        if tris:
            layer = "line-coin" if name.startswith("line-coin") else name.split("-")[0]
            solid(name, size, points, tris, height, mats[layer], under, dark)
    return report


def flat_view(scene, size):
    """Straight down, no light, one pixel of the render for each 1/scale pixel of the picture."""
    xyn.world_light(scene, 0.0)
    cam = xyn.top_camera(scene, ortho_scale=max(size) * UNIT)
    cam.location = (0, 0, 5)
    scene.cycles.pixel_filter_type = "BOX"
    scene.cycles.filter_width = 1.0
    scene.cycles.use_denoising = False
    scene.cycles.max_bounces = 0
    scene.view_settings.view_transform = "Raw"   # write the numbers the materials hold, with no curve applied
    scene.render.dither_intensity = 0.0          # and no grain, so a flat colour comes out as its token


# Lights: name, degrees round from the viewer's side, degrees up from the ground, distance, watts, size, colour
# token (white if none). All point at the middle of the picture except the last, which points at the coins.
LIGHTS = (
    ("Sky", 174, 40, 14.0, 340, 14.0, None),                # wide, behind and above: every flat top mirrors it, so no line goes dark
    ("Card", 150, 55, 14.0, 500, 6.0, None),                # smaller and brighter: a slope of light across the palm
    ("Rake", 265, 14, 12.0, 1400, 3.0, None),               # low from the left: a glint down one side of every ridge
    ("Cool", 100, 18, 12.0, 400, 4.0, "color.state.info"),  # blue from the right, on the edges turned away from the rake
    ("Warm", 20, 22, 10.0, 350, 3.0, "color.accent.base"),  # amber from in front, on the walls of the coins
)


def from_side(round_, up, dist, about=(0.0, 0.0, 0.0)):
    """The place `dist` away from `about`, `round_` degrees round from the viewer's side (90 is the right of the
    picture, 180 is behind it) and `up` degrees above the ground."""
    a, e = math.radians(round_), math.radians(up)
    return (about[0] + dist * math.cos(e) * math.sin(a), about[1] - dist * math.cos(e) * math.cos(a), about[2] + dist * math.sin(e))


def camera(scene, towards, round_, up, dist, lens, sharp, fstop):
    """A camera looking at `towards`, sharp at `sharp`. The scene is built large (a pixel of the picture is a
    centimetre), so the small f-number is what gives it the shallow focus of a lens close to a small object."""
    data = bpy.data.cameras.new("Camera")
    data.lens = lens
    data.dof.use_dof = True
    data.dof.aperture_fstop = fstop
    cam = bpy.data.objects.new("Camera", data)
    scene.collection.objects.link(cam)
    cam.location = from_side(round_, up, dist, towards)
    xyn.aim(cam, towards)
    data.dof.focus_distance = (Vector(cam.location) - Vector(sharp)).length
    scene.camera = cam
    return cam


WORLD = 0.004   # how bright the empty space round the scene is, in the colour of the interface's background


def coin_tops(data):
    """The middle of each coin, at the height a flat coin's face lies: back, middle, front."""
    return [place(data["size"], coin["cx"], coin["cy"], LINE + COIN_THICK) for coin in data["coins"]]


def lights(scene, data):
    """The world's glow and the five lights. Returns the lights by name."""
    xyn.world_light(scene, WORLD, xyn.colour("color.bg.base"))
    made = {}
    for name, round_, up, dist, watts, width, token in LIGHTS:
        made[name] = xyn.area_light(name, from_side(round_, up, dist), watts, width, xyn.colour(token) if token else (1, 1, 1, 1))
    xyn.aim(made["Warm"], coin_tops(data)[1])
    return made


def lit_view(scene, data, view):
    """The lights, and the camera for the view."""
    back, middle, front = coin_tops(data)
    lights(scene, data)
    if view == "close":
        between = tuple((a + b) / 2 for a, b in zip(middle, front))
        camera(scene, towards=between, round_=-18, up=27, dist=11.5, lens=85, sharp=between, fstop=0.3)
    else:
        camera(scene, towards=(0.0, -0.25, 0.1), round_=-6, up=38, dist=21.0, lens=70, sharp=middle, fstop=0.45)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--view", choices=("still", "close", "flat"), default="still")
    parser.add_argument("--width", type=int, default=0, help="render width; the height follows the view")
    parser.add_argument("--jpeg", action="store_true", help="write a JPEG at quality 92 instead of a PNG")
    args = xyn.script_args(parser)
    data = json.loads(SOURCE.read_text())
    size = data["size"]
    if args.view == "flat":
        width = args.width or size[0] * 4
        height = round(width * size[1] / size[0])
    else:
        width = args.width or 1920
        height = round(width * 9 / 16)
    scene = xyn.reset_scene(width, height, args.samples, transparent=False, force_cpu=args.cpu)
    for line in build(args.view, data, scene):
        print("[xyn]", line)
    if args.view == "flat":
        flat_view(scene, size)
    else:
        lit_view(scene, data, args.view)
    if args.jpeg:
        scene.render.image_settings.file_format = "JPEG"
        scene.render.image_settings.quality = 92
    path = xyn.render_to(scene, args.out / f"hand_relief_{args.view}.{'jpg' if args.jpeg else 'png'}")
    print(f"[xyn] wrote {path}")


if __name__ == "__main__":
    main()
