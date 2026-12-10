"""Fit a clean outline to the edge of a scanned or rasterised shape.

Straight edges come out as exact straight lines, sharp corners stay sharp, and everything else is
fitted with as few cubic curves as the tolerance allows. Used by trace_brand_source.py for
lettering, where a general tracer rounds the corners and leaves a ripple along slanted edges.

Needs numpy and scikit-image (for the sub-pixel contour). Not needed at build time.
"""
import numpy as np


def contour(coverage, spacing=0.75):
    """The longest closed edge of a coverage mask (values 0 to 1) as evenly spaced (x, y) points.

    Coordinates are in pixels with pixel centres at half-integers, so a mask rasterised from a
    vector shape gives that shape's own coordinates back."""
    from skimage import measure

    pad = 3
    found = max(measure.find_contours(np.pad(coverage, pad), 0.5), key=len)
    pts = found[:-1, ::-1] - pad + 0.5
    closed = np.vstack([pts, pts[:1]])
    along = np.concatenate([[0], np.cumsum(np.linalg.norm(np.diff(closed, axis=0), axis=1))])
    at = np.linspace(0, along[-1], int(along[-1] / spacing), endpoint=False)
    return np.stack([np.interp(at, along, closed[:, 0]), np.interp(at, along, closed[:, 1])], axis=1)


def _unit(v):
    return v / np.linalg.norm(v)


def _bezier(ctrl, t):
    t = np.asarray(t)[:, None]
    u = 1 - t
    return u ** 3 * ctrl[0] + 3 * u * u * t * ctrl[1] + 3 * u * t * t * ctrl[2] + t ** 3 * ctrl[3]


def _least_squares_cubic(pts, u, t1, t2):
    """Best cubic through pts at parameters u, with fixed end points and end directions (Schneider 1990)."""
    p0, p3 = pts[0], pts[-1]
    b0, b1, b2, b3 = (1 - u) ** 3, 3 * u * (1 - u) ** 2, 3 * u * u * (1 - u), u ** 3
    a1, a2 = t1[None, :] * b1[:, None], t2[None, :] * b2[:, None]
    c00, c01, c11 = (a1 * a1).sum(), (a1 * a2).sum(), (a2 * a2).sum()
    rest = pts - (p0[None, :] * (b0 + b1)[:, None] + p3[None, :] * (b2 + b3)[:, None])
    x0, x1 = (a1 * rest).sum(), (a2 * rest).sum()
    det = c00 * c11 - c01 * c01
    chord = np.linalg.norm(p3 - p0)
    left = right = chord / 3
    if abs(det) > 1e-9:
        left, right = (x0 * c11 - x1 * c01) / det, (c00 * x1 - c01 * x0) / det
        if left < 1e-3 * chord or right < 1e-3 * chord:
            left = right = chord / 3
    return np.array([p0, p0 + t1 * left, p3 + t2 * right, p3])


def _reparameterise(ctrl, pts, u):
    """One Newton step moving each parameter towards the closest point on the curve."""
    d1 = 3 * (ctrl[1:] - ctrl[:-1])
    d2 = 2 * (d1[1:] - d1[:-1])
    t = u[:, None]
    v = 1 - t
    off = _bezier(ctrl, u) - pts
    q1 = v * v * d1[0] + 2 * v * t * d1[1] + t * t * d1[2]
    q2 = v * d2[0] + t * d2[1]
    den = (q1 * q1).sum(axis=1) + (off * q2).sum(axis=1)
    safe = np.abs(den) > 1e-12
    return np.clip(np.where(safe, u - (off * q1).sum(axis=1) / np.where(safe, den, 1), u), 0, 1)


def fit_curve(pts, t1, t2, tolerance, depth=0):
    """Cubic pieces through an open run of points. t1 leaves the first point, t2 leaves the last one backwards."""
    if len(pts) < 3:
        third = np.linalg.norm(pts[-1] - pts[0]) / 3
        return [np.array([pts[0], pts[0] + t1 * third, pts[-1] + t2 * third, pts[-1]])]
    u = np.concatenate([[0], np.cumsum(np.linalg.norm(np.diff(pts, axis=0), axis=1))])
    u = u / u[-1]
    best = None
    for _ in range(12):
        ctrl = _least_squares_cubic(pts, u, t1, t2)
        miss = np.linalg.norm(_bezier(ctrl, u) - pts, axis=1)
        worst = int(miss.argmax())
        if best is None or miss[worst] < best[0]:
            best = (miss[worst], ctrl, worst)
        if miss[worst] < tolerance:
            return [ctrl]
        u = _reparameterise(ctrl, pts, u)
    if depth > 12:
        return [best[1]]
    k = min(max(best[2], 1), len(pts) - 2)
    through = _unit(pts[k - 1] - pts[k + 1])
    return fit_curve(pts[:k + 1], t1, through, tolerance, depth + 1) + fit_curve(pts[k:], -through, t2, tolerance, depth + 1)


def _straight_runs(pts, tolerance, min_length):
    """The longest straight stretches of a closed outline, as (first index, point count), longest first, no overlaps."""
    n = len(pts)
    twice = np.concatenate([pts, pts])

    def bends(i, j):
        chord = twice[i + j] - twice[i]
        length = np.hypot(*chord)
        if length < 1e-9:
            return True
        off = twice[i:i + j + 1] - twice[i]
        return (np.abs(off[:, 0] * chord[1] - off[:, 1] * chord[0]) / length).max() > tolerance

    reach = np.zeros(n, int)
    for i in range(n):
        j = 2
        while j < n - 1 and not bends(i, j):
            j += max(1, j // 8)
        j = min(j, n - 1)
        while j > 2 and bends(i, j):
            j -= 1
        reach[i] = j
    used, runs = np.zeros(n, bool), []
    for i in np.argsort(-reach):
        j = reach[i]
        if np.hypot(*(twice[i + j] - twice[i])) < min_length:
            continue
        idx = (i + np.arange(j + 1)) % n
        if used[idx[1:-1]].any():
            continue
        used[idx] = True
        runs.append((int(i), int(j + 1)))
    return sorted(runs)


def _sharp_turns(pts, window, min_degrees):
    """Indices inside an open run where the outline turns sharply."""
    n = len(pts)
    if n < 2 * window + 3:
        return []
    i = np.arange(window, n - window)
    before, after = pts[i] - pts[i - window], pts[i + window] - pts[i]
    cosine = (before * after).sum(axis=1) / (np.linalg.norm(before, axis=1) * np.linalg.norm(after, axis=1) + 1e-12)
    turn = np.degrees(np.arccos(np.clip(cosine, -1, 1)))
    found = []
    for k in np.argsort(-turn):
        if turn[k] < min_degrees:
            break
        if all(abs(i[k] - other) > window for other in found):
            found.append(int(i[k]))
    return sorted(found)


def fit_outline(pts, line_tolerance=0.3, min_line=40.0, curve_tolerance=0.5, corner_gap=6.0,
                smooth_degrees=30.0, reach=6, ease=6, short=16.0, window=5, turn_degrees=38.0):
    """Fit lines, corners and curves to a closed outline of evenly spaced points.

    Returns path commands: ("M", p), ("L", p), ("C", c1, c2, p) ... ("Z",). The outline must have at
    least two straight stretches of min_line or longer; lettering always does."""
    n = len(pts)
    lines = []
    for first, count in _straight_runs(pts, line_tolerance, min_line):
        run = pts[(first + np.arange(count)) % n]
        core = run[3:-3] if count > 12 else run                 # the ends are softened by anti-aliasing
        centre = core.mean(axis=0)
        direction = np.linalg.svd(core - centre)[2][0]
        if np.dot(direction, run[-1] - run[0]) < 0:
            direction = -direction
        lines.append({"first": first, "last": (first + count - 1) % n, "count": count, "p": centre, "d": direction})
    if len(lines) < 2:
        raise ValueError("outline has fewer than two straight stretches")

    def meet(a, b):
        system = np.array([a["d"], -b["d"]]).T
        if abs(np.linalg.det(system)) < 1e-6:
            return None
        return a["p"] + a["d"] * np.linalg.solve(system, b["p"] - a["p"])[0]

    def onto(line, q):
        return line["p"] + line["d"] * np.dot(q - line["p"], line["d"])

    def degrees(u, v):
        return np.degrees(np.arccos(np.clip(np.dot(u, v), -1, 1)))

    joins = []
    for k, a in enumerate(lines):
        b = lines[(k + 1) % len(lines)]
        between = (b["first"] - a["last"]) % n
        gap = pts[(a["last"] + np.arange(between + 1)) % n]
        if np.linalg.norm(np.diff(gap, axis=0), axis=1).sum() <= corner_gap:
            corner = meet(a, b)
            near = corner is not None and np.linalg.norm(corner - gap.mean(axis=0)) < 4 * corner_gap
            joins.append({"start": corner if near else gap.mean(axis=0), "segments": [], "end": None})
            continue
        r = min(reach, len(gap) - 1)
        smooth_a = degrees(a["d"], _unit(gap[r] - gap[0])) < smooth_degrees
        smooth_b = degrees(-b["d"], _unit(gap[-1 - r] - gap[-1])) < smooth_degrees
        # Where a straight edge flows into a curve, let the curve take over a little early.
        back = min(ease, a["count"] // 4) if smooth_a else 0
        ahead = min(ease, b["count"] // 4) if smooth_b else 0
        gap = pts[(a["last"] - back + np.arange(between + back + ahead + 1)) % n]
        start, end = onto(a, gap[0]), onto(b, gap[-1])
        run = np.vstack([start, gap[1:-1], end])
        cuts = [0] + [c for c in _sharp_turns(run, window, turn_degrees) if back + 3 < c < len(run) - ahead - 4] + [len(run) - 1]
        segments = []
        for i0, i1 in zip(cuts[:-1], cuts[1:]):
            piece = run[i0:i1 + 1]
            r = min(reach, len(piece) - 1)
            if np.linalg.norm(np.diff(piece, axis=0), axis=1).sum() < short:
                segments.append(("L", tuple(piece[-1])))
                continue
            t1 = a["d"] if (i0 == 0 and smooth_a) else _unit(piece[r] - piece[0])
            t2 = -b["d"] if (i1 == len(run) - 1 and smooth_b) else _unit(piece[-1 - r] - piece[-1])
            segments += [("C", tuple(c[1]), tuple(c[2]), tuple(c[3])) for c in fit_curve(piece, t1, t2, curve_tolerance)]
        joins.append({"start": start, "segments": segments, "end": end})

    last = joins[-1]
    out = [("M", tuple(last["start"] if last["end"] is None else last["end"]))]
    for join in joins:
        out.append(("L", tuple(join["start"])))
        out += join["segments"]
    return out + [("Z",)]
