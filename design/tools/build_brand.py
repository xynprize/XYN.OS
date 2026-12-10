#!/usr/bin/env python3
"""Build the Xyn.OS logo files and the hand-and-coins picture files.

The calligraphic X-y stroke and the letter n are the founder's artwork, traced once into
design/brand/src/xyn-os.paths.json by trace_brand_source.py. The ".OS" is drawn here to sit beside
that n: same slant, same stroke weights, same shading. The dot takes the accent colour from the
design tokens.

The hand holding three coins is the founder's picture, traced once into
design/brand/src/hand-coins.paths.json by trace_hand_source.py. Here it is only given colours.

Outputs (committed, so nothing needs Python at build time): design/brand/*.svg

Usage:
  python3 design/tools/build_brand.py          write the files
  python3 design/tools/build_brand.py --check  fail if a committed file is stale

Standard library only.
"""
import json
import math
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "brand" / "src" / "xyn-os.paths.json"
HAND_SOURCE = ROOT / "brand" / "src" / "hand-coins.paths.json"
TOKENS = ROOT / "tokens" / "xyn.tokens.json"
OUT = ROOT / "brand"

# ---- Lettering. Sizes are pixels of the founder's source artboard, where the n is 222 tall. ----
SLANT = 0.5            # sideways shift per unit of height; measured on the n, r and i (0.48 to 0.54)
N_BASELINE = 1807      # where the n stands
BASELINE = 1809        # round letters dip 2 px below it, as the original e and z do
CAP_HEIGHT = 264       # O and S: 1.18 times the n, so they read as capitals and still clear the stroke above
STEM = 84              # width of an upright stroke, measured on the n (82 to 87)
BAR = 59               # thickness of a level stroke, measured on the n and the p (57 to 62)
O_WIDTH, S_WIDTH = 400, 384
S_BARS = (60, 56)      # outer bars and middle bar of the S; the two openings share what is left
DOT = (72, 64)
GAPS = (38, 34, 38)    # n to dot, dot to O, O to S
TAIL_AFTER_S = 85      # the original stroke ended this far past its last letter
TAIL_FROM_X, TAIL_BELOW_Y = 3000, 1300   # the part of the stroke that is the level tail
MARK_TAIL_TIP = 3470   # tail length for the stroke used alone: level with the tip of the upper arm
MARGIN = 60

# The hand on a dark ground, as design tokens: a slate hand and a darker cuff with pale lines, bronze coins
# with gold lines. The coins take the bronze of a soft step in the channel rack and their lines the gold of a lit
# one. The founder chose this colouring on 2026-11-29: see docs/design/09-hand-and-coins.md.
HAND_ON_DARK = {"cuff": "bg.raised", "hand": "bg.chassis", "coin": "step.softB", "line": "step.onA", "line-coin": "step.onB"}
HAND_GUIDE_LINE = 1.5  # width of the rings in the coin guide, in pixels of the picture

# Light-on-dark versions map the source greys onto this ramp (lightest, darkest).
ON_DARK = ("#F4F7F9", "#7E8B94")
K = 0.5523             # cubic handle length for a quarter ellipse

# The logo has to look the same in every SVG reader, Qt's (Plasma) and Blender's importer included, and
# readers differ on everything past the basics. So a logo file holds filled paths and straight
# gradients and nothing else; one that needs any other element or attribute fails the build.
PLAIN = {"svg", "title", "defs", "linearGradient", "stop", "path"}
PLAIN_ATTRIBUTES = {"xmlns", "viewBox", "width", "height", "id", "fill", "d", "gradientUnits", "x1", "y1", "x2", "y2", "offset", "stop-color"}


def num(v, places=2):
    return f"{v:.{places}f}".rstrip("0").rstrip(".")


def rounded(verts, cuts):
    """Closed path through a polygon with each corner replaced by a smooth curve.

    cuts[i] is how far corner i is trimmed back along its two edges: one number, or
    (towards the previous corner, towards the next corner)."""
    out = []
    for i, v in enumerate(verts):
        prev, nxt = verts[i - 1], verts[(i + 1) % len(verts)]
        c1, c2 = cuts[i] if isinstance(cuts[i], tuple) else (cuts[i], cuts[i])

        def toward(b, dist):
            length = math.hypot(b[0] - v[0], b[1] - v[1])
            dist = min(dist, length * 0.5)
            return (v[0] + (b[0] - v[0]) * dist / length, v[1] + (b[1] - v[1]) * dist / length)

        start, end = toward(prev, c1), toward(nxt, c2)
        out.append(("L" if out else "M", start))
        out.append(("C", (start[0] + (v[0] - start[0]) * K, start[1] + (v[1] - start[1]) * K), (end[0] + (v[0] - end[0]) * K, end[1] + (v[1] - end[1]) * K), end))
    return out + [("Z",)]


def reverse(path):
    """The same closed path drawn the other way round, so it cuts a hole under the nonzero fill rule."""
    start, cur, segs = path[0][1], path[0][1], []
    for cmd in path[1:]:
        if cmd[0] == "L":
            segs.append(("L", cur))
            cur = cmd[1]
        elif cmd[0] == "C":
            segs.append(("C", cmd[2], cmd[1], cur))
            cur = cmd[3]
    out = [("M", cur)] + list(reversed(segs))
    if cur != start:
        out.append(("L", start))
    return out + [("Z",)]


def glyph_o(width, height):
    """A rounded ring. The larger outer corners are top right and bottom left, the way the p's bowl turns."""
    big, small = 100, 76
    outer = rounded([(0, 0), (width, 0), (width, height), (0, height)], [small, big, small, big])
    big, small = 26, 18
    inner = rounded([(STEM, BAR), (width - STEM, BAR), (width - STEM, height - BAR), (STEM, height - BAR)], [small, big, small, big])
    return outer + reverse(inner)


def glyph_s(width, height):
    """Three level bars joined by a stem on the upper left and one on the lower right.

    The free ends are finished the way the original r, z and e end: one rounded corner, a slanted
    cut, one sharp corner."""
    outer_bar, middle_bar = S_BARS
    opening = (height - 2 * outer_bar - middle_bar) / 2
    y1, y2 = outer_bar, outer_bar + opening
    y3, y4 = y2 + middle_bar, height - outer_bar
    cut, tip, sharp, closed = 10, 22, 1.5, 14
    shoulder, turn = (72, 84), (70, 60)          # (upright, level) and (level, upright)
    verts = [(0, 0), (width, 0), (width - cut, y1), (STEM, y1), (STEM, y2), (width, y2),
             (width, height), (0, height), (cut, y4), (width - STEM, y4), (width - STEM, y3), (0, y3)]
    cuts = [shoulder, tip, sharp, closed, closed, turn, shoulder, tip, sharp, closed, closed, turn]
    return rounded(verts, cuts)


def glyph_dot(width, height, radius=12):
    return rounded([(0, 0), (width, 0), (width, height), (0, height)], [radius] * 4)


def italic(path, x, baseline, height):
    """Stand an upright glyph on the baseline with its bottom left at x, slanted like the wordmark."""
    return [(cmd[0],) + tuple((x + p[0] + SLANT * (height - p[1]), baseline - height + p[1]) for p in cmd[1:]) for cmd in path]


def parse(d):
    """Path data made of M, L, C and Z into a list of commands with points."""
    toks, out, i = re.findall(r"[MLCZ]|-?\d+\.?\d*", d), [], 0
    count = {"M": 1, "L": 1, "C": 3, "Z": 0}
    while i < len(toks):
        cmd = toks[i]
        vals = [float(v) for v in toks[i + 1:i + 1 + 2 * count[cmd]]]
        out.append((cmd,) + tuple((vals[k], vals[k + 1]) for k in range(0, len(vals), 2)))
        i += 1 + 2 * count[cmd]
    return out


def data(path):
    return "".join(cmd[0] + " ".join(f"{num(p[0])} {num(p[1])}" for p in cmd[1:]) for cmd in path)


def extent(paths):
    """Bounding box of some paths, following the curves."""
    xs, ys = [], []
    for path in paths:
        cur = None
        for cmd in path:
            if cmd[0] == "C":
                for k in range(1, 17):
                    t = k / 16
                    u = 1 - t
                    xs.append(u ** 3 * cur[0] + 3 * u * u * t * cmd[1][0] + 3 * u * t * t * cmd[2][0] + t ** 3 * cmd[3][0])
                    ys.append(u ** 3 * cur[1] + 3 * u * u * t * cmd[1][1] + 3 * u * t * t * cmd[2][1] + t ** 3 * cmd[3][1])
            if len(cmd) > 1:
                cur = cmd[-1]
                xs.append(cur[0])
                ys.append(cur[1])
    return min(xs), min(ys), max(xs), max(ys)


def shorten_tail(path, tip):
    """Pull the end of the level tail in to x = tip. Only the tail moves; the X and the y are untouched."""
    old_tip = extent([path])[2]
    scale = (tip - TAIL_FROM_X) / (old_tip - TAIL_FROM_X)

    def move(p):
        return (TAIL_FROM_X + (p[0] - TAIL_FROM_X) * scale, p[1]) if p[0] > TAIL_FROM_X and p[1] > TAIL_BELOW_Y else p

    return [(cmd[0],) + tuple(move(p) for p in cmd[1:]) for cmd in path]


def mix(a, b, t):
    pa, pb = (int(a[i:i + 2], 16) for i in (1, 3, 5)), (int(b[i:i + 2], 16) for i in (1, 3, 5))
    return "#" + "".join(f"{round(x + (y - x) * t):02X}" for x, y in zip(pa, pb))


def shade(grey, lightest, on_dark):
    """A source grey as a colour: itself on a light ground, or the matching step of the light ramp on a dark one."""
    if not on_dark:
        return f"#{grey:02X}{grey:02X}{grey:02X}"
    return mix(ON_DARK[0], ON_DARK[1], min(1.0, max(0.0, (lightest - grey) / lightest)))


def gradient(ident, start, end, stops, on_dark):
    lightest = max(g for _, g in stops)
    # A stop between two neighbours of the same grey adds nothing.
    stops = [s for i, s in enumerate(stops) if not (0 < i < len(stops) - 1 and stops[i - 1][1] == s[1] == stops[i + 1][1])]
    body = "".join(f'<stop offset="{num(o, 3)}" stop-color="{shade(g, lightest, on_dark)}"/>' for o, g in stops)
    return (f'<linearGradient id="{ident}" gradientUnits="userSpaceOnUse" x1="{num(start[0])}" y1="{num(start[1])}" '
            f'x2="{num(end[0])}" y2="{num(end[1])}">{body}</linearGradient>')


def letter_stops(rows, top):
    """Shading of the letters from the top of the capitals to the baseline. Inside the n it is the n's own
    measured shading; above the n it carries on a little lighter."""
    first_y, first_grey = rows[0]
    span = BASELINE - top
    stops = [(0.0, min(first_grey + round((first_y - top) * 0.1), 255))]
    last = None
    for y, grey in rows[::3] + [rows[-1]]:
        if grey != last or grey:
            stops.append((round((y - top) / span, 3), grey))
        last = grey
    stops.append((1.0, rows[-1][1]))
    return stops


def svg(view, defs, body, title):
    x0, y0, x1, y1 = view
    w, h = x1 - x0, y1 - y0
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{num(x0)} {num(y0)} {num(w)} {num(h)}" width="{num(w / 4)}" height="{num(h / 4)}">\n'
            f"<!-- Generated by design/tools/build_brand.py. Do not edit by hand. -->\n"
            f"<title>{title}</title>\n"
            + (f"<defs>{defs}</defs>\n" if defs else "")
            + body + "\n</svg>\n")


def circle(cx, cy, r, turn=1):
    """A circle as four cubic arcs, clockwise on screen for turn 1 and the other way for turn -1."""
    out = [f"M{num(cx + r)} {num(cy)}"]
    for quarter in range(4):
        a, b = turn * quarter * math.pi / 2, turn * (quarter + 1) * math.pi / 2
        points = ((cx + r * math.cos(a) - turn * K * r * math.sin(a), cy + r * math.sin(a) + turn * K * r * math.cos(a)),
                  (cx + r * math.cos(b) + turn * K * r * math.sin(b), cy + r * math.sin(b) - turn * K * r * math.cos(b)),
                  (cx + r * math.cos(b), cy + r * math.sin(b)))
        out.append("C" + " ".join(f"{num(x)} {num(y)}" for x, y in points))
    return "".join(out) + "Z"


def hand_files(tokens):
    """The traced hand-and-coins picture in three colourings, and a guide to its coins. The layers are already in painting order."""
    src = json.loads(HAND_SOURCE.read_text(encoding="utf-8"))
    width, height = src["size"]
    made = src["sourceColours"]

    def token(path):
        group, name = path.split(".")
        return tokens["color"][group][name]["$value"]

    def sheet(body, title):
        return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}">\n'
                "<!-- Generated by design/tools/build_brand.py. Do not edit by hand. -->\n"
                f"<title>{title}</title>\n{body}\n</svg>\n")

    def picture(fills, title):
        return sheet("\n".join(f'<path id="{name}" fill="{fills[name]}" d="{d}"/>' for name, d in src["layers"].items() if name in fills), title)

    def guide():
        """The edge of each coin's face as a thin ring with its centre marked, the coin at the back first."""
        rings = (circle(c["cx"], c["cy"], c["r"] + HAND_GUIDE_LINE / 2) + circle(c["cx"], c["cy"], c["r"] - HAND_GUIDE_LINE / 2, -1) + circle(c["cx"], c["cy"], 2)
                 for c in src["coins"])
        return sheet("\n".join(f'<path id="coin-{index}" fill="{token("accent.base")}" d="{d}"/>' for index, d in enumerate(rings, 1)), "Hand and coins: where the three coins are")

    return {
        "hand-coins.svg": picture({"cuff": made["cuff"], "hand": made["hand"], "coin": made["coin"], "line": made["line"], "line-coin": made["line"]}, "Hand and coins"),
        "hand-coins-on-dark.svg": picture({name: token(path) for name, path in HAND_ON_DARK.items()}, "Hand and coins"),
        "hand-coins-white.svg": picture({"line": "#FFFFFF", "line-coin": "#FFFFFF"}, "Hand and coins, lines only"),
        "hand-coins-guide.svg": guide(),
    }


def build():
    src = json.loads(SOURCE.read_text(encoding="utf-8"))
    tokens = json.loads(TOKENS.read_text(encoding="utf-8"))
    accent = tokens["color"]["accent"]["base"]["$value"]
    stroke_long, letter_n = parse(src["stroke"]["d"]), parse(src["n"]["d"])
    grad = src["stroke"]["gradient"]

    # Lay out the new letters from the right foot of the n.
    x = src["n"]["footRight"] + GAPS[0]
    dot = italic(glyph_dot(*DOT), x, N_BASELINE, DOT[1])
    x += DOT[0] + GAPS[1]
    letter_o = italic(glyph_o(O_WIDTH, CAP_HEIGHT), x, BASELINE, CAP_HEIGHT)
    x += O_WIDTH + GAPS[2]
    letter_s = italic(glyph_s(S_WIDTH, CAP_HEIGHT), x, BASELINE, CAP_HEIGHT)
    word_right = x + S_WIDTH + SLANT * CAP_HEIGHT
    stroke_short = shorten_tail(stroke_long, word_right + TAIL_AFTER_S)
    stroke_mark = shorten_tail(stroke_long, MARK_TAIL_TIP)
    letters = [letter_n, letter_o, letter_s]
    top = BASELINE - CAP_HEIGHT

    def frame(paths):
        x0, y0, x1, y1 = extent(paths)
        return (math.floor(x0) - MARGIN, math.floor(y0) - MARGIN, math.ceil(x1) + MARGIN, math.ceil(y1) + MARGIN)

    def lockup(stroke, on_dark=False, flat=None):
        if flat:
            defs, fills = "", (flat, flat, flat)
        else:
            defs = gradient("xyn-stroke", grad["from"], grad["to"], grad["stops"], on_dark) + gradient("xyn-letters", (0, top), (0, BASELINE), letter_stops(src["n"]["rows"], top), on_dark)
            fills = ("url(#xyn-stroke)", "url(#xyn-letters)", accent)
        body = (f'<path id="stroke" fill="{fills[0]}" d="{data(stroke)}"/>\n'
                f'<path id="letters" fill="{fills[1]}" d="{"".join(data(p) for p in letters)}"/>\n'
                f'<path id="dot" fill="{fills[2]}" d="{data(dot)}"/>')
        return svg(frame([stroke, dot] + letters), defs, body, "Xyn.OS")

    def mark(on_dark=False):
        defs = gradient("xyn-stroke", grad["from"], grad["to"], grad["stops"], on_dark)
        return svg(frame([stroke_mark]), defs, f'<path id="stroke" fill="url(#xyn-stroke)" d="{data(stroke_mark)}"/>', "Xyn")

    def construction():
        """The wordmark with its guide lines: what was measured on the n and reused for the new letters."""
        colour = tokens["color"]
        text, ink, ghost = colour["text"]["secondary"]["$value"], colour["text"]["primary"]["$value"], colour["bg"]["hover"]["$value"]
        n_left, n_top = extent([letter_n])[:2]
        o_start = src["n"]["footRight"] + GAPS[0] + DOT[0] + GAPS[1]
        s_start = o_start + O_WIDTH + GAPS[2]
        x0, x1 = n_left - 470, word_right + 520
        y0, y1 = top - 230, BASELINE + 170

        def label(x, y, words, anchor="start"):
            return f'<text x="{num(x)}" y="{num(y)}" text-anchor="{anchor}" fill="{text}" font-family="Inter, Helvetica, Arial, sans-serif" font-size="34">{words}</text>'

        def rule(xa, ya, xb, yb, dash=True):
            return f'<path d="M{num(xa)} {num(ya)}L{num(xb)} {num(yb)}" stroke="{accent}" stroke-width="3"{" stroke-dasharray=\"14 10\"" if dash else ""} fill="none"/>'

        def level(y, words, dy):
            return rule(n_left - 60, y, word_right + 70, y) + label(n_left - 80, y + dy, words, "end")

        def slant(foot):
            return rule(foot - SLANT * 22, BASELINE + 22, foot + SLANT * (BASELINE - top + 110), top - 110)   # stops short of the labels under the baseline

        def span(xa, ya, xb, yb, end):
            """A measuring mark from a to b with a short stop at each end."""
            (ex, ey) = end
            return rule(xa, ya, xb, yb, dash=False) + rule(xa - ex, ya - ey, xa + ex, ya + ey, dash=False) + rule(xb - ex, yb - ey, xb + ex, yb + ey, dash=False)

        stem_y = N_BASELINE + 44
        bar_x = s_start + S_WIDTH + SLANT * CAP_HEIGHT + 60
        parts = [
            f'<path fill="{ghost}" d="{data(stroke_short)}"/>',
            f'<path fill="{ink}" d="{"".join(data(p) for p in letters)}{data(dot)}"/>',
            level(top, f"capital height {CAP_HEIGHT}", -14),
            level(n_top, f"n height {round(N_BASELINE - n_top)}", 40),
            level(N_BASELINE, "baseline", 12),
            slant(n_left), slant(o_start), slant(s_start),
            label(s_start + SLANT * (BASELINE - top + 110) + 24, top - 84, "slant: 1 across, 2 up"),
            span(n_left, stem_y, n_left + STEM, stem_y, (0, 12)) + label(n_left + STEM + 24, stem_y + 12, f"upright stroke {STEM}"),
            span(bar_x, top, bar_x, top + S_BARS[0], (12, 0)) + label(bar_x + 26, top + S_BARS[0] / 2 + 12, f"level stroke {S_BARS[0]} (O: {BAR})"),
        ]
        return svg((x0, y0, x1, y1), "", "\n".join(parts), "Xyn.OS lettering construction")

    def icon():
        tile = tokens["color"]["bg"]
        defs = (f'<linearGradient id="xyn-tile" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="0" y2="1024"><stop offset="0" stop-color="{tile["raised"]["$value"]}"/><stop offset="1" stop-color="{tile["well"]["$value"]}"/></linearGradient>'
                f'<linearGradient id="xyn-x" gradientUnits="userSpaceOnUse" x1="0" y1="96" x2="0" y2="928"><stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="{mix(ON_DARK[0], ON_DARK[1], 0.6)}"/></linearGradient>')
        lamp = italic(glyph_dot(172, 156, 30), 640, 892, 156)
        # The tile is a path, not a rect: SVG readers do not agree on how to round the corners of a rect.
        r = src["icon"]["radius"]
        body = (f'<path id="tile" fill="url(#xyn-tile)" d="{data(rounded([(0, 0), (1024, 0), (1024, 1024), (0, 1024)], [r] * 4))}"/>\n'
                f'<path id="x" fill="url(#xyn-x)" d="{data(parse(src["icon"]["d"]))}"/>\n'
                f'<path id="dot" fill="{accent}" d="{data(lamp)}"/>')
        return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="256" height="256">\n'
                "<!-- Generated by design/tools/build_brand.py. Do not edit by hand. -->\n<title>Xyn.OS</title>\n"
                f"<defs>{defs}</defs>\n{body}\n</svg>\n")

    return {
        "xyn-os.svg": lockup(stroke_short),
        "xyn-os-on-dark.svg": lockup(stroke_short, on_dark=True),
        "xyn-os-black.svg": lockup(stroke_short, flat="#000000"),
        "xyn-os-white.svg": lockup(stroke_short, flat="#FFFFFF"),
        "xyn-os-long-tail.svg": lockup(stroke_long),
        "xyn-os-long-tail-on-dark.svg": lockup(stroke_long, on_dark=True),
        "xyn-mark.svg": mark(),
        "xyn-mark-on-dark.svg": mark(on_dark=True),
        "xyn-icon.svg": icon(),
        "xyn-os-construction.svg": construction(),
        **hand_files(tokens),
    }


def not_plain(name, text):
    """Elements and attributes of a built file that fall outside the plain set.

    The construction sheet is documentation, not a logo: it may also hold text and outlined guide lines."""
    if name == "xyn-os-construction.svg":
        return []
    elements = set(re.findall(r"<([A-Za-z][A-Za-z0-9:-]*)", text)) - PLAIN
    attributes = set(re.findall(r'\s([A-Za-z][A-Za-z0-9:-]*)="', text)) - PLAIN_ATTRIBUTES
    return sorted(elements) + sorted(attributes)


def main():
    check = "--check" in sys.argv[1:]
    stale = []
    for name, text in build().items():
        if not_plain(name, text):
            sys.exit(f"{name} uses {', '.join(not_plain(name, text))}, which the simple SVG readers do not draw")
        target = OUT / name
        if check:
            if not target.exists() or target.read_text(encoding="utf-8") != text:
                stale.append(name)
        else:
            target.write_text(text, encoding="utf-8")
            print(f"wrote {target.relative_to(ROOT.parent)}")
    if stale:
        sys.exit("stale: " + ", ".join(stale) + ". Run python3 design/tools/build_brand.py")
    if check:
        print("brand files are current")


if __name__ == "__main__":
    main()
