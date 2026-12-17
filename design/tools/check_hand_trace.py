#!/usr/bin/env python3
"""Check the built hand-and-coins picture against the founder's picture.

Like trace_hand_source.py this needs the founder's picture, which is NOT in this repository, and
Pillow, numpy, scipy, potracer and CairoSVG. It is run after a new trace, not at build time.

Usage:
    python3 design/tools/check_hand_trace.py /path/to/hand_coins.png

It draws design/brand/hand-coins.svg back with CairoSVG and asks four questions:

  1. Do the curves say what the sharp drawing said? Each layer is drawn alone at the size of the
     sharp drawing, eight times the picture's. Counts the enlarged pixels that changed colour, and
     looks for every shape of the sharp drawing in the curves, and for every shape of the curves in
     the sharp drawing. A hatch line or a coin dot that was dropped, or a shape that was made up,
     fails the check.
  2. Is it the founder's picture? The whole file is drawn and brought down to the picture's size.
     The picture keeps brightness sharp and colour soft, so the two are compared apart. Brightness
     is compared pixel by pixel, and no pixel may be far off, because a lost dash one pixel tall is
     one pixel far off. For colour, the file's colour is softened as the picture's is, and each
     pixel must be nearest the same flat colour.
  3. Is every shape the colour the picture shows there? Brightness cannot tell a line from half
     white and half cuff, which are equally bright. So for every shape of the file, the picture's
     colour under it must lie some way from the colour next to the shape towards the shape's own.
     Small shapes are washed out in the picture, so the way asked for is short; a shape that is not
     in the picture at all scores nothing.
  4. Are the three picture files the same drawing? The other two must carry the same paths.

The picture's last column and last row are left out of question 2: the tracing tool does not read
them (its notes say why), so the drawing is not meant to match them.

Exits 1 if a shape is lost or made up, or if a comparison falls outside its limit.
"""
import io
import re
import sys
from pathlib import Path

import cairosvg
import numpy as np
from PIL import Image
from scipy import ndimage

sys.path.insert(0, str(Path(__file__).resolve().parent))
import trace_hand_source as hand  # noqa: E402

BRAND = Path(__file__).resolve().parents[1] / "brand"
LAYER = {"cuff": hand.CUFF, "hand": hand.HAND, "coin": hand.COIN, "line": hand.LINE, "line-coin": hand.LINE}
NAMES = {hand.LINE: "line", hand.CUFF: "cuff", hand.HAND: "hand", hand.COIN: "coin"}
PATH = re.compile(r'<path id="([a-z-]+)" fill="[^"]+" d="([^"]+)"/>')

# Limits, set a little outside what the trace reached (0.147, 0.67, 39, 20, 98.75 and 0.14).
MOST_CHANGED = 0.25         # per cent of enlarged pixels that may change colour between the sharp drawing and the curves
MOST_BRIGHTNESS = 0.8       # mean difference in brightness from the picture, out of 255
FAR_OFF = 40                # no pixel may differ in brightness by more than this: a lost magenta dash on green differs by 57
MOST_OFF = 30               # pixels that may differ in brightness by more than 20, of 529,737
LEAST_SAME_COLOUR = 98.5    # per cent of the picture's pixels that must be nearest the same flat colour
LEAST_OWN_COLOUR = 0.1      # how far from its neighbour's colour (0) towards its own (1) the picture must show every shape


def draw_back(text, width, height):
    """The built file as a colour number per enlarged pixel, painted layer over layer."""
    drawn = np.full((height * hand.UP, width * hand.UP), hand.WHITE, np.uint8)
    for name, d in PATH.findall(text):
        one = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}"><path d="{d}"/></svg>'
        png = cairosvg.svg2png(bytestring=one.encode(), output_width=width * hand.UP, output_height=height * hand.UP, background_color="white")
        drawn[np.asarray(Image.open(io.BytesIO(png)).convert("L")) < 128] = LAYER[name]
    return drawn


def seen(text, width, height, times=4):
    """The built file as a viewer shows it on white, at the picture's size: (height, width, 3)."""
    png = cairosvg.svg2png(bytestring=text.encode(), output_width=width * times, output_height=height * times, background_color="white")
    big = np.asarray(Image.open(io.BytesIO(png)).convert("RGB"), np.float32)
    return big.reshape(height, times, width, times, 3).mean(axis=(1, 3))


def missing(a, b):
    """Shapes of `a`, a source pixel or more in size, that `b` does not mostly show in the same colour."""
    out = []
    for colour, name in NAMES.items():
        parts, count = ndimage.label(a == colour)
        index = np.arange(1, count + 1)
        sizes = np.bincount(parts.ravel(), minlength=count + 1)[1:]
        kept = np.bincount(parts.ravel(), weights=(b == colour).ravel(), minlength=count + 1)[1:]
        boxes = ndimage.find_objects(parts)
        for size, same, box in zip(sizes, kept, boxes):
            if size >= hand.UP * hand.UP and same < 0.5 * size:
                y, x = ((edge.start + edge.stop) / 2 / hand.UP for edge in box)
                out.append(f"{name} shape of {size / hand.UP ** 2:.1f} px near ({x:.0f}, {y:.0f})")
    return out


def own_colour(drawn, picture):
    """For every shape of a source pixel or more: (score, what and where).

    The score is how far the picture's colour under the shape lies from the flat colour of what is
    mostly next to it (0) towards the shape's own flat colour (1), at the pixel where it lies furthest."""
    _, cb, cr = hand.brightness_and_colour(picture)
    _, flat_cb, flat_cr = hand.brightness_and_colour(np.array([hand.SOURCE_COLOURS[c] for c in range(5)], float))
    h, w = cb.shape
    up, names, out = hand.UP, {hand.WHITE: "white", **NAMES}, []
    for colour, name in NAMES.items():
        parts, count = ndimage.label(drawn == colour)
        sizes = np.bincount(parts.ravel(), minlength=count + 1)[1:]
        for j, (size, box) in enumerate(zip(sizes, ndimage.find_objects(parts)), 1):
            if size < up * up:
                continue
            y0, y1 = max(box[0].start // up - 1, 0), min(-(-box[0].stop // up) + 1, h)
            x0, x1 = max(box[1].start // up - 1, 0), min(-(-box[1].stop // up) + 1, w)
            shape = parts[y0 * up:y1 * up, x0 * up:x1 * up] == j
            near = drawn[y0 * up:y1 * up, x0 * up:x1 * up][ndimage.binary_dilation(shape, iterations=up) & ~shape]
            near = near[near != colour]
            if not len(near):
                continue
            other = int(np.bincount(near, minlength=5).argmax())
            covered = shape.reshape(y1 - y0, up, x1 - x0, up).mean(axis=(1, 3))
            towards = np.array([flat_cb[colour] - flat_cb[other], flat_cr[colour] - flat_cr[other]])
            way = ((cb[y0:y1, x0:x1] - flat_cb[other]) * towards[0] + (cr[y0:y1, x0:x1] - flat_cr[other]) * towards[1]) / (towards @ towards)
            where = ((box[1].start + box[1].stop) / 2 / up, (box[0].start + box[0].stop) / 2 / up)
            out.append((float(way[covered >= min(0.5, covered.max())].max()), f"{name} shape of {size / up ** 2:.1f} px near ({where[0]:.0f}, {where[1]:.0f}), next to {names[other]}"))
    return sorted(out)


def as_stored(image):
    """An image as the picture's file would hold it: brightness kept, colour halved and enlarged again."""
    y, cb, cr = hand.brightness_and_colour(image)
    h, w = y.shape

    def soft(c):
        half = Image.fromarray(c.reshape(h // 2, 2, w // 2, 2).mean(axis=(1, 3)).astype(np.float32))
        return np.asarray(half.resize((w, h), Image.BICUBIC))

    red, blue = y + soft(cr) / 0.713, y + soft(cb) / 0.564
    return np.stack([red, (y - 0.299 * red - 0.114 * blue) / 0.587, blue], axis=2).clip(0, 255)


def nearest(image):
    colours = np.array([hand.SOURCE_COLOURS[c] for c in range(5)], np.float32)
    return np.linalg.norm(image[:, :, None, :] - colours[None, None], axis=3).argmin(axis=2)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    rgb = np.asarray(Image.open(sys.argv[1]).convert("RGB"))
    picture = rgb.astype(np.float32)
    labels, _, _, _ = hand.rebuild(rgb)
    sharp = np.where(labels == hand.LINE_COIN, hand.LINE, labels)
    built = (BRAND / "hand-coins.svg").read_text(encoding="utf-8")
    drawn = draw_back(built, rgb.shape[1], rgb.shape[0])
    failed = []

    def check(name, ok, detail):
        print(f"{'ok  ' if ok else 'FAIL'} {name}: {detail}")
        if not ok:
            failed.append(name)

    layers = [name for name, _ in PATH.findall(built)]
    check("the file holds the five layers in painting order", layers == [name for name, _ in hand.ORDER], ", ".join(layers) or "no layers found")

    changed = 100 * (drawn != sharp).mean()
    check("curves against the sharp drawing", changed <= MOST_CHANGED, f"{changed:.3f}% of enlarged pixels changed colour")
    counts = ", ".join(f"{ndimage.label(sharp == c)[1]} {n}" for c, n in NAMES.items())
    lost, made_up = missing(sharp, drawn), missing(drawn, sharp)
    check("every shape of the sharp drawing is in the curves", not lost, "; ".join(lost) or f"none lost of {counts}")
    check("every shape of the curves is in the sharp drawing", not made_up, "; ".join(made_up) or "none made up")

    h, w = rgb.shape[:2]
    again = seen(built, w, h)
    off = np.abs(hand.brightness_and_colour(again)[0] - hand.brightness_and_colour(picture)[0])[:-1, :-1]
    patches, count = ndimage.label(off > 20)
    largest = int(ndimage.sum_labels(np.ones_like(patches), patches, np.arange(1, count + 1)).max()) if count else 0
    check("drawn back, brightness against the picture", off.mean() <= MOST_BRIGHTNESS and (off > 20).sum() <= MOST_OFF,
          f"mean difference {off.mean():.2f} of 255; {(off > 20).sum()} of {off.size:,} pixels over 20, the largest patch of them {largest} pixels")
    check("drawn back, no pixel far off in brightness", (off > FAR_OFF).sum() == 0, f"{(off > FAR_OFF).sum()} pixels over {FAR_OFF}; the furthest is {off.max():.0f}")
    stored = as_stored(again)
    same = 100 * (nearest(stored) == nearest(picture))[:-1, :-1].mean()
    check("drawn back and its colour softened, nearest flat colour", same >= LEAST_SAME_COLOUR, f"{same:.2f}% of the picture's pixels agree")
    # For scale: how far the picture is from itself halved and enlarged again, which is how much of it is softness and noise.
    halved = np.asarray(Image.fromarray(rgb).resize((w // 2, h // 2), Image.BOX).resize((w, h), Image.BICUBIC)).astype(np.float32)
    print(f"     for scale, all three channels: the file with its colour softened is {np.abs(stored - picture).max(axis=2)[:-1, :-1].mean():.2f} from the picture;"
          f" the picture halved and enlarged again is {np.abs(halved - picture).max(axis=2)[:-1, :-1].mean():.2f} from itself")

    scores = own_colour(drawn, picture)
    wrong = [f"{what}: {score:.2f}" for score, what in scores if score < LEAST_OWN_COLOUR]
    check("every shape is its own colour in the picture", not wrong, "; ".join(wrong) or f"the weakest of {len(scores)} is a {scores[0][1]}: {scores[0][0]:.2f} of the way from that colour to its own")

    wanted = dict(PATH.findall(built))
    for other, names in (("hand-coins-on-dark.svg", list(wanted)), ("hand-coins-white.svg", ["line", "line-coin"])):
        found = dict(PATH.findall((BRAND / other).read_text(encoding="utf-8")))
        check(f"{other} is the same drawing", list(found) == names and all(found[n] == wanted[n] for n in found), f"layers {', '.join(found) or 'none'}")

    print(f"{len(failed)} check(s) failed" if failed else "all checks passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
