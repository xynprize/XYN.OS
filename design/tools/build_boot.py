#!/usr/bin/env python3
"""Put the Xyn.OS boot sequence together from its 3D frames, and make a preview clip and a storyboard of it.

    blender --background --python-exit-code 1 --python design/blender/boot_sequence.py -- --out build/design/boot --width 1280 --samples 32
    python3 design/tools/build_boot.py build/design/boot

The sequence, with the lengths design/boot/sequence.json gives:

  print     Steps of the channel rack fall down the frame in columns, silver and gold by turns of four as in
            the rack. Where the head of a column passes, that cell of the founder's drawing is printed: its
            lines first, then the hand, the cuff and the coins fill in.
  rise      The 3D frames. The flat drawing turns to metal and the camera comes down.
  loop      The 3D frames. The hand swings from side to side for as long as the boot takes. The preview plays it
            twice.
  settle    The rise played backwards: it lies down flat again.
  resolve   The steps fall once more and print the Xyn.OS logo over the drawing. The logo's amber dot lights last.

A row of sixteen steps along the bottom is the progress of the boot. It fills from the left, and the sixteenth
step lights together with the logo's dot.

The flat phases are made here from two of the 3D frames (the first frame of the rise, and that frame with only
the lines), so the picture does not change by a single pixel where a flat phase meets a 3D one.

Only the frames that frames.json lists are used. boot_sequence.py lists there the frames that were made from the
same spec, drawing, tokens and scripts, so a picture left in the folder by an earlier run is refused, not shown.
It also writes there a code for each of those files. This tool works the codes out again from the files it finds,
and stops before anything is written if one differs or is not there: the frames were then rendered from another
spec, drawing, tokens or scripts, and the storyboard would caption them as what the spec says today.

Writes boot_preview.mp4 (needs ffmpeg) and boot_storyboard.jpg into the folder of the frames, or to --clip and
--storyboard. Needs Pillow, numpy and CairoSVG.

A build that stops leaves the clip and the storyboard of an earlier build as they were. The two places and every 3D
frame the build is made from are looked at before anything is written. Each of the two files is then written in a
folder the build makes for it beside its place, such as boot_preview.build-k3x9a2qf, and both are put in their places
when both are whole: both, or neither. The file a place held waits in that folder until both are in place, and is
moved back if one of them cannot be put there. The folders are new, and the build removes them at the end. So it
writes over, moves and removes only what it made itself: no other file beside the two places is touched, whatever
its name.
"""
import argparse
import contextlib
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path, PurePosixPath

import cairosvg
import numpy as np
from PIL import Image, ImageDraw, ImageFont

REPO = Path(__file__).resolve().parents[2]
SPEC = REPO / "design" / "boot" / "sequence.json"
TOKENS = REPO / "design" / "tokens" / "xyn.tokens.json"
LOGO = REPO / "design" / "brand" / "xyn-os-on-dark.svg"
STEPS = REPO / "design" / "assets" / "skin" / "steps@3x.png"
FONT = REPO / "design" / "preview" / "fonts" / "BarlowSemiCondensed-600.woff2"
GROUND = "color.bg.well"    # the plate under the relief, and the colour the logo stands on

# The falling steps. The frame is a grid of cells, each one a step of the rack in its pitch (14 wide in 18, 24
# high in 28, corners of 4), so 80 across a 16:9 frame makes 29 down.
COLUMNS, ROWS = 80, 29
STEP = dict(pitch=(18.0, 28.0), size=(14.0, 24.0), radius=4.0)
# A cell's life, in frames after the head of its column prints it: lit, then soft, then dark, then fading out.
LIT, SOFT, DARK, GONE = 1.0, 3.0, 6.0, 10.0
# Each column starts up to `wait` frames late and falls between `slow` and `fast` rows a frame. Nothing is printed
# in a phase's first frame, so the print opens on the bare ground and the resolve on the drawing lying flat.
PRINT_FALL = dict(wait=14.0, slow=1.0, fast=1.6, salt=1)
LOGO_FALL = dict(wait=8.0, slow=1.2, fast=1.8, salt=2)
FILL = (44, 62)   # the frames of the print between which the hand, the cuff and the coins fill in
DOT = (44, 52)    # the frames of the resolve between which the logo's dot lights

# The storyboard: which frames, and what each one shows. The falling steps are timed in frames, so a frame of the
# print or the resolve is counted from the start of its phase, and -1 is its last frame. The rise and the loop are
# timed in shares of their length, so a frame of theirs is given as a share. The two ends of the swing are named:
# `left` and `right` are the frames at which the spec turns the hand furthest to that side, and what they show is
# said in SWINGS: the first line for the side the spec turns the hand to first, the second for the other. A phase
# that is not played is left out, and so is a side the swing does not go to. The frames are shown in the order
# in which the clip plays them.
BOARD = (
    ("print", 34, "The drawing prints in, its lines first"),
    ("print", -1, "Then the hand, the cuff and the coins fill in"),
    ("rise", 28 / 48, "It turns to metal as the camera comes down"),
    ("loop", 0.0, "It rests here, and the loop begins"),
    ("loop", "left", None),
    ("loop", "right", None),
    ("resolve", 16, "It lies flat again and the logo prints over it"),
    ("resolve", -1, "The amber dot lights with the sixteenth step"),
)
SWINGS = ("The hand swings to the {side} to show the coins", "Then across to the {side}, and back to rest")
# The files a frame is made from that this tool reads too. frames.json has to hold a code for each of them.
READ_HERE = ("design/boot/sequence.json", "design/tokens/xyn.tokens.json")


def token(path):
    node = json.loads(TOKENS.read_text(encoding="utf-8"))
    for key in path.split("."):
        node = node[key]
    return node["$value"]


def rgb(path):
    code = token(path).lstrip("#")
    return [int(code[i:i + 2], 16) for i in (0, 2, 4)]


def smoother(x):
    """0 to 1 as x goes 0 to 1, starting and ending at rest."""
    x = min(max(x, 0.0), 1.0)
    return x * x * x * (x * (x * 6 - 15) + 10)


def swing_ends(spec):
    """The frames of the loop at which the hand is turned furthest: {"left": (frame, degrees), "right": (frame,
    degrees)}, without a side the swing does not go to. Below zero its fingers are to the viewer's left."""
    at, long = spec["swing"]["at"], spec["phases"]["loop"]
    ends = {"left": min(at, key=lambda place: place[1]), "right": max(at, key=lambda place: place[1])}
    return {side: (min(round(share * long), long - 1), degrees) for side, (share, degrees) in ends.items() if degrees}


def code_of(path):
    """A short code for a file that changes when the file does. boot_sequence.py writes one into frames.json for
    each file a frame is made from (its inputs). Line endings do not count: a checkout on Windows may give a file
    other ones than the checkout that rendered."""
    return hashlib.sha256(Path(path).read_bytes().replace(b"\r\n", b"\n")).hexdigest()[:16]


def not_from_here(folder):
    """Why the 3D frames in `folder` are not frames of what is here now: a list of reasons, empty if frames.json
    says they were rendered from the spec, the drawing, the tokens and the scripts that are here.

    Everything this tool draws and says follows the spec and the tokens of today: which frames are the ends of the
    swing, what the storyboard says of them, the colour of the ground. Frames rendered from other files would be
    shown as something they are not, so a build asks this before anything else."""
    note = Path(folder) / "frames.json"
    try:
        codes = json.loads(note.read_text(encoding="utf-8")).get("inputs")
    except (OSError, ValueError, AttributeError) as error:
        return [f"{note} cannot be read ({getattr(error, 'strerror', None) or type(error).__name__})"]
    if not isinstance(codes, dict) or not all(isinstance(code, str) for code in codes.values()):
        return ["frames.json does not say which files its frames were rendered from: an earlier boot_sequence.py wrote it"]
    reasons = [f"frames.json does not say which {name} its frames were rendered from" for name in READ_HERE if name not in codes]
    for name, code in sorted(codes.items()):
        parts = PurePosixPath(name).parts
        if not parts or parts[0] != "design" or ".." in parts or "\\" in name:
            reasons.append(f"frames.json names {name!r}, which is not a file of the design")
        elif not (REPO / name).is_file():
            reasons.append(f"{name} is not here, and the frames were rendered from it")
        elif code_of(REPO / name) != code:
            reasons.append(f"{name} has changed since the frames were rendered")
    return reasons


def scatter(i, salt):
    """A number from 0 up to 1 for column i that looks random and is the same on every machine."""
    x = (i * 374761393 + salt * 668265263) & 0xFFFFFFFF
    x = ((x ^ (x >> 13)) * 1274126177) & 0xFFFFFFFF
    return (x ^ (x >> 16)) / 4294967296


def fall(wait, slow, fast, salt):
    """The frame at which each cell is printed: its column's late start, and then one row after another."""
    late = np.array([1 + wait * scatter(j, salt) for j in range(COLUMNS)])
    speed = np.array([slow + (fast - slow) * scatter(j, salt + 100) for j in range(COLUMNS)])
    return late[None, :] + np.arange(ROWS)[:, None] / speed[None, :]


class Sequence:
    """The boot sequence at the size of one folder of 3D frames."""

    def __init__(self, folder, turns=2):
        self.folder = Path(folder)
        self.spec = json.loads(SPEC.read_text(encoding="utf-8"))
        note = json.loads((self.folder / "frames.json").read_text(encoding="utf-8"))
        self.width, self.height = note["width"], note["height"]
        self.listed = set(note["frames"])     # the frames that belong together; a picture left from another run is not among them
        assert self.width * 9 == self.height * 16, f"the frames are {self.width} x {self.height}, which is not 16:9"
        count = self.spec["phases"]
        # The last cell is printed, and its step has faded, before the next thing happens.
        last_print = 1 + PRINT_FALL["wait"] + (ROWS - 1) / PRINT_FALL["slow"]
        last_logo = 1 + LOGO_FALL["wait"] + (ROWS - 1) / LOGO_FALL["slow"]
        assert last_print <= FILL[0] and max(last_print + GONE, FILL[1]) < count["print"], "the print does not fit its phase"
        assert last_logo + GONE <= DOT[0] and DOT[1] < count["resolve"], "the logo does not fit the resolve"
        self.cues = [("print", n) for n in range(count["print"])]
        self.cues += [("rise", n) for n in range(count["rise"])]
        self.cues += [("loop", n) for _ in range(turns) for n in range(count["loop"])]
        self.cues += [("settle", n) for n in range(count["rise"] + 1)]
        self.cues += [("resolve", n) for n in range(count["resolve"])]
        # The step that lights with the dot is the last; the others are spread evenly over everything before it.
        last = self.cues.index(("resolve", DOT[0]))
        steps = self.spec["steps"]["count"]
        self.lights_at = [round(k * last / steps) for k in range(1, steps + 1)]
        self.ground = np.array(rgb(GROUND), np.float32)
        self.kept = {}
        self._grid()
        self._logo()
        self.sheet = Image.open(STEPS).convert("RGBA")
        self.rows = {}
        self.print_fall, self.logo_fall = fall(**PRINT_FALL), fall(**LOGO_FALL)
        # Columns take the rack's two colourings by turns of four: silver on slate, gold on bronze.
        self.side = (np.arange(COLUMNS) // 4) % 2
        self.palette = np.array([[self.ground, rgb(f"color.step.on{s}"), rgb(f"color.step.soft{s}"), rgb(f"color.step.off{s}")]
                                 for s in "AB"], np.float32)

    # ---- pictures ----

    def shot(self, name):
        """One of the 3D frames."""
        path = self.folder / f"{name}.png"
        if not path.exists():
            sys.exit(f"{path} is missing: render it with design/blender/boot_sequence.py")
        if path.name not in self.listed:
            sys.exit(f"{path} is not listed in frames.json, so it is left from another run: render it again with design/blender/boot_sequence.py")
        picture = np.asarray(Image.open(path).convert("RGB"))
        assert picture.shape == (self.height, self.width, 3), f"{path} is not {self.width} x {self.height}"
        return picture.astype(np.float32)

    def keep(self, name):
        if name not in self.kept:
            self.kept[name] = self.shot(name)
        return self.kept[name]

    def made_from(self, index):
        """The 3D frames that a frame of the clip is made from."""
        phase = self.cues[index][0]
        return ("lines", "rise_000") if phase == "print" else ("rise_000",) if phase == "resolve" else (self.source(index),)

    def require(self, indexes):
        """Stop if a 3D frame that these frames of the clip are made from is missing or is left from another run.

        shot() would stop at the first such frame too, but only when the build reaches it. This is asked before
        anything is written, and names them all."""
        files = list(dict.fromkeys(f"{name}.png" for index in indexes for name in self.made_from(index)))
        missing = [file for file in files if not (self.folder / file).exists()]
        left = [file for file in files if file not in self.listed and (self.folder / file).exists()]
        if not missing and not left:
            return
        lines = [f"{len(missing) + len(left)} of the {len(files)} 3D frames this build is made from cannot be used, so nothing was written."]
        for group, why in ((missing, "missing"), (left, "not listed in frames.json, so left from another run")):
            if group:
                lines.append(f"  {len(group)} {why}: {', '.join(group[:3])}" + (f" and {len(group) - 3} more" if len(group) > 3 else ""))
        lines.append(f"Render them with design/blender/boot_sequence.py into {self.folder}")
        sys.exit("\n".join(lines))

    def _logo(self):
        """The logo on the ground colour where the spec puts it, with and without its dot."""
        place, text = self.spec["logo"], LOGO.read_text(encoding="utf-8")
        plain, removed = re.subn(r'<path id="dot"[^>]*/>', "", text)
        assert removed == 1, "the logo file does not have exactly one path with the id dot"
        box = re.search(r'viewBox="([-\d.]+) ([-\d.]+) ([\d.]+) ([\d.]+)"', text)
        wide, tall = float(box.group(3)), float(box.group(4))
        fine = 4                                                    # drawn this many times larger, then averaged down
        across = place["width"] * self.width
        box = (place["middle"][0] * self.width - across / 2, place["middle"][1] * self.height - across * tall / wide / 2,
               across, across * tall / wide)                        # left, top, width and height, in pixels of the frame
        for name, svg in (("logo_plain", plain), ("logo_dotted", text)):
            art = Image.open(io.BytesIO(cairosvg.svg2png(bytestring=svg.encode(), output_width=round(box[2] * fine),
                                                         output_height=round(box[3] * fine))))
            frame = Image.new("RGBA", (self.width * fine, self.height * fine), tuple(int(v) for v in self.ground) + (255,))
            frame.alpha_composite(art.convert("RGBA"), (round(box[0] * fine), round(box[1] * fine)))
            large = np.asarray(frame.convert("RGB"), np.float32)
            setattr(self, name, large.reshape(self.height, fine, self.width, fine, 3).mean(axis=(1, 3)))

    # ---- the falling steps ----

    def _grid(self):
        """For every pixel: the cell it lies in, and how much of it the step drawn in that cell covers."""
        fine = 4
        wide, tall = self.width / COLUMNS, self.height / ROWS
        x = (np.arange(self.width * fine, dtype=np.float32) + 0.5) / fine
        y = (np.arange(self.height * fine, dtype=np.float32) + 0.5) / fine
        scale = wide / STEP["pitch"][0]
        half = (STEP["size"][0] * scale / 2, STEP["size"][1] * tall / STEP["pitch"][1] / 2)
        radius = STEP["radius"] * scale
        # The distance outside a rounded box: beyond the straight sides, and round the corners.
        out_x = np.maximum(np.abs(x - (np.floor(x / wide) + 0.5) * wide) - (half[0] - radius), 0)
        out_y = np.maximum(np.abs(y - (np.floor(y / tall) + 0.5) * tall) - (half[1] - radius), 0)
        inside = (out_y[:, None] ** 2 + out_x[None, :] ** 2) <= radius * radius
        self.body = inside.reshape(self.height, fine, self.width, fine).mean(axis=(1, 3)).astype(np.float32)
        self.cell_row = np.minimum((np.arange(self.height) + 0.5) / tall, ROWS - 1).astype(int)
        self.cell_col = np.minimum((np.arange(self.width) + 0.5) / wide, COLUMNS - 1).astype(int)

    def rain(self, frame, printed_at):
        """The falling steps at one frame: for every pixel their colour, how solid they are there, and whether
        the cell the pixel lies in has been printed yet."""
        age = frame - printed_at
        stage = (age >= 0).astype(int) + (age >= LIT) + (age >= SOFT)      # 0 not yet, 1 lit, 2 soft, 3 dark
        solid = np.clip((GONE - age) / (GONE - DARK), 0, 1) * (age >= 0)
        colour = self.palette[self.side[None, :], stage]
        rows, cols = self.cell_row[:, None], self.cell_col[None, :]
        return colour[rows, cols], (solid[rows, cols] * self.body)[..., None], (age >= 0)[rows, cols][..., None]

    def printed(self, frame):
        """A frame of the print: the drawing as far as the falling steps have printed it."""
        lines, full = self.keep("lines"), self.keep("rise_000")
        drawing = lines + (full - lines) * smoother((frame - FILL[0]) / (FILL[1] - FILL[0]))
        colour, solid, shown = self.rain(frame, self.print_fall)
        return np.where(shown, drawing, self.ground) * (1 - solid) + colour * solid

    def resolved(self, frame):
        """A frame of the resolve: the logo as far as the falling steps have printed it over the drawing."""
        logo = self.logo_plain + (self.logo_dotted - self.logo_plain) * smoother((frame - DOT[0]) / (DOT[1] - DOT[0]))
        colour, solid, shown = self.rain(frame, self.logo_fall)
        return np.where(shown, logo, self.keep("rise_000")) * (1 - solid) + colour * solid

    # ---- the row of steps ----

    def lit(self, index):
        """How many steps of the row are lit at a frame of the clip."""
        return sum(1 for at in self.lights_at if at <= index)

    def row(self, lit):
        """The row with `lit` steps lit and the next one soft, as it is laid over a frame: (left, top, picture)."""
        if lit not in self.rows:
            meta = json.loads(STEPS.with_suffix(".json").read_text(encoding="utf-8"))
            times, pad = meta["scale"], meta["padding"]
            cell = (round(meta["cellWidth"] * times), round(meta["cellHeight"] * times))
            count, gap, group = self.spec["steps"]["count"], float(token("size.step.gap").rstrip("px")), float(token("size.step.groupGap").rstrip("px"))
            lefts = [k * (meta["stepWidth"] + gap) + (k // 4) * group for k in range(count)]
            long = lefts[-1] + meta["stepWidth"]                                  # the row from its first step's edge to its last's
            strip = Image.new("RGBA", (round((long + 2 * pad) * times), cell[1]), (0, 0, 0, 0))
            for k in range(count):
                state = ("on" if k < lit else "soft" if k == lit else "off") + "AB"[(k // 4) % 2]
                at = meta["states"].index(state)
                strip.alpha_composite(self.sheet.crop((at * cell[0], 0, (at + 1) * cell[0], cell[1])), (round(lefts[k] * times), 0))
            place = self.spec["steps"]
            scale = place["width"] * self.width / long                            # frame pixels to one pixel of the interface
            size = (round((long + 2 * pad) * scale), round(meta["cellHeight"] * scale))
            small = np.asarray(strip.resize(size, Image.LANCZOS)).astype(np.float32)
            left = round(place["middle"][0] * self.width - size[0] / 2)
            top = round(place["middle"][1] * self.height - size[1] / 2)
            self.rows[lit] = (left, top, small[..., :3], small[..., 3:] / 255)
        return self.rows[lit]

    # ---- frames ----

    def source(self, index):
        """Which 3D frame a frame of the clip shows, or None for a frame that is drawn here."""
        phase, n = self.cues[index]
        if phase in ("rise", "loop"):
            return f"{phase}_{n:03d}"
        if phase == "settle":
            rise = self.spec["phases"]["rise"]
            return "loop_000" if n == 0 else f"rise_{rise - n:03d}"
        return None

    def picture(self, index):
        """A frame of the clip before the row of steps is laid over it."""
        phase, n = self.cues[index]
        if phase == "print":
            return self.printed(n)
        if phase == "resolve":
            return self.resolved(n)
        return self.shot(self.source(index))

    def frame(self, index):
        """A frame of the clip, as bytes of red, green and blue."""
        out = self.picture(index)
        left, top, colour, cover = self.row(self.lit(index))
        tall, wide = cover.shape[:2]
        under = out[top:top + tall, left:left + wide]
        out[top:top + tall, left:left + wide] = under * (1 - cover) + colour * cover
        return np.clip(np.rint(out), 0, 255).astype(np.uint8)

    def seconds(self, index):
        return index / self.spec["fps"]

    def board(self):
        """The storyboard's frames that this sequence plays, in the order the clip plays them: (frame of the clip,
        what it shows). Of the two ends of the swing, the one the spec turns the hand to first is shown and named
        first, whichever side that is."""
        tiles, ends = [], swing_ends(self.spec)
        in_turn = sorted(ends, key=lambda side: ends[side][0])
        for phase, where, says in BOARD:
            long = self.spec["phases"][phase]
            if isinstance(where, str):
                if where not in ends:
                    continue
                number, says = ends[where][0], SWINGS[min(in_turn.index(where), 1)].format(side=where)
            else:
                number = round(where * long) if isinstance(where, float) else where if where >= 0 else long + where
            cue = (phase, min(max(number, 0), long - 1))
            if cue in self.cues:
                tiles.append((self.cues.index(cue), says))
        return sorted(tiles, key=lambda tile: tile[0])


def own_folder(path):
    """A new folder beside `path` for the build to work in, such as boot_preview.build-k3x9a2qf. The build has just
    made it, so nothing in it was there before: whatever the build writes over, moves or removes in it is its own."""
    try:
        return Path(tempfile.mkdtemp(prefix=f"{path.stem}.build-", dir=path.parent))
    except OSError as error:
        sys.exit(f"No folder to work in could be made in {path.parent} ({error.strerror or error}), so {path.name} "
                 "cannot be written there. Nothing was written.")


def check_places(paths):
    """Stop, before anything is written or moved, if one of `paths` is not a place a file can be put in."""
    for path in paths:
        if not path.parent.is_dir():
            sys.exit(f"{path.parent} is not a folder, so {path.name} cannot be written there. Nothing was written.")
        if os.path.lexists(path) and not path.is_file():
            sys.exit(f"{path} is there and is not a file, so it cannot be written over. Nothing was written.")
    if len({path.resolve() for path in paths}) < len(paths):
        sys.exit(f"The clip and the storyboard cannot both be {paths[0]}. Nothing was written.")


def put_in_place(parts, waits, paths):
    """Give each of `parts` its place in `paths`: all of them, or none.

    The file a place holds is moved aside, to the name in `waits` that is for it, as its part takes the place, and
    is removed when every part has its place. If one cannot take its place, what was moved aside is moved back and
    the build stops, so every place is as it was before the build. The names in `waits` are in folders the build
    has just made (see in_place_of), so no file is there before the build moves one there."""
    check_places(paths)
    aside, path = [], None      # aside: (kept, place), noted before the file is moved so that the move can be undone
    try:
        for part, wait, path in zip(parts, waits, paths):
            kept = wait if os.path.lexists(path) else None
            aside.append((kept, path))
            if kept:
                path.replace(kept)
            part.replace(path)
    except BaseException as stopped:
        left = []
        for kept, place in reversed(aside):
            try:
                if kept is None:
                    place.unlink(missing_ok=True)   # the place held nothing
                elif os.path.lexists(kept):
                    kept.replace(place)
            except OSError:
                left.append(str(kept or place))
        back = f"These could not be put back as they were: {', '.join(left)}." if left else "Every file is as it was before the build."
        if isinstance(stopped, OSError):
            sys.exit(f"{path} could not be put in its place ({stopped.strerror or stopped}). {back}")
        if left:
            print(back, file=sys.stderr)
        raise
    for kept, _ in aside:
        if kept:
            with contextlib.suppress(OSError):
                kept.unlink()


@contextlib.contextmanager
def in_place_of(*paths):
    """A file to write to for each of `paths`, in a folder of the build's own beside that place. When the writing
    is done they take the places of `paths`, all of them or none. If the writing stops they are removed, so no
    place is ever left half written.

    The build makes its folders new and removes them at the end, with what it wrote in them. It writes over, moves
    and removes nothing else: a file that lies beside a place, whatever it is called, is not the build's. A folder
    is left only if it still holds an earlier file that could not be moved back to its place."""
    check_places(paths)
    folders = []
    try:
        for path in paths:
            folders.append(own_folder(path))
        parts = [folder / path.name for folder, path in zip(folders, paths)]
        waits = [folder / f"earlier-{path.name}" for folder, path in zip(folders, paths)]     # never the name of a part
        yield parts
        put_in_place(parts, waits, paths)
    finally:
        for folder, path in zip(folders, paths):
            with contextlib.suppress(OSError):
                (folder / path.name).unlink(missing_ok=True)
            with contextlib.suppress(OSError):
                folder.rmdir()      # this fails, and the folder stays, if an earlier file is still waiting in it
            with contextlib.suppress(OSError):
                if folder.is_dir():
                    print(f"{folder} was left where it is: it still holds {', '.join(sorted(entry.name for entry in folder.iterdir()))}.", file=sys.stderr)


def write_clip(sequence, path, ffmpeg):
    """The whole sequence as an H.264 clip. The colours are marked as BT.709 so that players do not guess.

    The clip stores colour at half size, so it cannot hold an odd number of rows. A frame of 720 x 405 is given one
    more row at the bottom, in the colour of the ground."""
    ground = "0x" + "".join(f"{int(v):02X}" for v in sequence.ground)
    even = f"pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0:{ground}," if sequence.width % 2 or sequence.height % 2 else ""
    command = [ffmpeg, "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{sequence.width}x{sequence.height}",
               "-r", str(sequence.spec["fps"]), "-i", "-", "-vf", even + "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p",
               "-c:v", "libx264", "-preset", "slow", "-crf", "17", "-colorspace", "bt709", "-color_primaries", "bt709",
               "-color_trc", "bt709", "-color_range", "tv", "-movflags", "+faststart", str(path)]
    encoder = subprocess.Popen(command, stdin=subprocess.PIPE)
    fed = False
    try:
        try:
            for index in range(len(sequence.cues)):
                encoder.stdin.write(sequence.frame(index).tobytes())
            encoder.stdin.close()
            fed = True
        except BrokenPipeError:
            pass                    # ffmpeg stopped reading before the last frame; what it exits with is read below
    finally:
        # However the frames ended (all sent, one that could not be made, a Ctrl-C), ffmpeg is not left running.
        if not fed and encoder.poll() is None:
            encoder.kill()
        code = encoder.wait()
        with contextlib.suppress(OSError):
            encoder.stdin.close()
    if code != 0 or not fed:
        sys.exit("ffmpeg failed; the clip was not written")


def write_storyboard(sequence, path, tile=640):
    """Frames of the sequence in rows of four, each with its time and what it shows: eight when every phase plays."""
    tiles = sequence.board()
    try:
        font = ImageFont.truetype(str(FONT), 22)
    except OSError:
        font = ImageFont.load_default(22)   # this Pillow cannot read the font file; the captions still say the same
    columns, gap, band = 4, 10, 44
    high = tile * 9 // 16
    rows = -(-len(tiles) // columns)
    board = Image.new("RGB", (columns * tile + (columns + 1) * gap, rows * (high + band) + (rows + 1) * gap), tuple(rgb("color.bg.base")))
    pen = ImageDraw.Draw(board)
    for n, (index, says) in enumerate(tiles):
        left, top = gap + (n % columns) * (tile + gap), gap + (n // columns) * (high + band + gap)
        board.paste(Image.fromarray(sequence.frame(index)).resize((tile, high), Image.LANCZOS), (left, top))
        when = f"{sequence.seconds(index):.1f} s"
        pen.text((left + 2, top + high + 9), when, font=font, fill=tuple(rgb("color.accent.base")))
        pen.text((left + 2 + pen.textlength(when + "  ", font=font), top + high + 9), says, font=font, fill=tuple(rgb("color.text.secondary")))
    board.save(path, quality=88)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("frames", type=Path, help="the folder design/blender/boot_sequence.py rendered into")
    parser.add_argument("--clip", type=Path, help="where to write the clip (default: boot_preview.mp4 beside the frames)")
    parser.add_argument("--storyboard", type=Path, help="where to write the storyboard (default: boot_storyboard.jpg beside the frames)")
    parser.add_argument("--turns", type=int, default=2, help="how many times the clip plays the loop")
    parser.add_argument("--no-clip", action="store_true", help="make the storyboard only")
    args = parser.parse_args()
    # Frames that were rendered from another spec, drawing, tokens or scripts are not built from: the storyboard
    # would show them as what the spec says today. This is asked before a frame is chosen or a file written.
    other = not_from_here(args.frames)
    if other:
        sys.exit("\n".join([f"The 3D frames in {args.frames} were not rendered from the files that are here now, so nothing was written."]
                           + [f"  {reason}" for reason in other]
                           + [f"Render them again with design/blender/boot_sequence.py into {args.frames}, or build them with the "
                              "commit that rendered them."]))
    sequence = Sequence(args.frames, args.turns)
    count, fps = len(sequence.cues), sequence.spec["fps"]
    print(f"{count} frames of {sequence.width} x {sequence.height} at {fps} a second: {count / fps:.1f} seconds")
    storyboard = args.storyboard or args.frames / "boot_storyboard.jpg"
    clip = None if args.no_clip else args.clip or args.frames / "boot_preview.mp4"
    ffmpeg = shutil.which("ffmpeg") if clip else None
    places = [storyboard] + ([clip] if ffmpeg else [])
    # A build that stops must not cost the clip and the storyboard of an earlier one. So the places and every 3D
    # frame are looked at before anything is written, and the files are written beside their places and put there
    # at the end, both or neither.
    check_places(places)
    sequence.require([index for index, _ in sequence.board()] + (list(range(count)) if ffmpeg else []))
    with in_place_of(*places) as parts:
        write_storyboard(sequence, parts[0])
        if ffmpeg:
            write_clip(sequence, parts[1], ffmpeg)
    print(f"wrote {storyboard}")
    if ffmpeg:
        print(f"wrote {clip}")
    elif clip:
        print("NOT MADE: there is no ffmpeg on the PATH, so no clip was written.")


if __name__ == "__main__":
    main()
