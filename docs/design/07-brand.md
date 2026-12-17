# 07 — Brand: the Xyn.OS logo

**Status:** proposed, first draft (2026-11-29). The founder asked for the XynPrize logo with the "Prize" cut and "a cool .OS" added. This is that logo, the files it comes in, and the rules for using it. The boot animation that ends on it is a later document.

![Brand sheet](../../design/preview/brand.png)

## What it is made of

| Part | Where it comes from |
|---|---|
| The calligraphic **X** whose lower stroke hooks into a **y** | The founder's XynPrize artwork, traced. Not redrawn, not restyled |
| The **n** | The same artwork, traced |
| The **dot**, the **O** and the **S** | Drawn here to sit beside that n |

The founder's layered source file is his and is not in the repository. Two outlines were traced from it once, with the shading measured from its pixels, and stored in [`design/brand/src/xyn-os.paths.json`](../../design/brand/src/xyn-os.paths.json). The logo files are built from that and from the numbers below.

## How the .OS was drawn

The n in the source file is a picture of a letter, not text, so there was no font to set the new letters in. They were drawn from measurements instead. Nothing is taken from a font file.

![Construction](../../design/brand/xyn-os-construction.svg)

| Measured on the original lettering | Value | Used for |
|---|---|---|
| Slant of the n, r and i | 0.48 to 0.54 across for each 1 up | New letters lean 0.5 |
| Width of an upright stroke of the n | 82 to 87 | 84 |
| Thickness of a level stroke (n, and the bowl of the old p) | 57 to 62 | 59 on the O; 60, 56, 60 on the three bars of the S |
| Height of the n | 222 | Capitals are 264, which is 1.18 times the n |
| How the old r, z and e end | One rounded corner, a slanted cut, one sharp corner | Both ends of the S |
| Shading of the n | Mid grey at the top, black from two thirds of the way down | One shading runs across the n, the O and the S. Inside the n it is the n's own, as measured |

Units are pixels of the source artboard.

**Why capitals.** O and S have the same shape in capitals and in small letters, so only their height says which they are. At the height of the n the name would read "xyn.os". At 1.18 times it reads **Xyn.OS**, and the capitals still clear the stroke above them by about as much as the dot of the old i did.

**The dot is the light.** It is the full stop of the lettering, a slanted block like the dot of the old i, and it is the one part of the logo with colour: `color.accent.base`, the amber of a lit control. In the boot animation it is the last thing to come on.

## The tail of the X

In the original the long tail of the X ends just past the last letter of "Xynprize". "Xyn.OS" is a shorter word. Two versions are built, and **the founder chose the shortened one** (2026-11-29):

- **Tail shortened** (the logo; every file without `long-tail` in its name): the level part of the tail is pulled in so it again ends just past the last letter, 85 units beyond the S as it was beyond the e. Only the tail moves. The X, the y and the taper of the tail are untouched.
- **Tail as drawn** (`xyn-os-long-tail*.svg`, kept as an alternate): the stroke exactly as it is in the source, reaching well past the S.

Both are on the brand sheet.

## Files

All in [`design/brand/`](../../design/brand/README.md). Each is the plainest SVG there is: filled paths and straight gradients, with no clip paths, filters, outlines, text or rectangles. SVG readers differ on the finer features (the [evidence](#evidence) has one case), and what these files use is drawn the same way by all of them. The build fails if a logo file needs anything more. The construction sheet is the exception: it has guide lines and text labels and is for documentation only.

| File | Use |
|---|---|
| `xyn-os-on-dark.svg` | The logo on the interface and on the boot screen |
| `xyn-os.svg` | The logo on white or paper, with the original grey-to-black shading |
| `xyn-os-white.svg`, `xyn-os-black.svg` | One flat colour |
| `xyn-os-long-tail.svg`, `xyn-os-long-tail-on-dark.svg` | Alternate with the tail as drawn. Not the logo |
| `xyn-mark.svg`, `xyn-mark-on-dark.svg` | The stroke alone |
| `xyn-icon.svg` | Square icon: the crossing of the X on a dark tile, with the dot |
| `xyn-os-construction.svg` | The guide lines above |

Colours:

| Where | Colour |
|---|---|
| Dot | `color.accent.base` (`#FF9E3D`), read from the tokens at build time |
| On a dark ground | A ramp from `#F4F7F9` at the lightest to `#7E8B94` at the darkest |
| On a light ground | The greys measured from the source: `#D5D5D5` down to near black on the stroke, mid grey down to black on the letters |
| Icon tile | `color.bg.raised` at the top to `color.bg.well` at the foot |

## Using it

- Leave clear space the height of the n on every side.
- Dark grounds are the home of this logo. Use `xyn-os.svg` only on white or near white.
- Do not stretch, re-slant, outline or recolour it, and do not set it on a track colour. The dot is the only part that takes colour.
- No glow and no shadow on the still logo. Light and movement belong to the boot animation.
- The full logo holds down to 160 px wide. Smaller than that, use the icon or the stroke alone. The icon is drawn for 16 px and up.
- In running text the name is written as text, not as a picture.

## Rebuild

```sh
python3 design/tools/build_brand.py          # writes the SVG files
python3 design/tools/build_brand.py --check  # fails if a committed file is stale
node design/preview/shot.js brand            # redraws the brand sheet
```

`design/tools/trace_brand_source.py` made `xyn-os.paths.json` from the source file. It is only needed again if the artwork changes, and it needs the founder's file. The stroke is traced with potrace. The n has straight stems and sharp feet, which a general tracer rounds, so it goes through `design/tools/outline_fit.py`, which fits exact straight lines, sharp corners and as few curves as the tolerance allows.

## Evidence

- `python3 design/tools/build_brand.py --check` passes: fourteen files current, ten of the logo and the four hand-and-coins files of [09](09-hand-and-coins.md).
- Tracing compared with the source pixels, on the 3353 px wide artwork: the traced stroke and the original share 99.64% of their combined area, with a worst miss of 1 px (67 curve segments); for the n it is 99.65% and 1 px (15 segments). The stroke's shading is one straight gradient at 77.5 degrees, fitted with a residual of 1.3 grey levels out of 255.
- `design/preview/brand.png` is rendered with headless Chromium from the committed files.
- Second renderer: every file was drawn 800 px wide in Chromium and in CairoSVG and the two pictures compared pixel by pixel on black, white and grey. For the nine logo files at most 0.03% of pixels differ by more than a quarter of full brightness, all of them single pixels along edges, and the total ink agrees to 0.03%. The construction sheet differs more (0.8%) because the two set its text labels in different fonts.
- That comparison found one real fault, now fixed: the icon's tile was a `rect` with rounded corners, and the two renderers rounded it differently by about a pixel. The tile is now a path, and `build_brand.py` refuses to write a logo file that holds anything but filled paths and gradients.
- Blender 5.3 (the `bpy` module) imports `xyn-os-white.svg` as three curve objects: stroke, letters and dot.
- **Not** tested: drawing by Qt's SVG renderer in a Plasma session, Inkscape, or print. No file here is wired into the OS yet.

## Still open

1. **Licence of the logo.** ADR 018 covers code, Nix modules, scripts and docs. Whether the logo files are under the same licence or reserved as the project's mark is the founder's decision and has not been made.
2. **The original lettering.** If "nprize" was set in a typeface the founder can name, its own O and S could replace the drawn ones, and its licence should be checked for use in a logo. The source file holds the letters as pictures, so the typeface could not be read from it.
3. **Spelling in text.** The logo reads Xyn.OS. The repository's docs write XynOS. One of them should win.
