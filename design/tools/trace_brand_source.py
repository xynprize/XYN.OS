#!/usr/bin/env python3
"""Trace the founder's logo artwork into design/brand/src/xyn-os.paths.json.

A provenance tool. It is run once, and again only if the source artwork changes. It needs the
founder's layered source file, which is his property and is NOT in this repository, and these
packages, which are not needed for anything else in the repository:

    psd-tools  Pillow  numpy  scipy  potracer  scikit-image

Usage:
    python3 design/tools/trace_brand_source.py /path/to/xnyprize_logo_designs.psd

What it takes from the file: the calligraphic X-y stroke (the largest pixel layer of the artboard)
and the letter n (the leftmost letter layer). Everything else in the Xyn.OS logo is drawn by
design/tools/build_brand.py. Coordinates in the output are the pixels of the source artboard, so
the paths can be laid over the original at any time.

The stroke is all sweeping curves, which potrace follows well. The n has straight stems and sharp
feet, which potrace rounds, so it goes through outline_fit.py instead.
"""
import json
import sys
from pathlib import Path

import numpy as np
import potrace
from PIL import Image, ImageDraw
from psd_tools import PSDImage
from scipy import ndimage

sys.path.insert(0, str(Path(__file__).resolve().parent))
import outline_fit  # noqa: E402

OUT = Path(__file__).resolve().parents[1] / "brand" / "src" / "xyn-os.paths.json"

# Square crop of the X for the icon tile: centre and half-side in artboard pixels, and the tile's
# corner radius as a share of its side. The traced result is stored on a 1024 grid.
ICON_CENTRE, ICON_HALF, ICON_RADIUS = (2620, 1420), 760, 224 / 1024


def trace(alpha, origin, scale=1.0, upsample=1, blur=0.0, opttolerance=0.2):
    """Potrace an 8-bit coverage mask. Returns (SVG path data, segment count); points are origin + pixel * scale."""
    pad = 4
    a = np.pad(alpha, pad)
    if upsample > 1:
        a = np.asarray(Image.fromarray(a).resize((a.shape[1] * upsample, a.shape[0] * upsample), Image.BICUBIC))
    if blur:
        a = ndimage.gaussian_filter(a.astype(float), blur)
    # potracer fills the False pixels.
    curves = potrace.Bitmap(a <= 127).trace(turdsize=20 * upsample * upsample, alphamax=1.0, opticurve=True, opttolerance=opttolerance)

    def pt(p):
        return f"{origin[0] + (p.x / upsample - pad) * scale:.2f} {origin[1] + (p.y / upsample - pad) * scale:.2f}"

    d, count = [], 0
    for curve in curves:
        d.append("M" + pt(curve.start_point))
        for seg in curve.segments:
            count += 1
            d.append(f"L{pt(seg.c)}L{pt(seg.end_point)}" if seg.is_corner else f"C{pt(seg.c1)} {pt(seg.c2)} {pt(seg.end_point)}")
        d.append("Z")
    return "".join(d), count


def flatten(d, steps=24):
    """Polygons (lists of points) for path data made of M, L, C and Z."""
    import re

    polys, cur, toks, i = [], None, re.findall(r"[MLCZ]|-?\d+\.?\d*", d), 0

    def take(n):
        nonlocal i
        vals = [float(v) for v in toks[i:i + 2 * n]]
        i += 2 * n
        return [tuple(vals[k:k + 2]) for k in range(0, 2 * n, 2)]

    while i < len(toks):
        cmd = toks[i]
        i += 1
        if cmd == "M":
            cur = take(1)[0]
            polys.append([cur])
        elif cmd == "L":
            cur = take(1)[0]
            polys[-1].append(cur)
        elif cmd == "C":
            c1, c2, end = take(3)
            for k in range(1, steps + 1):
                t = k / steps
                u = 1 - t
                polys[-1].append(tuple(u ** 3 * cur[j] + 3 * u * u * t * c1[j] + 3 * u * t * t * c2[j] + t ** 3 * end[j] for j in (0, 1)))
            cur = end
    return polys


def fidelity(d, alpha, origin):
    """Compare a traced path with the mask it came from: intersection over union and the worst miss in pixels."""
    h, w = alpha.shape
    ss = 4
    im = Image.new("L", (w * ss, h * ss), 0)
    for poly in flatten(d):
        ImageDraw.Draw(im).polygon([((x - origin[0]) * ss, (y - origin[1]) * ss) for x, y in poly], fill=255)
    got = np.asarray(im.resize((w, h), Image.BOX)) > 127
    want = alpha > 127
    miss = got ^ want
    depth = np.maximum(ndimage.distance_transform_edt(want), ndimage.distance_transform_edt(~want))
    return {"iou": round(float((got & want).sum() / (got | want).sum()), 5), "worstMissPx": round(float(depth[miss].max()) if miss.any() else 0.0, 2)}


def fit_stroke_gradient(rgba, origin):
    """The stroke is filled with one straight gradient. Find its direction and sample it."""
    alpha = rgba[..., 3]
    ys, xs = np.where(alpha > 252)
    pick = np.random.default_rng(1).choice(len(ys), min(60000, len(ys)), replace=False)
    x, y = xs[pick].astype(float), ys[pick].astype(float)
    grey = rgba[ys[pick], xs[pick], :3].mean(axis=1)

    def spread(deg):
        t = x * np.cos(np.radians(deg)) + y * np.sin(np.radians(deg))
        idx = np.digitize(t, np.linspace(t.min(), t.max(), 81))
        total = sum(((grey[idx == b] - grey[idx == b].mean()) ** 2).sum() for b in range(1, 82) if (idx == b).sum() > 20)
        return (total / len(grey)) ** 0.5

    angle = min(np.arange(60.0, 121.0, 0.5), key=spread)
    ux, uy = np.cos(np.radians(angle)), np.sin(np.radians(angle))
    t = x * ux + y * uy
    lo, hi = float(t.min()), float(t.max())
    edges = np.linspace(lo, hi, 25)
    stops = [[0.0, None]]
    for a, b in zip(edges[:-1], edges[1:]):
        inside = (t >= a) & (t < b)
        if inside.sum() > 10:
            stops.append([round(float((0.5 * (a + b) - lo) / (hi - lo)), 3), int(round(grey[inside].mean()))])
    stops[0][1] = stops[1][1]
    stops.append([1.0, stops[-1][1]])
    return {
        "angleDeg": float(angle),
        "residualGreyLevels": round(float(spread(angle)), 2),
        "from": [round(origin[0] + lo * ux, 1), round(origin[1] + lo * uy, 1)],
        "to": [round(origin[0] + hi * ux, 1), round(origin[1] + hi * uy, 1)],
        "stops": stops,
    }


def fit_letter_gradient(rgba, origin):
    """The n is shaded top to bottom. Record the grey of each row band."""
    alpha = rgba[..., 3]
    rows = []
    for y in range(0, alpha.shape[0], 6):
        solid = alpha[y] > 250
        if solid.sum() > 3:
            rows.append([origin[1] + y, int(round(float(np.median(rgba[y][solid][:, :3])))) ])
    return rows


def icon_path(alpha, origin):
    """The X cropped to a rounded square, traced as one shape, so the icon needs no clip path."""
    (cx, cy), half = ICON_CENTRE, ICON_HALF
    side = 2 * half
    canvas = np.zeros((side, side), np.uint8)
    x0, y0 = cx - half - origin[0], cy - half - origin[1]          # crop origin in layer pixels
    sx0, sy0 = max(x0, 0), max(y0, 0)
    sx1, sy1 = min(x0 + side, alpha.shape[1]), min(y0 + side, alpha.shape[0])
    canvas[sy0 - y0:sy1 - y0, sx0 - x0:sx1 - x0] = alpha[sy0:sy1, sx0:sx1]
    # Rounded-square mask, drawn 1.5 px inside the tile so the stroke ends never poke past its edge.
    inset, r = 1.5, ICON_RADIUS * side
    yy, xx = np.mgrid[0:side, 0:side] + 0.5
    qx = np.abs(xx - half) - (half - inset - r)
    qy = np.abs(yy - half) - (half - inset - r)
    outside = np.hypot(np.maximum(qx, 0), np.maximum(qy, 0)) + np.minimum(np.maximum(qx, qy), 0) - r
    canvas[outside > 0] = 0
    return trace(canvas, (0.0, 0.0), scale=1024 / side)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    source = Path(sys.argv[1])
    psd = PSDImage.open(source)
    artboard = next(layer for layer in psd if layer.is_group() and layer.name.startswith("Artboard"))
    layers = [layer for layer in list(artboard)[0] if layer.kind == "pixel"]
    stroke = max(layers, key=lambda layer: layer.width * layer.height)
    letter_n = min((layer for layer in layers if layer is not stroke), key=lambda layer: layer.bbox[0])

    out = {
        "$description": "Traced from the founder's logo source by design/tools/trace_brand_source.py. The source file is not in the repository. Coordinates are source artboard pixels.",
        "source": {"file": source.name, "size": list(psd.size), "artboard": list(artboard.bbox)},
    }
    for key, layer in (("stroke", stroke), ("n", letter_n)):
        rgba = np.asarray(layer.composite(force=True).convert("RGBA"))
        origin = layer.bbox[:2]
        if key == "stroke":
            method = {"tool": "potrace", "opttolerance": 0.2, "alphamax": 1.0}
            d, segments = trace(rgba[..., 3], origin)
        else:
            method = {"tool": "outline_fit", "lineTolerancePx": 0.3, "curveTolerancePx": 0.5}
            path = outline_fit.fit_outline(outline_fit.contour(rgba[..., 3] / 255.0))
            d = "".join(cmd[0] + " ".join(f"{origin[0] + p[0]:.2f} {origin[1] + p[1]:.2f}" for p in cmd[1:]) for cmd in path)
            segments = len(path) - 2
        out[key] = {"bbox": list(layer.bbox), "segments": segments, "method": method, "fidelity": fidelity(d, rgba[..., 3], origin), "d": d}
        if key == "stroke":
            out[key]["gradient"] = fit_stroke_gradient(rgba.astype(float), origin)
            d_icon, segments = icon_path(rgba[..., 3], origin)
            out["icon"] = {"centre": list(ICON_CENTRE), "half": ICON_HALF, "radius": 224, "grid": 1024, "segments": segments, "d": d_icon}
        else:
            out[key]["rows"] = fit_letter_gradient(rgba.astype(float), origin)
            # Right edge of the n's right foot on the baseline: the next letter is spaced from here.
            ys, xs = np.where(rgba[..., 3] > 127)
            out[key]["footRight"] = int(origin[0] + xs[ys >= ys.max() - 2].max())
        print(f"{key}: bbox {layer.bbox}, {out[key]['segments']} segments, {out[key]['fidelity']}")
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(out, indent=1) + "\n", encoding="utf-8")
    print(f"wrote {OUT}")


if __name__ == "__main__":
    main()
