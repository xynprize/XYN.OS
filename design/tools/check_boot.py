#!/usr/bin/env python3
"""Check that the Xyn.OS boot sequence holds together.

design/blender/boot_sequence.py renders the 3D frames and design/tools/build_boot.py puts the sequence together.
This tool asks whether the pieces meet: whether the 3D part starts on the founder's drawing, whether the loop
closes, whether the hand swings as far as the spec says and stays in the frame and clear of the row of steps,
whether the flat phases join the 3D ones without a jump, and whether it all ends on the logo.

Usage:
    python3 design/tools/check_boot.py            # renders the seven frames it needs, small, then checks
    python3 design/tools/check_boot.py FRAMES     # checks a folder boot_sequence.py rendered earlier

Needs Pillow, numpy and CairoSVG. To render it also needs Blender: either this Python has the `bpy` module, or
`blender` is on the PATH. With neither it exits 2 and says the check did not run.

It asks thirteen questions:

  1. Did the script render the frames? It builds the relief with hand_relief.py, which stops by itself if the
     relief is not the drawing.
  2. Is the first frame of the rise the drawing, placed where design/boot/sequence.json says? CairoSVG draws
     design/brand/hand-coins-on-dark.svg in that place. Two pixels or more inside any flat colour, the frame
     must be that colour to within the grain the renderer adds. The two programs smooth an edge differently, so
     both pictures are then given the same slight blur, after which no pixel may be far off.
  3. Do the joints hold? The frame after the last of the rise, and the frame after the last of the loop, must
     both be the first frame of the loop again, pixel for pixel. That is asked of frames a processor rendered, as
     the check's own are. A graphics card does not render a frame the same twice: where frames.json gives the
     device as GPU, which is what boot_sequence.py writes for a card, a joint may differ from the first frame by
     what two renders of one frame differ by there (CARD_PIXELS and CARD_OFF below), and by no more.
  4. Do the flat phases meet the 3D ones? The print has to open on the bare ground and end on the first frame of
     the rise. The resolve has to open on that frame. And the 3D frames have to be played in an order in which
     each one is the neighbour of the one before.
  5. Does it end on the logo? This tool draws design/brand/xyn-os-on-dark.svg where the spec puts it and lays
     the last frame over that.
  6. Does the row of steps only ever fill? Read from the frames themselves: the lit steps are always the first
     few, their number never falls, none is lit in the first frame and all sixteen in the last, and the
     sixteenth lights as the logo's dot does.
  7. Does the hand swing as far as the spec says? The coins are found by their colour. In the frame where the
     spec turns the hand furthest to the left they must lie left of where they rest, and right of it in the
     frame where the spec turns it furthest to the right, by a share of the frame's width for every degree.
  8. Does the hand stay in the frame? Along the frame's edge, every frame of the loop that is there must show the
     bare ground that the frame at rest shows.
  9. Does the hand stay clear of the row of steps? Where build_boot.py draws the row, and for a margin above it
     and beside it, every frame of the loop that is there must show the bare ground that the frame at rest shows.
 10. Does the swing move without a jolt? Asked only of a folder that holds the whole loop: all the way round it,
     the coins' step from one frame to the next may change only a little.
 11. Does the builder put the clip and the storyboard in place together, or neither? build_boot.py's own way of
     doing that is run on small files in a folder of its own. Where one of the two cannot be put in its place,
     both places must hold what they held before. And whatever else lies in the folder must be left as it is,
     also when it has a name the builder once gave its own spare files: the builder may write over, move and
     remove only what it made itself.
 12. Were the frames rendered from the files that are here? frames.json has to hold a code for each of the six
     files a frame is made from (the spec, the traced drawing, the tokens, boot_sequence.py and the two scripts
     it imports), and each has to be the code of the file as it is now. And does the builder refuse frames that
     were not? build_boot.py is run on small folders of its own whose frames.json says nothing of the files, or
     names another spec or another script: it has to stop before anything else and write nothing. Where
     frames.json holds the codes of the files that are here it has to go on.
 13. Does the storyboard show the swing as the spec gives it? The builder is asked for the storyboard's frames
     under the spec's swing and under four others: the other way round, to the left only, to the right only and
     to neither side. Its frames have to come in the order the clip plays them, an end of the swing has to be
     there for each side the hand turns to and for no other, and what is said of it has to name that side.

Exits 1 if the render fails or an answer is no.
"""
import contextlib
import copy
import hashlib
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

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_boot  # noqa: E402

REPO = build_boot.REPO
SCRIPT = REPO / "design" / "blender" / "boot_sequence.py"
DRAWING = REPO / "design" / "brand" / "hand-coins-on-dark.svg"

WIDTH, SAMPLES = 960, 8     # what the check renders at; the limits below were set at this size
# The files a frame is made from. boot_sequence.py has to write a code for each of them into frames.json.
MADE_FROM = ("design/boot/sequence.json", "design/brand/src/hand-coins.paths.json", "design/tokens/xyn.tokens.json",
             "design/blender/boot_sequence.py", "design/blender/hand_relief.py", "design/blender/xyn_common.py")
NEEDED = ("lines", "rise_000", "loop_000")
INSIDE = 2                  # pixels inside a flat colour before the frame must show that colour
GRAIN = 2                   # the renderer's dither moves a flat colour by at most this, of 255
BLUR = 1.5                  # both pictures are blurred by this many pixels before their edges are compared
# Limits, set a little outside what the sequence reached (see docs/design/11-boot-sequence.md).
FAR_OFF = 12                # after the blur, no pixel of the first frame may differ from the drawing by more, of 255
MOST_MEAN = 0.3             # and the mean difference must stay under this
LOGO_OFF = 2                # no pixel of the last frame may differ from the logo by more
SWING = (0.0032, 0.0048)    # for a degree of the swing the coins go sideways by a share of the frame's width between these
EDGE = 0.02                 # this share of the frame along each of its edges has to stay bare ground through the swing
CLEAR = 0.03                # and so has the row of steps' place, with this share of the frame's height above it and beside it
EDGE_OFF = 12               # in both, no pixel may differ from the frame at rest by more, nor be brighter than BARE at rest
BARE = 48                   # the bare ground there is nowhere brighter than this, of 255
CARD_PIXELS = 0.0005        # at a joint of frames a graphics card rendered, at most this share of the pixels may differ
CARD_OFF = 1                # and none by more than this, of 255. Measured on an RTX 5070 with OptiX at 960, 1280 and 1920
                            # wide: two renders of one frame differ in 0.005% to 0.008% of the pixels, never by more than 1
MOST_JOLT = 0.0015          # the coins' step from frame to frame may change by this share of the frame's width at most


def render(folder, ends):
    """Run boot_sequence.py for the frames the check needs: the frames it always needs and the loop's frames
    `ends`, where the hand is turned furthest. Returns what went wrong, or an empty string."""
    frames = "lines,rise:0," + ",".join(f"loop:{n}" for n in sorted({0, *ends})) + ",joints"
    tail = ["--", "--frames", frames, "--width", str(WIDTH), "--samples", str(SAMPLES), "--cpu", "--out", str(folder)]
    if importlib.util.find_spec("bpy"):
        command = [sys.executable, str(SCRIPT)] + tail
    elif shutil.which("blender"):
        command = [shutil.which("blender"), "--background", "--python-exit-code", "1", "--python", str(SCRIPT)] + tail
    else:
        print("NOT RUN: this Python has no bpy module and there is no blender on the PATH, so no frame can be rendered.")
        print("         Render them where Blender is and pass the folder: python3 design/tools/check_boot.py FRAMES")
        sys.exit(2)
    ran = subprocess.run(command, capture_output=True, text=True, stdin=subprocess.DEVNULL)
    if ran.returncode != 0:
        last = [line for line in (ran.stdout + ran.stderr).splitlines() if line.strip()][-1:]
        return last[0] if last else f"exit code {ran.returncode}"
    return ""


def inside(mask, by):
    """The pixels of `mask` with at least `by` pixels of it on every side."""
    out = mask
    for _ in range(by):
        inner = np.zeros_like(out)
        inner[1:-1, 1:-1] = out[1:-1, 1:-1] & out[:-2, 1:-1] & out[2:, 1:-1] & out[1:-1, :-2] & out[1:-1, 2:]
        out = inner
    return out


def to_light(shown):
    """Display values (0 to 255) as amounts of light (0 to 1)."""
    v = np.asarray(shown, np.float64) / 255
    return np.where(v <= 0.04045, v / 12.92, ((v + 0.055) / 1.055) ** 2.4)


def to_shown(light):
    v = np.clip(light, 0, 1)
    return 255 * np.where(v <= 0.0031308, v * 12.92, 1.055 * v ** (1 / 2.4) - 0.055)


def blurred(light, by):
    """A picture, as amounts of light, blurred by `by` pixels in both directions."""
    reach = int(np.ceil(3 * by))
    weights = np.exp(-0.5 * (np.arange(-reach, reach + 1) / by) ** 2)
    weights /= weights.sum()
    for axis in (0, 1):
        edge = [(reach, reach) if a == axis else (0, 0) for a in range(light.ndim)]
        wide = np.pad(light, edge, mode="edge")
        light = sum(w * np.take(wide, range(n, n + light.shape[axis]), axis=axis) for n, w in enumerate(weights))
    return light


def drawn(svg, box, size, ground, fine=4):
    """An SVG file drawn by CairoSVG into `box` (left, top, width, height, in pixels, fractions allowed) of a
    frame of `size` in the ground colour. Returns it drawn `fine` times larger, for the caller to reduce."""
    width, height = round(box[2] * fine), round(box[3] * fine)
    art = Image.open(io.BytesIO(cairosvg.svg2png(bytestring=svg.encode(), output_width=width, output_height=height))).convert("RGBA")
    frame = Image.new("RGBA", (size[0] * fine, size[1] * fine), tuple(ground) + (255,))
    frame.alpha_composite(art, (round(box[0] * fine), round(box[1] * fine)))
    return np.asarray(frame.convert("RGB"))


def reduced(picture, fine=4):
    """A picture drawn `fine` times larger, brought down by averaging."""
    tall, wide = picture.shape[0] // fine, picture.shape[1] // fine
    return picture.reshape(tall, fine, wide, fine, 3).mean(axis=(1, 3))


def put_in_place():
    """Run the builder's way of putting the storyboard and the clip in place, on small files in a folder of its own.
    Returns how many cases were run and what did not hold."""
    old, new = (b"the earlier storyboard", b"the earlier clip"), (b"a new storyboard", b"a new clip")
    # Files that are not the build's: a cut and a storyboard someone saved under the names an earlier builder gave
    # its spare files, and a folder like the ones the builder works in, left with a clip in it.
    theirs = {"boot_preview.kept.mp4": b"a cut saved by hand", "boot_preview.part.mp4": b"another cut",
              "boot_storyboard.kept.jpg": b"a storyboard saved by hand", "boot_storyboard.part.jpg": b"another storyboard",
              "boot_preview.build-left": "a folder", "boot_preview.build-left/boot_preview.mp4": b"a clip left in a folder"}
    cases = (   # what the two places hold before, what is written for them, whether it has to stop, what else lies there
        ("both are written over earlier ones", old, new, False, {}),
        ("both are written into an empty folder", (None, None), new, False, {}),
        ("the clip was not written", old, (new[0], None), True, {}),
        ("the clip was not written and there was no storyboard before", (None, old[1]), (new[0], None), True, {}),
        ("the clip's place is a folder", (old[0], "a folder"), new, True, {}),
        ("the writing of the clip breaks off half way", old, (new[0], "breaks off"), True, {}),
        ("both are written where files that are not the build's lie beside them", old, new, False, theirs),
        ("the clip was not written where files that are not the build's lie beside them", old, (new[0], None), True, theirs),
    )
    wrong = []
    with tempfile.TemporaryDirectory() as temp:
        for number, (case, before, written, stops, others) in enumerate(cases):
            folder = Path(temp) / str(number)
            folder.mkdir()
            places = [folder / "boot_storyboard.jpg", folder / "boot_preview.mp4"]
            for name, was in list(zip((place.name for place in places), before)) + list(others.items()):
                if was == "a folder":
                    (folder / name).mkdir()
                elif was is not None:
                    (folder / name).write_bytes(was)
            stopped = False
            try:
                with build_boot.in_place_of(*places) as parts:
                    for part, content in zip(parts, written):
                        if content == "breaks off":
                            part.write_bytes(b"half a clip")
                            sys.exit("the writing broke off")
                        if content is not None:
                            part.write_bytes(content)
            except SystemExit:
                stopped = True
            except Exception as error:      # the builder's own stop is a SystemExit; anything else is a fault
                wrong.append(f"{case}: it broke off with {type(error).__name__}")
                continue
            want = dict(zip((place.name for place in places), before if stops else written))
            want = {name: held for name, held in {**want, **others}.items() if held is not None}
            have = {entry.relative_to(folder).as_posix(): "a folder" if entry.is_dir() else entry.read_bytes() for entry in folder.rglob("*")}
            if stopped != stops:
                wrong.append(f"{case}: it {'stopped' if stopped else 'did not stop'}")
            elif set(have) != set(want):
                wrong.append(f"{case}: the folder then holds {', '.join(sorted(have)) or 'nothing'}")
            elif any(have[name] != held for name, held in others.items()):
                wrong.append(f"{case}: a file that was not the build's has changed")
            elif have != want:
                wrong.append(f"{case}: the two places do not hold what " + ("they held before" if stops else "was written"))
    return len(cases), wrong


def code_here(name):
    """The code boot_sequence.py writes for a file a frame is made from, worked out here from the file as it is."""
    return hashlib.sha256((REPO / name).read_bytes().replace(b"\r\n", b"\n")).hexdigest()[:16]


def frames_from_elsewhere():
    """Run the builder on small folders of its own that hold a frames.json and no pictures. Returns how many cases
    were run and what did not hold.

    Where frames.json does not say that its frames were rendered from the files that are here, the builder has to
    stop for that reason, name the file, and write nothing. Where it does say so, the builder has to go on: it
    then stops only because the pictures are missing."""
    here = {name: code_here(name) for name in MADE_FROM}
    spec, script = MADE_FROM[0], MADE_FROM[3]
    cases = (   # what frames.json holds as its inputs, whether the builder has to refuse the frames, what it has to name
        ("frames.json says nothing of the files, as an earlier boot_sequence.py wrote it", "ec25b8635db42a53", True, "frames.json"),
        ("frames.json has no inputs at all", None, True, "frames.json"),
        ("the spec has changed since the frames were rendered", {**here, spec: "0" * 16}, True, spec),
        ("a script has changed since the frames were rendered", {**here, script: "0" * 16}, True, script),
        ("frames.json holds no code for the spec", {name: code for name, code in here.items() if name != spec}, True, spec),
        ("frames.json names a file by a path that leaves the design", {**here, "design/../design/boot/sequence.json": here[spec]}, True, "not a file of the design"),
        ("frames.json holds the codes of the files that are here", here, False, "missing"),
    )
    wrong = []
    with tempfile.TemporaryDirectory() as temp:
        for number, (case, inputs, refuses, names) in enumerate(cases):
            folder = Path(temp) / str(number)
            folder.mkdir()
            note = dict(width=480, height=270, samples=1, device="CPU", blender="none", inputs=inputs, frames={})
            if inputs is None:
                del note["inputs"]
            (folder / "frames.json").write_text(json.dumps(note), encoding="utf-8")
            argv, said = sys.argv, ""
            sys.argv = ["build_boot.py", str(folder), "--no-clip"]
            try:
                with contextlib.redirect_stdout(io.StringIO()):
                    build_boot.main()
            except SystemExit as stop:
                said = stop.code if isinstance(stop.code, str) else ""
            except Exception as error:      # the builder's own stop is a SystemExit; anything else is a fault
                wrong.append(f"{case}: it broke off with {type(error).__name__}")
                continue
            finally:
                sys.argv = argv
            left = sorted(entry.name for entry in folder.iterdir())
            if left != ["frames.json"]:
                wrong.append(f"{case}: the folder then holds {', '.join(left)}")
            elif not said:
                wrong.append(f"{case}: the builder did not stop")
            elif refuses != ("not rendered from the files that are here" in said):
                wrong.append(f"{case}: the builder " + ("went on to the pictures" if refuses else "refused the frames"))
            elif names not in said:
                wrong.append(f"{case}: the builder did not name {names}")
    return len(cases), wrong


def storyboard_in_turn(seq):
    """Ask the builder for the storyboard's frames under the spec's swing and under four others. Returns how many
    cases were run and what did not hold."""
    at = seq.spec["swing"]["at"]
    cases = (("the swing as the spec has it", at),
             ("the swing the other way round", [[share, -degrees] for share, degrees in at]),
             ("a swing to the left only", [[0, 0], [0.4, -20], [1, 0]]),
             ("a swing to the right only", [[0, 0], [0.6, 20], [1, 0]]),
             ("a swing to neither side", [[0, 0], [1, 0]]))
    plain = sum(1 for _, where, _ in build_boot.BOARD if not isinstance(where, str))
    wrong = []
    for case, places in cases:
        shown = copy.copy(seq)
        shown.spec = {**seq.spec, "swing": {**seq.spec["swing"], "at": places}}
        tiles, ends = shown.board(), build_boot.swing_ends(shown.spec)
        order, says = [index for index, _ in tiles], dict(tiles)
        if order != sorted(set(order)):
            wrong.append(f"{case}: the frames are not in the order the clip plays them ({', '.join(map(str, order))})")
            continue
        if len(tiles) != plain + len(ends):
            wrong.append(f"{case}: {len(tiles)} frames are shown where {plain + len(ends)} are due")
            continue
        swung = sorted((shown.cues.index(("loop", frame)), side) for side, (frame, _) in ends.items())
        for turn, (index, side) in enumerate(swung):
            other = "right" if side == "left" else "left"
            said = says.get(index)
            if said is None:
                wrong.append(f"{case}: the frame where the hand is furthest to the {side} is not shown")
            elif side not in said or other in said:
                wrong.append(f"{case}: the frame where the hand is furthest to the {side} is said to show {said!r}")
            elif turn == 0 and said.startswith("Then"):
                wrong.append(f"{case}: the first end of the swing is said to come after another ({said!r})")
    return len(cases), wrong


def main():
    if len(sys.argv) > 2 or (len(sys.argv) == 2 and sys.argv[1].startswith("-")):
        sys.exit(__doc__)
    failed = []
    ends = build_boot.swing_ends(json.loads(build_boot.SPEC.read_text(encoding="utf-8")))
    widest = tuple(f"loop_{frame:03d}" for frame, _ in ends.values())

    def check(name, ok, detail):
        print(f"{'ok  ' if ok else 'FAIL'} {name}: {detail}")
        if not ok:
            failed.append(name)

    def done():
        print(f"{len(failed)} check(s) failed" if failed else "all checks passed")
        sys.exit(1 if failed else 0)

    with tempfile.TemporaryDirectory() as temp:
        if len(sys.argv) == 2:
            folder = Path(sys.argv[1])
            print(f"     checking {folder}, rendered earlier")
        else:
            folder = Path(temp)
            wrong = render(folder, [frame for frame, _ in ends.values()])
            check("the script builds the relief and renders the frames", not wrong, wrong or f"{WIDTH} wide, {SAMPLES} samples a pixel")
            if wrong:
                done()
        lack = [name for name in NEEDED + widest + ("rise_048", "loop_096") if not (folder / f"{name}.png").exists()]
        if lack or not (folder / "frames.json").exists():
            check("the frames the check needs are there", False, "missing " + ", ".join(lack or ["frames.json"]) + "; render with --frames lines,rise,loop,joints")
            done()
        # 12, its first half. The builder would refuse frames that were rendered from other files. The check goes
        # on and asks the rest of them, so that what such a folder holds is still told.
        other = build_boot.not_from_here(folder)
        try:
            note = json.loads((folder / "frames.json").read_text(encoding="utf-8"))
            codes, device = note.get("inputs"), note.get("device")
        except (OSError, ValueError, AttributeError):
            codes = device = None
        if isinstance(codes, dict):
            other += [f"frames.json holds no code for {name}" for name in MADE_FROM if name not in codes]
            other += [f"{name} is not the file here by the check's own code" for name in MADE_FROM
                      if name in codes and (REPO / name).is_file() and codes[name] != code_here(name) and not any(name in why for why in other)]
        check("the frames were rendered from the files that are here", not other, "; ".join(dict.fromkeys(other)) or
              f"frames.json holds a code for each of the {len(MADE_FROM)} files a frame is made from (the spec, the traced drawing, "
              "the tokens and the three scripts), and each is the code of the file as it is now")
        try:
            seq = build_boot.Sequence(folder)
        except AssertionError as error:       # the builder's own stop: something does not fit the time it is given
            check("the sequence fits its phases", False, str(error))
            done()
        size, spec, counts = (seq.width, seq.height), seq.spec, seq.spec["phases"]
        ground = [int(v) for v in seq.ground]
        first, rest = np.rint(seq.shot("rise_000")).astype(int), np.rint(seq.shot("loop_000")).astype(int)

        # 2. The first frame of the rise is the drawing, where the spec puts it.
        text = DRAWING.read_text(encoding="utf-8")
        wide, tall = (float(v) for v in re.search(r'viewBox="0 0 ([\d.]+) ([\d.]+)"', text).groups())
        high = spec["drawing"]["height"] * size[1]
        box = ((size[0] - high * wide / tall) / 2, spec["drawing"]["top"] * size[1], high * wide / tall, high)
        large = drawn(text, box, size, ground)
        plain = np.asarray(Image.fromarray(large).resize(size, Image.BOX)).astype(int)     # as a 2D renderer shows it
        colours = {"ground": seq.ground, **{name: build_boot.rgb(path) for name, path in
                   (("cuff", "color.bg.raised"), ("hand", "color.bg.chassis"), ("line", "color.step.onA"),
                    ("coin", "color.step.softB"), ("line-coin", "color.step.onB"))}}
        wrong, counted, without = [], 0, []
        for name, value in colours.items():
            deep = inside((plain == [int(v) for v in value]).all(axis=2), INSIDE)
            if not deep.any():
                without.append(name)
                continue
            counted += int(deep.sum())
            off = np.abs(first - [int(v) for v in value]).max(axis=2)[deep]
            if off.max() > GRAIN:
                wrong.append(f"{name}: {int((off > GRAIN).sum()):,} of {int(deep.sum()):,} pixels are off by more than {GRAIN}, by up to {int(off.max())}")
        check("the first frame shows the drawing's flat colours", not wrong and "ground" not in without and len(without) <= 2,
              "; ".join(wrong) or f"{counted:,} pixels lie {INSIDE} or more inside a flat colour and all are within {GRAIN} of it"
              + (f" (at this size no pixel lies that deep in: {', '.join(without)})" if without else ""))
        want = to_shown(blurred(reduced(to_light(large)), BLUR))
        got = to_shown(blurred(to_light(first), BLUR))
        off = np.abs(got - want).max(axis=2)
        worst = np.unravel_index(off.argmax(), off.shape)
        check("the first frame is the drawing where the spec puts it", off.max() <= FAR_OFF and off.mean() <= MOST_MEAN,
              f"after the same blur the furthest pixel is {off.max():.1f} of 255 off, at ({worst[1]}, {worst[0]}), "
              f"and the mean is {off.mean():.3f} (limits {FAR_OFF} and {MOST_MEAN})")

        # 3. The joints. A processor repeats a frame to the pixel. A graphics card does not, so less is asked of frames
        # whose frames.json gives the device as GPU. Any other word there, or none, is asked for exact joints.
        on_card = device == "GPU"
        for name, what in ((f"rise_{counts['rise']:03d}", "the rise ends where the loop begins"),
                           (f"loop_{counts['loop']:03d}", "the loop ends where it begins")):
            off = np.abs(np.rint(seq.shot(name)).astype(int) - rest).max(axis=2)
            differ, most = int((off > 0).sum()), int(off.max())
            if not differ:
                check(what, True, f"{name} is loop_000 again, pixel for pixel")
            elif on_card:
                check(what, differ <= CARD_PIXELS * off.size and most <= CARD_OFF,
                      f"{differ:,} of the {off.size:,} pixels of {name} differ from loop_000, by up to {most} of 255 (limits "
                      f"{CARD_PIXELS:.2%} of the pixels and {CARD_OFF}); frames.json gives the device as GPU, and a graphics card "
                      "does not render a frame the same twice")
            else:
                check(what, False, f"{differ:,} pixels of {name} differ from loop_000, by up to {most}")

        # 4. The flat phases meet the 3D ones, and the 3D frames are played in order.
        def shown(cue):
            return np.rint(seq.picture(seq.cues.index(cue))).astype(int)

        wrong = []
        for cue, expect, what in ((("print", 0), np.broadcast_to(ground, first.shape), "the print does not open on the bare ground"),
                                  (("print", counts["print"] - 1), first, "the print does not end on the first frame of the rise"),
                                  (("resolve", 0), first, "the resolve does not open on the first frame of the rise")):
            differ = int((np.abs(shown(cue) - expect).max(axis=2) > 0).sum())
            if differ:
                wrong.append(f"{what} ({differ:,} pixels differ)")
        check("the flat phases meet the 3D frames", not wrong, "; ".join(wrong) or
              "the print opens on bare ground and ends on rise_000, and the resolve opens on rise_000, pixel for pixel")

        def place(name):
            """A 3D frame as a place on the path: the rise is 0 to its length, and the loop goes on from there."""
            phase, number = name.split("_")
            return int(number) if phase == "rise" else counts["rise"] + int(number)

        sources = [seq.source(index) for index in range(len(seq.cues))]
        jumps, pairs = [], 0
        for index in range(1, len(sources)):
            a, b = sources[index - 1], sources[index]
            if a and b:
                pairs += 1
                step = place(b) - place(a)
                ring = counts["loop"]                         # the loop's last frame is followed by its first
                both_loop = min(place(a), place(b)) >= counts["rise"]
                if not (abs(step) == 1 or (both_loop and step == 1 - ring)):
                    jumps.append(f"{a} is followed by {b}")
        edges = [sources[seq.cues.index(("print", counts["print"] - 1)) + 1], sources[seq.cues.index(("resolve", 0)) - 1]]
        check("the 3D frames are played in order", not jumps and edges == ["rise_000", "rise_000"] and pairs > 0,
              "; ".join(jumps[:3]) or (f"each of the {pairs + 1} is a neighbour of the one before; they start and end on rise_000"
                                       if edges == ["rise_000", "rise_000"] else f"the 3D frames start on {edges[0]} and end on {edges[1]}"))

        # For the rest every frame of the clip is built. A 3D frame that was not rendered is stood in for by the
        # first one: the row of steps is laid over the picture and does not depend on it.
        absent = sorted({name for name in sources if name and not (folder / f"{name}.png").exists()})
        if absent:
            real = seq.shot
            seq.shot = lambda name: real(name if (folder / f"{name}.png").exists() else "rise_000")
            print(f"     {len(absent)} of the 3D frames are not in this folder; the row of steps is read over rise_000 in their place")

        # 5. It ends on the logo.
        logo = build_boot.LOGO.read_text(encoding="utf-8")
        _, _, wide, tall = (float(v) for v in re.search(r'viewBox="([-\d.]+) ([-\d.]+) ([\d.]+) ([\d.]+)"', logo).groups())
        across = spec["logo"]["width"] * size[0]
        box = (spec["logo"]["middle"][0] * size[0] - across / 2, spec["logo"]["middle"][1] * size[1] - across * tall / wide / 2,
               across, across * tall / wide)
        with_dot = reduced(drawn(logo, box, size, ground))
        no_dot = reduced(drawn(re.sub(r'<path id="dot"[^>]*/>', "", logo), box, size, ground))
        dot = np.abs(with_dot - no_dot).max(axis=2) > 64          # the pixels the dot colours
        left, top, _, cover = seq.row(spec["steps"]["count"])
        band = np.zeros(size[::-1], bool)
        band[top:top + cover.shape[0], left:left + cover.shape[1]] = True
        last = seq.frame(len(seq.cues) - 1).astype(int)
        off = np.where(band, 0, np.abs(last - with_dot).max(axis=2))
        worst = np.unravel_index(off.argmax(), off.shape)
        check("the last frame is the logo where the spec puts it", off.max() <= LOGO_OFF and dot.any(),
              f"outside the row of steps the furthest pixel is {off.max():.1f} of 255 off, at ({worst[1]}, {worst[0]}) (limit {LOGO_OFF}); "
              f"the dot is {int(dot.sum())} pixels")

        # 6. The row of steps, read from the frames.
        meta = json.loads(build_boot.STEPS.with_suffix(".json").read_text(encoding="utf-8"))
        gap, group = (float(build_boot.token(f"size.step.{key}").rstrip("px")) for key in ("gap", "groupGap"))
        count = spec["steps"]["count"]
        lefts = [k * (meta["stepWidth"] + gap) + (k // 4) * group for k in range(count)]
        long = lefts[-1] + meta["stepWidth"]
        scale = spec["steps"]["width"] * size[0] / long
        middle = spec["steps"]["middle"][1] * size[1]
        spots = []
        for k in range(count):
            x = spec["steps"]["middle"][0] * size[0] - long * scale / 2 + (lefts[k] + meta["stepWidth"] / 2) * scale
            spots.append((slice(round(middle - meta["stepHeight"] * scale / 4), round(middle + meta["stepHeight"] * scale / 4) + 1),
                          slice(round(x - meta["stepWidth"] * scale / 4), round(x + meta["stepWidth"] * scale / 4) + 1)))
        # What a step looks like lit, soft and off is taken from the sprite sheet: the middle of each of its cells.
        sheet = np.asarray(Image.open(build_boot.STEPS).convert("RGB")).astype(float)
        cell = (round(meta["cellWidth"] * meta["scale"]), round(meta["cellHeight"] * meta["scale"]))
        looks = {}
        for at, state in enumerate(meta["states"]):
            looks[state] = sheet[cell[1] // 4:3 * cell[1] // 4, at * cell[0] + 3 * cell[0] // 8:at * cell[0] + 5 * cell[0] // 8].mean()
        lit, dotted, wrong = [], [], []
        for index in range(len(seq.cues)):
            frame = seq.frame(index).astype(float)
            states = []
            for k, (rows, cols) in enumerate(spots):
                side = "AB"[(k // 4) % 2]
                bright = frame[rows, cols].mean()
                states.append(min(("lit", "soft", "off"), key=lambda s: abs(looks[{"lit": "on", "soft": "soft", "off": "off"}[s] + side] - bright)))
            n = sum(1 for s in states if s == "lit")
            if states[:n] != ["lit"] * n or "lit" in states[n:]:
                wrong.append(f"at frame {index} the lit steps are not the first {n}")
            if lit and n < lit[-1]:
                wrong.append(f"at frame {index} the lit steps fall from {lit[-1]} to {n}")
            lit.append(n)
            # How far the dot is lit: where its pixels stand between the logo without it and the logo with it.
            span = (with_dot - no_dot)[dot]
            dotted.append(float(((frame[dot] - no_dot[dot]) * span).sum() / (span * span).sum()))
        if lit[0] != 0 or lit[-1] != count:
            wrong.append(f"{lit[0]} steps are lit in the first frame and {lit[-1]} in the last")
        check("the row of steps only ever fills", not wrong, "; ".join(wrong[:3]) or
              f"over {len(lit)} frames the lit steps are always the first few and go from 0 to {count} without falling back")
        if count in lit:
            at = lit.index(count)
            later = min(at + spec["fps"] // 2, len(lit) - 1)
            together = at > 0 and dotted[at - 1] < 0.02 and dotted[later] > 0.98
            check("the sixteenth step lights as the dot does", together,
                  f"it lights at frame {at}; the dot is {dotted[at - 1] * 100:.0f}% lit the frame before and {dotted[later] * 100:.0f}% half a second later")

        # 7 to 10. The swing, read from the loop's frames that are here: where the coins are, and what the frame's
        # edge and the row of steps' place show. The coins are the pixels with much more red than blue.
        tall, wide = rest.shape[:2]
        edge = np.zeros((tall, wide), bool)
        edge[:, :max(1, round(EDGE * wide))] = edge[:, -max(1, round(EDGE * wide)):] = True
        edge[:max(1, round(EDGE * tall))] = edge[-max(1, round(EDGE * tall)):] = True
        rows, columns, margin = np.nonzero(band.any(axis=1))[0], np.nonzero(band.any(axis=0))[0], round(CLEAR * tall)
        near_row = np.zeros((tall, wide), bool)       # the row of steps is drawn below everything else, so nothing is asked below it
        near_row[max(0, rows[0] - margin):rows[-1] + 1, max(0, columns[0] - margin):columns[-1] + 1 + margin] = True
        here = [name for name in (f"loop_{n:03d}" for n in range(counts["loop"]))
                if f"{name}.png" in seq.listed and (folder / f"{name}.png").exists()]
        coins, off_edge, off_row = {}, {}, {}
        for name in here:
            shot = np.rint(seq.shot(name)).astype(int)
            gold = (shot[..., 0] > 120) & (shot[..., 0] - shot[..., 2] > 60)
            coins[name] = float(np.nonzero(gold)[1].mean()) / wide if gold.sum() * 200 > gold.size else None
            off = np.abs(shot - rest).max(axis=2)
            off_edge[name], off_row[name] = int(off[edge].max()), int(off[near_row].max())
        if None in coins.values():
            lost = [name for name in here if coins[name] is None]
            check("the coins are found by their colour", False, f"in {', '.join(lost[:3])} under 0.5% of the pixels have much more red than blue")
            done()

        wrong, told = [], []
        for side, (frame, degrees) in ends.items():
            moved = coins[f"loop_{frame:03d}"] - coins["loop_000"]
            a_degree = moved / degrees          # below zero is to the left for both, so this is above zero when the side is right
            told.append(f"{abs(moved) * 100:.1f}% of the frame's width to the {'left' if moved < 0 else 'right'} where the spec turns "
                        f"the hand {abs(degrees):g} degrees to the {side} (loop_{frame:03d}), {a_degree * 100:.2f}% a degree")
            if not SWING[0] <= a_degree <= SWING[1]:
                wrong.append(told[-1])
        if ends:
            check("the hand swings as far as the spec says", not wrong,
                  ("the coins go " + "; ".join(wrong or told) + f" (limits {SWING[0] * 100:.2f}% and {SWING[1] * 100:.2f}% a degree, to the side the spec says)"))
        else:
            print("     the spec turns the hand to neither side, so the swing was not checked")

        bright = int(rest.max(axis=2)[edge].max())
        worst = max(here, key=lambda name: off_edge[name])
        check("the hand stays in the frame through the swing", bright <= BARE and off_edge[worst] <= EDGE_OFF,
              f"along the frame's edge ({EDGE * 100:g}% of it) the frame at rest is nowhere brighter than {bright} of 255 (limit {BARE}), and the "
              f"{len(here)} frames of the loop that are here differ from it there by at most {off_edge[worst]}, in {worst} (limit {EDGE_OFF})")

        bright = int(rest.max(axis=2)[near_row].max())
        worst = max(here, key=lambda name: off_row[name])
        check("the hand stays clear of the row of steps through the swing", bright <= BARE and off_row[worst] <= EDGE_OFF,
              f"where the row of steps is drawn, and for {CLEAR * 100:g}% of the frame's height above it and beside it, the frame at rest is "
              f"nowhere brighter than {bright} of 255 (limit {BARE}), and the {len(here)} frames of the loop that are here differ from it "
              f"there by at most {off_row[worst]}, in {worst} (limit {EDGE_OFF})")

        if len(here) == counts["loop"]:
            along = np.array([coins[name] for name in here])
            step = np.diff(np.append(along, along[0]))               # the last step is the one back to the start
            jolt = np.abs(np.diff(np.append(step, step[0])))         # jolt[n] is the change of step at frame n + 1
            check("the swing has no jolt in it", jolt.max() <= MOST_JOLT,
                  f"all the way round the loop the coins' step from one frame to the next changes by at most {jolt.max() * 100:.3f}% of the "
                  f"frame's width, at frame {(int(jolt.argmax()) + 1) % counts['loop']} (limit {MOST_JOLT * 100:.2f}%); the largest step is {np.abs(step).max() * 100:.2f}%")
        else:
            print(f"     {len(here)} of the loop's {counts['loop']} frames are here, so whether the swing moves without a jolt was not asked")

        # 11. The builder's two files.
        cases, wrong = put_in_place()
        check("the builder puts the storyboard and the clip in place together or not at all", not wrong, "; ".join(wrong) or
              f"in {cases} cases on files of its own: where both were written both are in place and nothing of the build's is "
              "left beside them, where one could not be put in its place both places hold what they held before, and "
              "files that were not the build's are as they were, whatever their names")

        # 12, its second half. The builder and frames that were not rendered from the files here.
        cases, wrong = frames_from_elsewhere()
        check("the builder refuses frames that were not rendered from the files here", not wrong, "; ".join(wrong) or
              f"in {cases} cases on folders of its own: where frames.json says nothing of the files, lacks the spec, or holds another "
              "code for the spec or for a script, the builder stops before anything else, names the file and writes nothing; "
              "where it holds the codes of the files that are here the builder goes on to the pictures")

        # 13. The storyboard's frames under other swings.
        cases, wrong = storyboard_in_turn(seq)
        check("the storyboard shows the swing in the order the spec gives it", not wrong, "; ".join(wrong) or
              f"under {cases} swings (the spec's, the other way round, to the left only, to the right only, to neither side) its frames "
              "come in the order the clip plays them, an end of the swing is shown for each side the hand turns to and for no "
              "other, and what is said of it names that side")
        done()


if __name__ == "__main__":
    main()
