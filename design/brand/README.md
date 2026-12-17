# Xyn.OS logo and picture files

Everything in this folder except `src/` is written by `design/tools/build_brand.py`. Do not edit the SVG files by hand; change the script or the source paths and run it again. The files hold only paths and straight gradients, and the script refuses to write anything else. The reasoning is in [docs/design/07-brand.md](../../docs/design/07-brand.md).

| File | Use it for |
|---|---|
| `xyn-os-on-dark.svg` | **The logo on the interface**, the boot screen and any dark ground. Light ramp, amber dot |
| `xyn-os.svg` | The logo on white or paper. The grey-to-black shading of the original artwork, amber dot |
| `xyn-os-white.svg`, `xyn-os-black.svg` | One flat colour, dot included. Engraving, stencils, one-colour print, text-mode fallbacks |
| `xyn-os-long-tail.svg`, `xyn-os-long-tail-on-dark.svg` | Alternate: the same logo with the tail of the X at the length it was drawn for "Xynprize". The founder chose the shortened tail on 2026-11-29, so these are not the logo |
| `xyn-mark.svg`, `xyn-mark-on-dark.svg` | The X-y stroke alone, for places where the name is already written next to it |
| `xyn-icon.svg` | Square icon: the crossing of the X on a dark tile with the amber dot. Launcher button, task switcher, file icon. Three paths, with no clip path and no `rect`, so every SVG reader draws the same thing |
| `xyn-os-construction.svg` | The lettering with its guide lines. Documentation only |
| `src/xyn-os.paths.json` | The X-y stroke and the n, traced from the founder's source artwork, with the measured shading. Input to the build script |
| `hand-coins.svg` | The founder's hand-and-coins drawing, traced, in the five colours of his picture. Kept as the record of the original |
| `hand-coins-on-dark.svg` | **The picture as Xyn.OS wears it**, on the boot screen and any dark ground: slate hand, bronze coins, silver lines, gold lines on the coins. The founder chose this colouring on 2026-11-29 |
| `hand-coins-white.svg` | The same drawing, lines only, in white |
| `hand-coins-guide.svg` | The edges of the three coins as thin rings with their centres marked. A guide for placing the coins, not a picture |
| `src/hand-coins.paths.json` | The five traced layers of the drawing (`cuff`, `hand`, `coin`, `line`, `line-coin`, in painting order) and the three coins as circles. Coordinates are pixels of the founder's 664 x 800 picture. Input to the build script |

## Whose it is

The X-y stroke and the n are the founder's own artwork, taken from his XynPrize logo. The layered source file stays with him and is **not** in this repository; `src/xyn-os.paths.json` holds only the two traced outlines and the measured shading.

The hand and coins is the founder's picture, which he says his team made. The picture itself stays with him and is **not** in this repository; `src/hand-coins.paths.json` holds only the traced layers. How it was traced and checked is in [docs/design/09-hand-and-coins.md](../../docs/design/09-hand-and-coins.md).

[ADR 018](../../docs/adr/018-license.md) licenses the code, Nix modules, scripts and docs in this repository. It does not mention logos or pictures. **Whether these files carry that licence or are reserved as the project's mark has not been decided.** Until the founder decides, do not reuse the logo or the picture for another product.

## Rules for the logo

- Keep clear space the height of the n on every side.
- Do not stretch, slant, outline or recolour it. The dot is the only part that takes colour, and its colour is `color.accent.base`.
- No glow or shadow on the still logo. Movement and light belong to the boot animation.
- Below 160 px wide, use `xyn-icon.svg` or `xyn-mark*.svg` instead of the full logo.

## Rules for the hand and coins

- The files are the founder's drawing shape for shape. Do not redraw, smooth or simplify them by hand.
- Recolour by layer only, in `build_brand.py`. The colours of `hand-coins-on-dark.svg` are the ones he chose, and they come from the tokens.
- Under about 160 px tall the hatching closes up and the picture reads as a shape.
- The 3D relief is built from `src/hand-coins.paths.json` by `design/blender/hand_relief.py` and checked against `hand-coins-on-dark.svg`. It gives each traced shape a height and draws nothing. See [docs/design/10-hand-relief.md](../../docs/design/10-hand-relief.md). The boot sequence is made from that relief and ends on `xyn-os-on-dark.svg`: [docs/design/11-boot-sequence.md](../../docs/design/11-boot-sequence.md).

## Rebuild

```sh
python3 design/tools/build_brand.py          # writes the SVG files
python3 design/tools/build_brand.py --check  # fails if a committed file is stale
node design/preview/shot.js brand            # redraws design/preview/brand.png
```

Retracing is needed only if the source artwork changes. It needs the founder's file and a few Python packages named at the top of each script:

```sh
python3 design/tools/trace_brand_source.py /path/to/xnyprize_logo_designs.psd
python3 design/tools/trace_hand_source.py /path/to/hand_coins.png --report
python3 design/tools/check_hand_trace.py /path/to/hand_coins.png   # after a new trace and build
node design/preview/shot.js hand                                    # redraws design/preview/hand.png
python3 design/tools/check_hand_relief.py                           # the 3D relief is still the drawing (needs Blender)
python3 design/tools/check_boot.py                                  # the boot sequence still starts on the drawing and ends on the logo (needs Blender)
```
