#!/usr/bin/env python3
"""Trace the founder's hand-and-coins picture into design/brand/src/hand-coins.paths.json.

A provenance tool. It is run once, and again only if the source picture changes. It needs the
founder's picture, which is his property and is NOT in this repository, and these packages, which
are not needed for anything else in the repository:

    Pillow  numpy  scipy  potracer

Usage:
    python3 design/tools/trace_hand_source.py /path/to/hand_coins.png
    python3 design/tools/trace_hand_source.py /path/to/hand_coins.png --report   (also print what was found)

The picture is 664 x 800 in five flat colours: white ground, green lines, magenta hand, pink coins
and a dark green cuff. Its brightness is sharp to the pixel, but its colour is soft, the way a JPEG
keeps colour at half size. So the colour of a small thing cannot be trusted: a magenta dash one pixel
tall on green is stored as a dull dark green, and a tracer that goes by colour drops it or gives it
to the cuff. This tool reads WHERE things are from brightness and WHAT they are from the colour
around them:

  1. Around.  A soft reading by colour says which colours are near each pixel.
  2. Read.    Every pixel is split between two of the colours near it, by its brightness alone.
              Where two pairs fit the brightness, the pixel's own colour chooses.
  3. Enlarge. The shares are enlarged four times and the softening of one pixel is undone. Then
              they are enlarged to eight times, so the curves of step 5 can sit within an eighth
              of a pixel of them, and each enlarged pixel takes its largest share. Patches smaller
              than a source pixel go to the colour around them.
  4. Parts.   The three coins are found as circles, and the lines on a coin become a layer of
              their own.
  5. Trace.   Potrace follows each layer. Coordinates in the output are pixels of the source
              picture, so the paths can be laid over the original at any time.

The drawing runs off the picture on all four sides. On the right and at the bottom the picture's
outermost pixels are about a third lighter than the drawing, as if it had been cut part of a pixel
past its edge, so the last column and the last row are read as the ones inside them. Otherwise the
drawing would end in a ragged white sliver on those two sides.

Layers are written in painting order: the three fills, each spread a little under the layers
painted after it, so no reader shows a hairline between two shapes; then the lines of the hand and
cuff, then the lines of the coins, exactly as traced. design/tools/build_brand.py turns them into
the picture files, and design/tools/check_hand_trace.py checks those files against the picture.
"""
import json
import sys
from pathlib import Path

import numpy as np
import potrace
from PIL import Image
from scipy import ndimage

OUT = Path(__file__).resolve().parents[1] / "brand" / "src" / "hand-coins.paths.json"

# The five flat colours of the picture, measured in the middle of each area.
WHITE, LINE, CUFF, HAND, COIN = range(5)
SOURCE_COLOURS = {WHITE: (255, 255, 255), LINE: (6, 246, 111), CUFF: (53, 84, 66), HAND: (230, 11, 237), COIN: (234, 50, 206)}
LINE_COIN = 5          # the lines on a coin, once the coins are found

UP = 8                 # the drawing is rebuilt at eight times the picture's size
WORK = 4               # the softening is undone at four times, which samples it finely enough
REACH = 2.5            # a colour can be in a pixel if it is plainly present within this many pixels
BRIGHTER = 14          # a pixel this much brighter than the lines must hold some white, wherever it is
GREY = 10              # on the cuff, a pixel whose colour is this near the greys between white and cuff may hold white
COLOUR_WEIGHT = 0.08   # how much the pixel's own soft colour counts against its brightness when two pairs fit
PAST = 8               # past the picture's edge, a change between the last two pixels is carried on this many times over
BLUR = 0.5             # softening to undo after enlarging: a Gaussian this many source pixels wide
ROUNDS = 8             # Richardson-Lucy rounds for that
EASE = 0.25            # smoothing of the result, in source pixels, so outlines do not carry pixel noise
SPECK = 1.0            # a patch smaller than this many source pixels is noise
TRAP = 0.75            # how far a layer spreads under what is painted over it, in source pixels
RIM = 7.0              # how much of the outline round a coin's face is the coin's own edge, in source pixels
TOLERANCE = 0.5        # potrace curve tolerance, in enlarged pixels


def brightness_and_colour(rgb):
    """Brightness and the two colour-difference channels, as JPEG splits them (without its offsets)."""
    y = rgb @ np.array([0.299, 0.587, 0.114])
    return y, (rgb[..., 2] - y) * 0.564, (rgb[..., 0] - y) * 0.713


def around(rgb):
    """A soft reading by colour alone: shares of the five colours at every pixel. Good for what is near a pixel."""
    p = rgb.astype(float)

    def near(colour, radius=20):
        return np.linalg.norm(p - np.array(SOURCE_COLOURS[colour], float), axis=2) < radius

    # Hand magenta and coin pink are close, so a pixel can hold only the one whose flat area is nearer.
    on_coin = ndimage.distance_transform_edt(~near(COIN)) < ndimage.distance_transform_edt(~near(HAND))
    shares = np.zeros(p.shape[:2] + (5,))
    for fill, where in ((HAND, ~on_coin), (COIN, on_coin)):
        # Four colours span colour space, so the shares are the pixel's position in that tetrahedron.
        corners = np.vstack([np.array([SOURCE_COLOURS[c] for c in (WHITE, LINE, CUFF, fill)], float).T, np.ones(4)])
        w = np.concatenate([p[where], np.ones((where.sum(), 1))], axis=1) @ np.linalg.inv(corners).T
        w = np.clip(w, 0, None)
        w /= w.sum(axis=1, keepdims=True)
        for column, colour in enumerate((WHITE, LINE, CUFF, fill)):
            shares[where, colour] = w[:, column]
    return shares


def read(rgb):
    """Shares of the five colours at every pixel, from brightness: an array (height, width, 5) that sums to 1."""
    flat = np.array([SOURCE_COLOURS[c] for c in range(5)], float)
    y, cb, cr = brightness_and_colour(rgb.astype(float))
    fy, fcb, fcr = brightness_and_colour(flat)
    # Which colours may be in a pixel: the lines anywhere; a colour plainly present within REACH; the
    # nearest of the three fills, however far; and white wherever the pixel is brighter than the lines.
    # White also on the cuff, away from hand and coin, where the pixel is as grey as white and cuff are:
    # half white and half cuff is as bright as a line, and where the cuff meets the top of the picture
    # at a slant there is no plain white within REACH to tell the two apart. Not near hand or coin,
    # because green and magenta also mix to grey.
    away = np.stack([ndimage.distance_transform_edt(share < 0.6) for share in np.moveaxis(around(rgb), 2, 0)], axis=2)
    may = away <= REACH
    may[..., LINE] = True
    nearest_fill = away[..., CUFF:].argmin(axis=2) + CUFF
    for fill in (CUFF, HAND, COIN):
        may[..., fill] |= nearest_fill == fill
    to_cuff = np.array([fcb[CUFF] - fcb[WHITE], fcr[CUFF] - fcr[WHITE]])
    along = np.clip(((cb - fcb[WHITE]) * to_cuff[0] + (cr - fcr[WHITE]) * to_cuff[1]) / (to_cuff @ to_cuff), 0, 1)
    grey = np.hypot(cb - fcb[WHITE] - along * to_cuff[0], cr - fcr[WHITE] - along * to_cuff[1]) < GREY
    may[..., WHITE] |= (y > fy[LINE] + BRIGHTER) | (grey & ~may[..., HAND] & ~may[..., COIN])
    # Try every pair. Brightness sets the split; the misfit is what brightness cannot reach plus a little
    # for how far the pixel's own colour is from the pair's.
    best = np.full(y.shape, np.inf)
    shares = np.zeros(y.shape + (5,), np.float32)
    for a in range(5):
        for b in range(a + 1, 5):
            t = np.clip((y - fy[a]) / (fy[b] - fy[a]), 0, 1)
            misfit = (y - (fy[a] + t * (fy[b] - fy[a]))) ** 2 + COLOUR_WEIGHT * (
                (cb - (fcb[a] + t * (fcb[b] - fcb[a]))) ** 2 + (cr - (fcr[a] + t * (fcr[b] - fcr[a]))) ** 2)
            take = may[..., a] & may[..., b] & (misfit < best)
            best[take] = misfit[take]
            shares[take] = 0
            shares[take, a] = (1 - t)[take]
            shares[take, b] = t[take]
    return shares


def enlarge(shares):
    """The drawing at UP times the picture's size: one colour number per enlarged pixel.

    The shares are first carried one pixel past the picture on every side, and that margin is cut off
    at the end. Where the last pixel is partly one colour and the pixel inside it is not, an outline
    crosses that last pixel, so the margin takes the change between the two, many times over. Without
    the margin such an outline would stop at the middle of the last pixel."""
    shares = np.pad(shares, ((1, 1), (1, 1), (0, 0)), mode="edge")
    shares[0] += PAST * (shares[1] - shares[2])
    shares[-1] += PAST * (shares[-2] - shares[-3])
    shares[:, 0] += PAST * (shares[:, 1] - shares[:, 2])
    shares[:, -1] += PAST * (shares[:, -2] - shares[:, -3])
    shares = shares.clip(0, 1)
    h, w, n = shares.shape
    largest, labels = np.zeros((h * UP, w * UP), np.float32), np.zeros((h * UP, w * UP), np.uint8)
    for c in range(n):
        seen = np.asarray(Image.fromarray(shares[..., c]).resize((w * WORK, h * WORK), Image.BICUBIC)).clip(0, 1)
        guess = seen.copy()
        for _ in range(ROUNDS):
            guess *= ndimage.gaussian_filter(seen / np.maximum(ndimage.gaussian_filter(guess, BLUR * WORK), 1e-4), BLUR * WORK)
        share = np.asarray(Image.fromarray(ndimage.gaussian_filter(guess, EASE * WORK)).resize((w * UP, h * UP), Image.BILINEAR))
        take = share > largest
        labels[take], largest[take] = c, share[take]
    return np.ascontiguousarray(labels[UP:-UP, UP:-UP])


def despeckle(labels):
    """Give every patch smaller than a source pixel to the colour around it. Returns how many were moved."""
    moved = 0
    for colour in range(5):
        parts, count = ndimage.label(labels == colour)
        if not count:
            continue
        sizes = np.bincount(parts.ravel(), minlength=count + 1)[1:]
        boxes = ndimage.find_objects(parts)
        for j in np.nonzero(sizes < SPECK * UP * UP)[0] + 1:
            box = tuple(slice(max(s.start - UP // 2, 0), s.stop + UP // 2) for s in boxes[j - 1])
            patch = parts[box] == j
            ring = labels[box][ndimage.binary_dilation(patch, iterations=UP // 2) & ~patch]
            ring = ring[ring != colour]
            if len(ring):
                labels[box][patch] = np.bincount(ring).argmax()
                moved += 1
    return moved


def fit_circle(points):
    x, y = points[:, 0], points[:, 1]
    cx, cy, c = np.linalg.lstsq(np.column_stack([2 * x, 2 * y, np.ones(len(x))]), x * x + y * y, rcond=None)[0]
    return cx, cy, float(np.sqrt(c + cx * cx + cy * cy))


def find_coins(labels):
    """The three coins as circles round their pink faces, in source pixels, the one at the back first.

    The faces run into each other where the coins overlap, so the circles are picked out of the edge
    of all the pink at once: the circle most edge points lie on, then the next, then the last."""
    pink = labels[UP // 2::UP, UP // 2::UP] == COIN
    face = ndimage.binary_fill_holes(ndimage.binary_closing(pink, iterations=3))
    parts, count = ndimage.label(face)
    face &= np.bincount(parts.ravel(), minlength=count + 1)[parts] > 1000
    ys, xs = np.nonzero(face & ~ndimage.binary_erosion(face))
    points = np.column_stack([xs + 0.5, ys + 0.5])
    rng = np.random.default_rng(7)
    left, coins = np.ones(len(points), bool), []
    for _ in range(3):
        pool, best = points[left], None
        for _ in range(3000):
            cx, cy, r = fit_circle(pool[rng.choice(len(pool), 3, replace=False)])
            if 60 < r < 120:
                on = np.abs(np.hypot(pool[:, 0] - cx, pool[:, 1] - cy) - r) < 1.5
                if best is None or on.sum() > best.sum():
                    best = on
        for _ in range(3):
            cx, cy, r = fit_circle(pool[best])
            best = np.abs(np.hypot(pool[:, 0] - cx, pool[:, 1] - cy) - r) < 1.5
        on = np.abs(np.hypot(points[:, 0] - cx, points[:, 1] - cy) - r) < 2.5
        angles = np.degrees(np.arctan2(points[on & left, 1] - cy, points[on & left, 0] - cx))
        coins.append({"cx": round(float(cx), 1), "cy": round(float(cy), 1), "r": round(r, 1), "rim": RIM, "seen": int(len(np.unique(np.round(angles / 3))) * 3)})
        left &= ~on
    return sorted(coins, key=lambda c: c["cy"])       # in this picture the coin lower down lies on top


def split_coins(labels, coins):
    """Make the lines on a coin a layer of their own, and keep each fill on its own side of a coin's edge."""
    h, w = labels.shape
    xs, ys = ((np.arange(w) + 0.5) / UP).astype(np.float32), ((np.arange(h) + 0.5) / UP).astype(np.float32)
    face, disc = np.zeros((h, w), bool), np.zeros((h, w), bool)
    for c in coins:
        away = np.hypot(xs[None, :] - np.float32(c["cx"]), ys[:, None] - np.float32(c["cy"]))
        face |= away < c["r"] - 1
        disc |= away < c["r"] + c["rim"]
    strays = int(((labels == COIN) & ~disc).sum() + ((labels == HAND) & face).sum())
    labels[(labels == COIN) & ~disc] = HAND
    labels[(labels == HAND) & face] = COIN
    labels[(labels == LINE) & disc] = LINE_COIN
    return strays


def without_light_edge(rgb):
    """The picture with its last column and its last row taken from the ones inside them (see the top of this file)."""
    out = rgb.copy()
    out[:, -1] = out[:, -2]
    out[-1] = out[-2]
    return out


def rebuild(rgb):
    """The whole reading of the picture: (label map with coin lines split off, coins, specks moved, strays moved)."""
    labels = enlarge(read(without_light_edge(rgb)))
    moved = despeckle(labels)
    coins = find_coins(labels)
    strays = split_coins(labels, coins)
    return labels, coins, moved, strays


# Painting order.
ORDER = [("cuff", CUFF), ("hand", HAND), ("coin", COIN), ("line", LINE), ("line-coin", LINE_COIN)]


def masks(labels):
    """One mask per layer, in painting order: its own area plus a margin under the layers painted after it.

    The margin stays clear of the white ground, so nothing shows past the outline of the drawing."""
    inside = ndimage.binary_erosion(labels != WHITE, iterations=UP // 2)
    out = []
    for index, (name, colour) in enumerate(ORDER):
        own = labels == colour
        later = np.isin(labels, [c for _, c in ORDER[index + 1:]])
        out.append((name, own | (ndimage.binary_dilation(own, iterations=round(TRAP * UP)) & later & inside)))
    return out


def number(v):
    return f"{v:.2f}".rstrip("0").rstrip(".")


def trace(mask):
    """Potrace a mask of enlarged pixels. Returns (path data in source pixels, outlines, segments).

    The data is M, then relative l and c, then z, with a space between numbers. Potrace turns a hole
    the other way from the shape around it, so the default fill rule cuts it out."""
    pad = 2
    curves = potrace.Bitmap(~np.pad(mask, pad)).trace(turdsize=UP * UP // 8, alphamax=1.0, opticurve=True, opttolerance=TOLERANCE)   # potracer fills the False pixels
    out, segments = [], 0
    for curve in curves:
        at = (round((curve.start_point.x - pad) / UP, 2), round((curve.start_point.y - pad) / UP, 2))
        out.append(f"M{number(at[0])} {number(at[1])}")
        for seg in curve.segments:
            pts = [seg.c, seg.end_point] if seg.is_corner else [seg.c1, seg.c2, seg.end_point]
            pts = [(round((p.x - pad) / UP, 2), round((p.y - pad) / UP, 2)) for p in pts]
            if seg.is_corner:
                out.append("l" + " ".join(f"{number(p[0] - q[0])} {number(p[1] - q[1])}" for p, q in zip(pts, [at, pts[0]])))
            else:
                out.append("c" + " ".join(f"{number(p[0] - at[0])} {number(p[1] - at[1])}" for p in pts))
            at = pts[-1]
            segments += 1
        out.append("z")
    return "".join(out), len(curves), segments


def redraw(labels):
    """The drawing at the picture's own size, each pixel the average of its enlarged pixels: (height, width, 3)."""
    flat = np.array([SOURCE_COLOURS[c] for c in (WHITE, LINE, CUFF, HAND, COIN, LINE)], np.float32)
    h, w = labels.shape
    return flat[labels].reshape(h // UP, UP, w // UP, UP, 3).mean(axis=(1, 3))


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 1:
        sys.exit(__doc__)
    rgb = np.asarray(Image.open(args[0]).convert("RGB"))
    if rgb.shape[:2] != (800, 664):
        sys.exit(f"expected the 664 x 800 picture, got {rgb.shape[1]} x {rgb.shape[0]}")
    labels, coins, moved, strays = rebuild(rgb)

    layers, report = {}, []
    for name, mask in masks(labels):
        layers[name], outlines, segments = trace(mask)
        report.append(f"  {name:10} {outlines:4d} outlines {segments:6d} segments {len(layers[name]) / 1024:6.1f} KB")
    doc = {
        "note": "Traced from the founder's hand-and-coins picture by design/tools/trace_hand_source.py. Coordinates are pixels of that picture. Layers are in painting order; each spreads a little under what is painted over it. Do not edit by hand.",
        "size": [rgb.shape[1], rgb.shape[0]],
        "sourceColours": {name: "#%02X%02X%02X" % SOURCE_COLOURS[c] for name, c in (("line", LINE), ("cuff", CUFF), ("hand", HAND), ("coin", COIN))},
        "coins": coins,
        "layers": layers,
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(doc, indent=1) + "\n", encoding="utf-8")
    print(f"wrote {OUT.relative_to(OUT.parents[3])}")

    if "--report" in sys.argv[1:]:
        print("\n".join(report))
        print(f"  patches under a pixel given to the colour around them: {moved}; enlarged pixels of fill moved to their side of a coin's edge: {strays}")
        flat = np.where(labels == LINE_COIN, LINE, labels)
        for name, colour in (("line", LINE), ("cuff", CUFF), ("hand", HAND), ("coin", COIN)):
            print(f"  {name:5} shapes in the drawing: {ndimage.label(flat == colour)[1]}")
        for c in coins:
            print(f"  coin at ({c['cx']}, {c['cy']}) radius {c['r']}: about {c['seen']} degrees of its edge seen")
        miss = np.abs(brightness_and_colour(redraw(labels))[0] - brightness_and_colour(rgb.astype(np.float32))[0])[:-1, :-1]
        print(f"  brightness of the drawing against the picture, last column and row left out: mean difference {miss.mean():.2f} of 255, {(miss > 20).sum()} pixels over 20, {(miss > 40).sum()} over 40")


if __name__ == "__main__":
    main()
