"""Render the 3D frames of the Xyn.OS boot sequence: the founder's drawing stands up as metal, and the hand swings
from side to side in the light as a hand shows what it holds.

    blender --background --python-exit-code 1 --python design/blender/boot_sequence.py -- --out build/design/boot --width 960 --samples 32

Without --python-exit-code Blender exits 0 also when this script has stopped at an error.

The scene is the relief of hand_relief.py with its lights and its metals: the drawing, every traced shape given
a height and nothing redrawn. In this script nothing in the relief moves, and no part of it moves against
another. Three things change from frame to frame: where the camera is, where the lights are and how strong, and
how far each part has turned from its flat colour into lit metal. The swing of the hand is made that way too:
the camera and the lights turn together about the wrist, the other way. On a ground that is the same all round,
that is the picture of the hand turning under lights that stand still.

Frames, written into --out as PNG files:
  rise_000 ... rise_047   The first is the drawing itself: seen from straight above, every part in its flat
                          colour, placed in the frame where design/boot/sequence.json says. Then the parts turn
                          to metal, the lights come up and the camera comes down to the view of the still.
  loop_000 ... loop_095   The hand swings from the wrist: its fingers go to the viewer's left, across to the
                          right and back to rest, as far and when design/boot/sequence.json says. Then
                          everything is back where it started: a loop a boot can repeat for as long as it needs.
                          It starts where the rise ends.
  lines                   rise_000 again with the hand, the cuff and the coins' faces left out: only the lines,
                          which is what the print phase writes first.
  rise_048, loop_096      The frame after the last of each. Both must come out as loop_000 again, pixel for
                          pixel. design/tools/check_boot.py renders them to prove the two joints (--frames joints).

--frames chooses among them: any of `lines`, `rise`, `loop`, `joints`, or single frames and runs such as
`rise:12` and `loop:0-23`, separated by commas.

frames.json in --out lists the frames that belong together, with the seconds each took, the size, the samples,
the device, the version of Blender and a code for each file a frame is made from: the spec, the traced drawing,
the tokens, this script and the two it imports. A run into a folder whose frames.json says the same adds to that
list. A run that differs in any of them starts the list again, so that design/tools/build_boot.py does not show
a frame the earlier run left behind. --skip-existing leaves alone the frames that are listed, and stops if the
earlier run differs: its frames would not match the new ones. build_boot.py works the codes out again from the
files it finds, and builds only from frames that were rendered from those.

A run that does not begin with the frame of the lines renders the lines once first and throws the picture away,
so that a frame comes out the same, pixel for pixel, whichever frames a run was asked for and in whatever order.
A run's first render stays with the frames after it in two ways. The renderer keeps the pattern of samples it set
up for it. And where that render showed the hand and a later frame of the lines hid it, the frames after the
lines differed by a hair from the same frames before it; where the first render is the lines they do not. This
was shown at 1280 x 720 for the loop's first frame and the two joints, rendered before and after the lines in
one run.

design/tools/build_boot.py adds the phases that are drawn flat (the print before the rise, the logo after it)
and the row of steps, and makes the preview clip. Needs only Blender's own Python.
"""
import argparse
import hashlib
import json
import math
import sys
import time
from pathlib import Path

import bpy
from mathutils import Vector

sys.path.insert(0, str(Path(__file__).resolve().parent))
import hand_relief as relief  # noqa: E402
import xyn_common as xyn  # noqa: E402

SPEC = xyn.REPO / "design" / "boot" / "sequence.json"
SENSOR = 36.0   # the width of the camera's sensor in millimetres, Blender's default

# The camera at the two ends of the rise. From straight above it stands far off behind a very long lens, so that
# the parts of the relief nearest to it are not drawn larger than the plate: the frame is the flat drawing. At
# rest it is the camera of the still (hand_relief.py), looking lower and a little to the right, so that the hand
# sits higher in the frame and a little left of its middle. That is where the swing needs it. Turned to the left
# the hand points straight down the frame and is at its tallest: it then stays as far from the top of the frame
# as from the row of steps, which has the bottom of the frame to itself. And it reaches further to the right
# than to the left, so it rests left of the middle to keep clear of both sides. `span` is how wide the frame is,
# in scene units, where the camera looks; the distance follows from the span and the lens.
TOP = dict(round_=0.0, up=90.0, lens=2000.0, fstop=64.0)
REST = dict(round_=-6.0, up=38.0, lens=70.0, fstop=0.45, span=10.8, towards=(0.35, -1.0, 0.1))
# How the rise is timed, as shares of it. The lights come up first, on a drawing that is still flat. Then the
# camera starts down, and the flat colour goes out of each part slowly while the camera is still high: seen from
# high up a metal face mirrors the dark above it, and would go black if its flat colour had already gone.
LIGHTS_BY = 0.4             # the lights are full this far through
METAL = (0.1, 0.85)         # the parts turn from flat colour to metal between these two
MOVE_FROM = 0.15            # the camera does not start down until this far through
FLAT_SAMPLES = 64           # until the camera moves, a frame gets at least this many samples at every pixel

# The loop. The hand swings from the wrist to one side and to the other; where it turns, how far and when are in
# the spec (design/boot/sequence.json, "swing"). It leaves its place of rest gently and comes back to it gently,
# so the loop joins the rise before it, itself, and the rise played backwards after it without a jolt.
PULSE = {"Warm": 0.35}      # how much stronger this light is at the widest of the swing, on the walls of the coins


def inputs():
    """A short code for each file a frame is made from: the spec, the traced drawing, the tokens, this script and
    the two it imports. A code changes when its file does. design/tools/build_boot.py works them out again in the
    same way (its code_of), to tell frames that were rendered from other files than it finds. Line endings do not
    count: a checkout on Windows may give a file other ones."""
    files = (SPEC, relief.SOURCE, xyn.TOKENS, __file__, relief.__file__, xyn.__file__)
    return {Path(file).resolve().relative_to(xyn.REPO).as_posix():
            hashlib.sha256(Path(file).read_bytes().replace(b"\r\n", b"\n")).hexdigest()[:16] for file in files}


def smoother(x):
    """0 to 1 as x goes 0 to 1, starting and ending at rest."""
    x = min(max(x, 0.0), 1.0)
    return x * x * x * (x * (x * 6 - 15) + 10)


def swing(v, at):
    """The degrees the hand is turned at `v` of the loop: its fingers to the viewer's left below zero, to the right
    above. `at` gives places in the loop and the degrees there. From one of them to the next it moves as a hand
    does between two places: off gently, fastest half way, in gently."""
    for (start, a), (end, b) in zip(at, at[1:]):
        if v <= end:
            return a + (b - a) * smoother((v - start) / (end - start))
    return float(at[-1][1])


def turned(point, about, degrees):
    """`point` after a turn of `degrees` about the upright line through `about`, anticlockwise seen from above. No
    turn gives the point itself to the last digit, so a frame without a swing is the frame it was before."""
    if not degrees:
        return tuple(point)
    a = math.radians(degrees)
    x, y = point[0] - about[0], point[1] - about[1]
    return (about[0] + x * math.cos(a) - y * math.sin(a), about[1] + x * math.sin(a) + y * math.cos(a)) + tuple(point[2:])


def between(a, b, t):
    return a + (b - a) * t


def between_ratio(a, b, t):
    """Between two sizes in equal ratios rather than equal steps, as a zoom is felt."""
    return a if t <= 0 else b if t >= 1 else math.exp(between(math.log(a), math.log(b), t))


def top_view(spec, size):
    """Where the camera looks, and how wide it sees, when the frame is the drawing placed as the spec says."""
    tall = size[1] * relief.UNIT / spec["drawing"]["height"]           # the height of the frame, in scene units
    middle = spec["drawing"]["top"] + spec["drawing"]["height"] / 2   # the drawing's middle, as a share of the way down
    return (0.0, (middle - 0.5) * tall, 0.0), tall * 16 / 9


def state(phase, number, spec, data):
    """Everything that is set for one frame: the camera, how strong the lights are, how far the parts are metal."""
    count = spec["phases"][phase]
    looked_at, span = top_view(spec, data["size"])
    coin = relief.coin_tops(data)[1]
    if phase == "rise":
        u = number / count
        move = smoother((u - MOVE_FROM) / (1 - MOVE_FROM))
        up = between(TOP["up"], REST["up"], move)
        # Seen from lower down the drawing is less tall in the frame, so the frame is narrowed by as much as the
        # drawing has shortened. It then fills the same share of the frame all the way down, and never leaves it.
        fill = between(span / math.sin(math.radians(TOP["up"])), REST["span"] / math.sin(math.radians(REST["up"])), move)
        return dict(
            light=smoother(u / LIGHTS_BY),
            metal=smoother((u - METAL[0]) / (METAL[1] - METAL[0])),
            round_=between(TOP["round_"], REST["round_"], move),
            up=up,
            lens=between_ratio(TOP["lens"], REST["lens"], move),
            span=span if move <= 0 else REST["span"] if move >= 1 else fill * math.sin(math.radians(up)),
            fstop=between_ratio(TOP["fstop"], REST["fstop"], move),
            towards=tuple(between(a, b, move) for a, b in zip(looked_at, REST["towards"])),
            sharp=tuple(between(a, b, move) for a, b in zip(looked_at, coin)),
            turn=0.0, power={}, held=move == 0,
            # The renderer's grain changes with the seed. While the camera has not moved the seed stays the same,
            # so the edges of the drawing hold still; the rise's last seed is the loop's first.
            seed=0 if move == 0 else count - number)
    v = (number % count) / count
    turn = swing(v, spec["swing"]["at"])
    far = turn / (max(abs(degrees) for _, degrees in spec["swing"]["at"]) or 1.0)     # 0 at rest, 1 or -1 at the widest
    return dict(
        light=1.0,
        metal=1.0,
        round_=REST["round_"],
        up=REST["up"],
        lens=REST["lens"],
        span=REST["span"],
        fstop=REST["fstop"],
        towards=REST["towards"],
        sharp=coin,
        turn=turn,
        power={name: 1 + more * far * far for name, more in PULSE.items()},
        held=False, seed=number % count)


def staged(part, token):
    """The part's metal and its flat colour in one material, mixed by a value a frame sets: 0 flat, 1 metal."""
    mat = relief.lit_material(part, token, **relief.FINISH[part])
    nodes, links = mat.node_tree.nodes, mat.node_tree.links
    flat = nodes.new("ShaderNodeEmission")
    flat.inputs["Color"].default_value = xyn.colour(token)
    amount = nodes.new("ShaderNodeValue")
    mix = nodes.new("ShaderNodeMixShader")
    links.new(amount.outputs[0], mix.inputs["Fac"])
    links.new(flat.outputs[0], mix.inputs[1])
    links.new(nodes["Principled BSDF"].outputs[0], mix.inputs[2])
    links.new(mix.outputs[0], nodes["Material Output"].inputs["Surface"])
    return mat, amount.outputs[0]


def stage(scene, data, spec):
    """Build the relief, its lights and a camera. Returns what a frame sets."""
    made = {part: staged(part, token) for part, token in relief.TOKENS.items()}
    for line in relief.build("still", data, scene, {part: mat for part, (mat, _) in made.items()}):
        print("[xyn]", line)
    lens = bpy.data.cameras.new("Camera")
    lens.dof.use_dof = True
    lens.sensor_width = SENSOR
    lens.clip_start, lens.clip_end = 0.1, 5000.0
    cam = bpy.data.objects.new("Camera", lens)
    scene.collection.objects.link(cam)
    scene.camera = cam
    return dict(camera=cam, metal=[amount for _, amount in made.values()], lights=relief.lights(scene, data),
                warm_at=relief.coin_tops(data)[1], samples=scene.cycles.samples,
                wrist=relief.place(data["size"], *spec["swing"]["wrist"], 0.0)[:2])


def apply(scene, rig, s):
    # The hand turned one way is the camera and the lights turned the other way about the same line.
    about, stage = rig["wrist"], -s["turn"]
    cam = rig["camera"]
    cam.data.lens = s["lens"]
    cam.location = turned(relief.from_side(s["round_"], s["up"], s["span"] * s["lens"] / SENSOR, s["towards"]), about, stage)
    # Set as two turns rather than by aiming, because aiming has no answer for "which way is up" from straight above.
    cam.rotation_euler = (math.radians(90 - s["up"]), 0.0, math.radians(s["round_"] + stage))
    cam.data.dof.aperture_fstop = s["fstop"]
    cam.data.dof.focus_distance = (Vector(cam.location) - Vector(s["sharp"])).length
    for amount in rig["metal"]:
        amount.default_value = s["metal"]
    scene.world.node_tree.nodes["Background"].inputs["Strength"].default_value = relief.WORLD * s["light"]
    for name, round_, up, dist, watts, width, token in relief.LIGHTS:
        light = rig["lights"][name]
        light.location = turned(relief.from_side(round_, up, dist), about, stage)
        xyn.aim(light, turned(rig["warm_at"] if name == "Warm" else (0, 0, 0), about, stage))
        light.data.energy = watts * s["light"] * s["power"].get(name, 1.0)
    scene.cycles.seed = s["seed"]
    # Until the camera moves the frame is the flat drawing, or all but: there is next to nothing to shade and no
    # noise to clean up. Such a frame is given every sample at every pixel, so its edges come out smooth, and it
    # is kept from the noise filter, which would soften its fine lines.
    scene.cycles.samples = max(rig["samples"], FLAT_SAMPLES) if s["held"] else rig["samples"]
    scene.cycles.use_adaptive_sampling = not s["held"]
    scene.cycles.use_denoising = not s["held"]


def wanted(text, spec):
    """--frames as a list of (phase, number)."""
    counts, out = spec["phases"], []
    for item in (part.strip() for part in text.split(",")):
        if item == "lines":
            out.append(("lines", 0))
        elif item == "joints":
            out += [("rise", counts["rise"]), ("loop", counts["loop"])]
        elif item in ("rise", "loop"):
            out += [(item, n) for n in range(counts[item])]
        else:
            phase, _, run = item.partition(":")
            first, _, last = run.partition("-")
            if phase not in ("rise", "loop") or not first.isdigit() or (last and not last.isdigit()):
                sys.exit(f"--frames: cannot read {item!r}; use lines, rise, loop, joints, rise:12 or loop:0-23")
            out += [(phase, n) for n in range(int(first), int(last or first) + 1)]
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--frames", default="lines,rise,loop,joints", help="which frames to render")
    parser.add_argument("--width", type=int, default=960, help="frame width; the frame is 16:9")
    parser.add_argument("--skip-existing", action="store_true", help="leave frames an earlier run already wrote")
    args = xyn.script_args(parser)
    spec, data = json.loads(SPEC.read_text()), json.loads(relief.SOURCE.read_text())
    if args.width % 16:
        sys.exit("--width has to be a multiple of 16, so that the frame is exactly 16:9")
    at = spec["swing"]["at"]
    if at[0] != [0, 0] or at[-1] != [1, 0] or any(a[0] >= b[0] for a, b in zip(at, at[1:])):
        sys.exit(f"{SPEC}: \"at\" of the swing has to go from [0, 0] to [1, 0], each place later in the loop than the one "
                 "before, so that the loop starts and ends with the hand at rest")
    height = args.width * 9 // 16
    todo = wanted(args.frames, spec)

    scene = xyn.reset_scene(args.width, height, args.samples, transparent=False, force_cpu=args.cpu)
    scene.render.use_persistent_data = True   # the relief does not change, so it is prepared once
    note = args.out / "frames.json"
    settings = dict(width=args.width, height=height, samples=args.samples, device="CPU" if args.cpu else scene.cycles.device,
                    blender=bpy.app.version_string, inputs=inputs())
    # The frames an earlier run wrote into this folder belong with the new ones only if nothing they are made
    # from has changed since. If something has, the list starts again and the old pictures are no longer on it.
    before = json.loads(note.read_text()) if note.exists() else {}
    same = bool(before) and all(before.get(key) == value for key, value in settings.items())
    if args.skip_existing and before and not same:
        sys.exit(f"{note} is from a run with another size, other samples, another device or other inputs (the spec, the drawing, "
                 "the tokens, the scripts or Blender have changed since); render into an empty folder or drop --skip-existing")
    done = {name: took for name, took in before["frames"].items() if (args.out / name).exists()} if same else {}
    skip = set(done) if args.skip_existing else set()

    rig = stage(scene, data, spec)
    fills = [obj for obj in scene.objects if obj.name.split("-")[0] in ("cuff", "hand", "coin")]
    # A whole run begins with the frame of the lines, and a run's first render stays with the frames after it in
    # two ways. Cycles sets up its pattern of samples for it and keeps it: with fewer samples than FLAT_SAMPLES, a
    # frame had other grain along its edges in a run that began with it. And the lines hide the hand, the cuff and
    # the coins' faces: where a run's first render showed them and the lines came later, the frames after the
    # lines differed from the same frames before it, at 1280 x 720 in 61 pixels by 1 of 255. Where the first
    # render is the lines, the frames before and after a later frame of the lines are the same. So a run that
    # does not begin with the lines (it carries on an earlier run, or was asked for the loop alone, or for the
    # loop first) renders the lines once and throws the picture away. Its frames are then those of a whole run,
    # pixel for pixel.
    primed = False
    for phase, number in todo:
        name = "lines.png" if phase == "lines" else f"{phase}_{number:03d}.png"
        if name in skip:
            continue
        frame = state("rise" if phase == "lines" else phase, number, spec, data)
        if not primed and phase != "lines":
            apply(scene, rig, state("rise", 0, spec, data))
            for obj in fills:
                obj.hide_render = True
            bpy.ops.render.render(write_still=False)
            print("[xyn] rendered the lines once first, as a whole run does, and threw the picture away")
        primed = True
        began = time.time()
        apply(scene, rig, frame)
        for obj in fills:
            obj.hide_render = phase == "lines"
        xyn.render_to(scene, args.out / name)
        done[name] = round(time.time() - began, 1)
        note.write_text(json.dumps(dict(settings, frames=dict(sorted(done.items()))), indent=1) + "\n")
        print(f"[xyn] wrote {name} in {done[name]} s")
    print(f"[xyn] {len(done)} frames are in {args.out}")


if __name__ == "__main__":
    main()
