#!/usr/bin/env python3
"""Generate derived theme files from design/tokens/xyn.tokens.json.

Outputs (committed, so nothing needs Python at build time):
  design/tokens/xyn.tokens.css   CSS custom properties, used by the HTML preview
  design/kde/XynDark.colors      KDE Plasma colour scheme

Usage:
  python3 design/tools/build_tokens.py          write the outputs
  python3 design/tools/build_tokens.py --check  fail if outputs are stale or a contrast rule breaks

Standard library only.
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "tokens" / "xyn.tokens.json"
CSS_OUT = ROOT / "tokens" / "xyn.tokens.css"
KDE_OUT = ROOT / "kde" / "XynDark.colors"

# (foreground, background, minimum WCAG contrast ratio)
CONTRAST_RULES = [
    ("color.text.primary", "color.bg.base", 7.0),
    ("color.text.primary", "color.bg.panel", 7.0),
    ("color.text.primary", "color.bg.raised", 7.0),
    ("color.text.primary", "color.bg.overlay", 7.0),
    ("color.text.primary", "color.bg.chassis", 7.0),
    ("color.text.primary", "color.select.fill", 7.0),
    ("color.text.secondary", "color.bg.panel", 4.5),
    ("color.text.secondary", "color.bg.raised", 4.5),
    ("color.text.secondary", "color.bg.chassis", 4.5),
    ("color.text.muted", "color.bg.panel", 4.5),
    ("color.text.muted", "color.bg.chassis", 3.0),
    ("color.text.onAccent", "color.accent.base", 7.0),
    ("color.text.onAccent", "color.state.solo", 7.0),
    ("color.text.onAccent", "color.state.record", 4.5),
    ("color.text.onAccent", "color.state.play", 4.5),
    # The selected mixer strip's number is dark text on violet.
    ("color.text.onAccent", "color.select.base", 7.0),
    # Non-text indicators need 3:1 against what they sit on.
    ("color.accent.base", "color.bg.panel", 3.0),
    ("color.accent.base", "color.bg.control", 3.0),
    ("color.accent.base", "color.bg.chassis", 3.0),
    ("color.accent.base", "color.grid.lane", 3.0),
    ("color.select.base", "color.bg.panel", 3.0),
    ("color.select.base", "color.bg.chassis", 3.0),
    ("color.border.focus", "color.bg.raised", 3.0),
    # Control outlines are dark. They must show on the grey tool windows and around a button.
    ("color.border.strong", "color.bg.chassis", 2.0),
    ("color.border.strong", "color.bg.control", 1.8),
    ("color.meter.low", "color.bg.well", 3.0),
    ("color.meter.clip", "color.bg.well", 3.0),
    # The mute light: lit must stand out from the surface it sits on.
    ("color.state.play", "color.bg.raised", 3.0),
    ("color.state.play", "color.bg.chassis", 3.0),
    ("color.state.solo", "color.bg.raised", 3.0),
    ("color.state.solo", "color.bg.chassis", 3.0),
    # A lit step must be unmistakable next to an unlit one of the same group.
    ("color.step.onA", "color.step.offA", 4.5),
    ("color.step.onB", "color.step.offB", 4.5),
    ("color.step.softA", "color.step.offA", 2.0),
    ("color.step.softB", "color.step.offB", 2.0),
    # Unlit steps are near black on the tool window grey.
    ("color.step.offA", "color.bg.chassis", 1.5),
    ("color.step.offB", "color.bg.chassis", 1.5),
    # The slot is a small window: lighter than an unlit cap, darker than a soft one, white when lit.
    ("color.step.slot", "color.step.offA", 1.5),
    ("color.step.slot", "color.step.offB", 1.5),
    ("color.step.slot", "color.step.softA", 1.5),
    ("color.step.slot", "color.step.softB", 1.5),
    # Black caps (knobs, transport buttons) on the tool window grey, the metal fader cap on its dark slot,
    # and what is drawn on them.
    ("color.cap.base", "color.bg.chassis", 1.5),
    ("color.cap.metal", "color.bg.panel", 3.0),
    ("color.cap.index", "color.cap.metal", 4.5),
    ("color.text.primary", "color.cap.base", 7.0),
    # Grid lines are darker than the lanes they divide.
    ("color.grid.bar", "color.grid.lane", 1.5),
    ("color.key.label", "color.key.white", 7.0),
    ("color.key.label", "color.key.lit", 7.0),
]

# (darker, lighter). A contrast ratio is the same whichever colour is the dark one, so the pairs
# whose rule above depends on a direction are also checked for it here.
DARKER_RULES = [
    ("color.border.strong", "color.bg.chassis"),
    ("color.border.strong", "color.bg.control"),
    ("color.step.offA", "color.bg.chassis"),
    ("color.step.offB", "color.bg.chassis"),
    ("color.step.offA", "color.step.slot"),
    ("color.step.offB", "color.step.slot"),
    ("color.step.slot", "color.step.softA"),
    ("color.step.slot", "color.step.softB"),
    ("color.cap.base", "color.bg.chassis"),
    ("color.cap.pressed", "color.cap.base"),
    ("color.grid.bar", "color.grid.lane"),
]


def flatten(node, path=()):
    """Yield (dotted.path, value) for every token."""
    if isinstance(node, dict) and "$value" in node:
        yield ".".join(path), node["$value"]
        return
    if isinstance(node, dict):
        for key, child in node.items():
            if not key.startswith("$"):
                yield from flatten(child, path + (key,))


def rgb(hex_colour):
    h = hex_colour.lstrip("#")
    return tuple(int(h[i : i + 2], 16) for i in (0, 2, 4))


def luminance(hex_colour):
    def channel(v):
        v /= 255
        return v / 12.92 if v <= 0.03928 else ((v + 0.055) / 1.055) ** 2.4

    r, g, b = (channel(v) for v in rgb(hex_colour))
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(a, b):
    la, lb = sorted((luminance(a), luminance(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


def css_value(value):
    if isinstance(value, list):
        return ", ".join(f'"{v}"' if " " in v else v for v in value)
    if isinstance(value, dict):  # shadow
        return "{offsetX} {offsetY} {blur} {spread} {color}".format(**value)
    return str(value)


def build_css(tokens):
    lines = [
        "/* Generated by design/tools/build_tokens.py from xyn.tokens.json. Do not edit. */",
        ":root {",
    ]
    for path, value in tokens.items():
        name = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "-", path).lower().replace(".", "-")
        lines.append(f"  --xyn-{name}: {css_value(value)};")
    lines.append("}")
    return "\n".join(lines) + "\n"


def build_kde(tokens):
    def c(path):
        return ",".join(str(v) for v in rgb(tokens["color." + path]))

    def section(name, background, alternate, foreground="text.primary"):
        return [
            f"[Colors:{name}]",
            f"BackgroundAlternate={c(alternate)}",
            f"BackgroundNormal={c(background)}",
            f"DecorationFocus={c('select.base')}",
            f"DecorationHover={c('accent.base')}",
            f"ForegroundActive={c('accent.base')}",
            f"ForegroundInactive={c('text.secondary')}",
            f"ForegroundLink={c('state.info')}",
            f"ForegroundNegative={c('state.error')}",
            f"ForegroundNeutral={c('state.warning')}",
            f"ForegroundNormal={c(foreground)}",
            f"ForegroundPositive={c('state.ok')}",
            f"ForegroundVisited={c('select.base')}",
            "",
        ]

    lines = [
        "# Generated by design/tools/build_tokens.py from design/tokens/xyn.tokens.json. Do not edit.",
        "[ColorEffects:Disabled]",
        "Color=56,56,56",
        "ColorAmount=0",
        "ColorEffect=0",
        "ContrastAmount=0.65",
        "ContrastEffect=1",
        "IntensityAmount=0.1",
        "IntensityEffect=2",
        "",
        "[ColorEffects:Inactive]",
        "ChangeSelectionColor=true",
        "Color=112,111,110",
        "ColorAmount=0.025",
        "ColorEffect=2",
        "ContrastAmount=0.1",
        "ContrastEffect=2",
        "Enable=false",
        "IntensityAmount=0",
        "IntensityEffect=0",
        "",
    ]
    lines += section("Button", "bg.control", "bg.hover")
    lines += section("Complementary", "bg.base", "bg.panel")
    lines += section("Header", "bg.raised", "bg.panel")
    lines += section("Header][Inactive", "bg.panel", "bg.base")
    lines += section("Selection", "select.fill", "select.fill")
    lines += section("Tooltip", "bg.overlay", "bg.raised")
    lines += section("View", "bg.panel", "grid.laneAlt")
    lines += section("Window", "bg.raised", "bg.panel")
    lines += [
        "[General]",
        "ColorScheme=XynDark",
        "Name=Xyn Dark",
        "shadeSortColumn=true",
        "",
        "[KDE]",
        "contrast=4",
        "",
        "[WM]",
        f"activeBackground={c('bg.raised')}",
        f"activeBlend={c('text.primary')}",
        f"activeForeground={c('text.primary')}",
        f"inactiveBackground={c('bg.panel')}",
        f"inactiveBlend={c('text.secondary')}",
        f"inactiveForeground={c('text.secondary')}",
    ]
    return "\n".join(lines) + "\n"


def main():
    check = "--check" in sys.argv[1:]
    tokens = dict(flatten(json.loads(SOURCE.read_text())))
    failed = False

    for fg, bg, minimum in CONTRAST_RULES:
        ratio = contrast(tokens[fg], tokens[bg])
        ok = ratio >= minimum
        failed |= not ok
        print(f"{'ok  ' if ok else 'FAIL'} {ratio:5.2f} (min {minimum:>4}) {fg} on {bg}")

    for darker, lighter in DARKER_RULES:
        ok = luminance(tokens[darker]) < luminance(tokens[lighter])
        failed |= not ok
        print(f"{'ok  ' if ok else 'FAIL'} {darker} is darker than {lighter}")

    # Every track colour must carry dark text; every dim track colour must carry light text.
    for path, value in tokens.items():
        if not path.startswith("color.track."):
            continue
        dim = path.endswith("Dim")
        ratio = contrast(tokens["color.text.primary" if dim else "color.text.onAccent"], value)
        ok = ratio >= 4.5
        failed |= not ok
        if not ok:
            print(f"FAIL {ratio:5.2f} (min  4.5) label on {path}")
    print("track colours: label contrast checked")

    for path, content in ((CSS_OUT, build_css(tokens)), (KDE_OUT, build_kde(tokens))):
        if check:
            if not path.exists() or path.read_text() != content:
                print(f"STALE {path.relative_to(ROOT.parent)}; run design/tools/build_tokens.py")
                failed = True
        else:
            path.write_text(content)
            print(f"wrote {path.relative_to(ROOT.parent)}")

    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
