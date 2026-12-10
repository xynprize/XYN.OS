# 09 — Hand and coins

**Status:** first draft (2026-11-29). The founder has chosen its colouring; the rest is proposed. The founder's drawing of an open hand holding three coins, traced into curves so it can be scaled, recoloured, built in 3D and animated for the boot screen. This document covers the traced picture, the files it comes in, the colouring the founder chose for Xyn.OS and how the trace was checked. The 3D build is [10](10-hand-relief.md). The boot animation is a later document and does not exist yet.

![Hand and coins sheet](../../design/preview/hand.png)

## What was asked

The founder wants a boot screen of his own, in 3D, built on this picture. On redrawing it he said: "I think we could use something fresh but it needs to look good, the original has some detail we dont want to lose."

So nothing here is redrawn. Every outline, hatch stroke and coin dot of his picture is kept as its own shape, and the "fresh" part is a second colouring offered beside his own, which he chose for the boot screen on 2026-11-29.

## The picture

His picture is 664 × 800 pixels. It is his and is **not** in the repository. It holds five flat colours:

| Part | Colour | Brightness (0 to 255) |
|---|---|---|
| Ground | white `#FFFFFF` | 255 |
| Lines: outlines, hatching, the figures on the coins | green `#06F66F` | 159 |
| Coins | pink `#EA32CE` | 123 |
| Hand | magenta `#E60BED` | 102 |
| Cuff | dark green `#355442` | 73 |

Two things about the file decided how it had to be traced.

**Its brightness is sharp and its colour is soft.** Halve the picture's two colour channels on the even pixel grid, enlarge them again, and they come back within 0.6 and 1.2 levels of what they were; on the three other grid positions the loss is 0.8 to 2.3. Do the same to its brightness and it loses 1.9 levels wherever the grid sits. The file holds colour at half size, the way a JPEG does, and brightness at full size. So a magenta dash one pixel tall on a green line is a dull dark green in the file. A tracer that goes by colour drops that dash or hands it to the cuff. The first version of the tracing tool went by colour and did exactly that, and its own check passed. The fault showed in a diagnostic picture of the wrist, and the tool was rewritten to read position from brightness.

**The drawing runs off the picture on all four sides:** 16 pixels of cuff at the top, 83 at the right, 27 at the bottom and 20 at the left. On the right and at the bottom the outermost pixels are about a third lighter than the drawing, as if the picture had been cut part of a pixel past its edge. The tool reads that last column and last row as the ones inside them, so the drawing ends cleanly at the edge.

## How it is traced

`design/tools/trace_hand_source.py`, run once on the founder's picture:

1. **Around.** A soft reading by colour says which of the five colours are near each pixel.
2. **Read.** Each pixel is split between two of the colours near it, by its brightness alone. Where two pairs fit the brightness, the pixel's own colour chooses.
3. **Enlarge.** The shares are enlarged four times and the softening of one pixel is undone (eight Richardson-Lucy rounds for a blur half a pixel wide). They are then enlarged to eight times, and each enlarged pixel takes its largest share. Ten patches smaller than one pixel of the picture went to the colour around them.
4. **Parts.** The three coins are found as circles through the parts of their edges that show. Lines on a coin's face, and within 7 pixels outside it, become a layer of their own.
5. **Trace.** Potrace follows each layer. Coordinates are pixels of the founder's picture, so the curves can be laid over it at any time.

One rule in step 2 is there for a single place. Half white and half cuff is as bright as a line, and where the cuff's top edge leaves the picture at a slant there is no plain white nearby to tell the two apart. The first trace drew a green dash there that the picture does not have. On the cuff, away from hand and coin, a pixel as grey as white and cuff may now hold white. It is not allowed near the hand or the coins, because green and magenta also mix to grey.

## What is in the file

Five layers, in painting order:

| Layer | What it is | Outlines | Curve segments |
|---|---|---|---|
| `cuff` | The sleeve | 27 | 2,681 |
| `hand` | The skin, in the shapes the lines leave open | 144 | 5,619 |
| `coin` | The faces of the three coins | 101 | 2,670 |
| `line` | Every outline and hatch stroke of the hand and the sleeve | 171 | 9,230 |
| `line-coin` | The edge, the dots and the figure of each coin | 103 | 2,843 |

That is 546 outlines and 23,043 segments. Counted as separate shapes of one pixel or more, the drawing has 159 line shapes, 17 of cuff, 91 of hand and 9 of coin.

- **Lines sit on top.** The three fills each run 0.75 px under the layers painted after them, and the lines are exactly as traced. No SVG reader shows a hairline of ground between a line and what it encloses.
- **The picture has one green for all lines.** Splitting off `line-coin` is the trace's doing, so the coins can take their own colour and light on their own. Hand and cuff lines stay one layer: the picture gives no boundary between them on the wrist, and any split would be invented.
- **The coins are circles.** Their faces fit circles of radius 86.7, 86.2 and 86.8 pixels, from 225, 192 and 273 degrees of visible edge. It is one coin drawn three times.

| Coin | Centre | Radius |
|---|---|---|
| Back (top) | 416.0, 360.3 | 86.7 |
| Middle | 424.3, 474.5 | 86.2 |
| Front (bottom) | 474.6, 595.2 | 86.8 |

## Files

All in [`design/brand/`](../../design/brand/README.md), written by `build_brand.py` from `src/hand-coins.paths.json`. Like the logo files they hold filled paths and nothing else.

| File | What it is |
|---|---|
| `hand-coins.svg` | As made: the five colours of the founder's picture |
| `hand-coins-on-dark.svg` | The colouring chosen for Xyn.OS, for a dark ground |
| `hand-coins-white.svg` | Lines only, in white |
| `hand-coins-guide.svg` | The three coin edges as thin rings with their centres marked. A guide for placing the coins, not a picture |
| `src/hand-coins.paths.json` | The five traced layers and the three circles. Input to the build |

## The colouring for Xyn.OS

His picture is neon on white. The interface is slate, silver, bronze and gold on near black. This colouring dresses the same drawing in the interface's own colours, so the boot screen and the desktop belong together:

| Layer | Token | Colour |
|---|---|---|
| Ground | `color.bg.well` | `#12181D` |
| `cuff` | `color.bg.raised` | `#303B45` |
| `hand` | `color.bg.chassis` | `#454F59` |
| `coin` | `color.step.softB` | `#A6713A`, the bronze of a soft step |
| `line` | `color.step.onA` | `#DDE6EB`, the silver of a lit step |
| `line-coin` | `color.step.onB` | `#F5BC5A`, the gold of a lit step |

Measured contrast: lines on the hand 6.6 to 1, on the cuff 9.0 and on the ground 14.1. The gold lines on a bronze coin are 2.4 to 1, which reads as engraving on metal and is less than the 3 to 1 the interface asks of a control's outline. If the coins should stand out more, the bronze goes darker or the gold lighter.

**Chosen by the founder on 2026-11-29**, from three options: this one, his own neon colours on black, or colours he would name. His own colours are kept as `hand-coins.svg`.

## What it is for

- **3D.** Built, as a first draft: [10](10-hand-relief.md). Each layer is a part: the hand and cuff are low relief, the lines are raised on them, and each coin is a disc that leans on the one beneath it and catches light. The coins cannot lift or turn yet (see point 2 under [still open](#still-open)).
- **Boot screen.** A first preview exists: [11](11-boot-sequence.md). The lines are printed first, the fills come up, the picture stands up as metal, the hand swings from side to side as a hand shows what it holds, and it resolves into the logo, whose amber dot lights last. It is not wired into the OS.

## Rebuild

```sh
python3 design/tools/build_brand.py          # writes the SVG files
python3 design/tools/build_brand.py --check  # fails if a committed file is stale
node design/preview/shot.js hand             # redraws the sheet above
```

Retracing and checking need the founder's picture and the Python packages named at the top of each script:

```sh
python3 design/tools/trace_hand_source.py /path/to/hand_coins.png --report
python3 design/tools/check_hand_trace.py /path/to/hand_coins.png
```

## Evidence

`check_hand_trace.py` draws the built file back with CairoSVG and compares it with the founder's picture. On the committed files all 10 checks pass:

| Question | Result |
|---|---|
| Do the curves say what the sharp drawing said? | 0.147% of enlarged pixels changed colour. None of the 276 shapes is lost and none is made up |
| Is it his picture, in brightness? | Mean difference 0.67 of 255. 20 of 529,737 pixels differ by more than 20, in patches of 4 pixels at most. None differs by more than 40; the furthest is 39. A lost magenta dash on green would differ by 57 |
| Is it his picture, in colour? | With the file's colour softened as the picture's is, 98.75% of pixels are nearest the same flat colour. All three channels together are 3.96 from the picture; for scale, the picture is 3.29 from itself halved and enlarged again |
| Is every shape the colour the picture shows there? | Yes for all 276. The weakest is a magenta dash of 1.1 px, 0.14 of the way from the green around it to its own colour; the limit is 0.1 and a shape that is not in the picture scores about 0 |
| Are the three picture files the same drawing? | Yes, path for path |

**The check can fail.** Copies of the files were damaged in eleven ways and checked. Each one failed, and the undamaged files passed:

- a magenta dash painted over, once a middling one and once one of the smallest in the drawing
- a green dash taken out (twice), and a coin dot taken out
- a made-up dot added on the white ground
- the lines moved one pixel, and moved a third of a pixel
- two layers swapped in painting order
- a dash taken out of the on-dark file only
- the first trace's own fault, the grey cuff edge drawn as a green dash, checked against the reading that produced it

**What the check missed at first.** Three faults got past an earlier version of the tool or of the check, and each changed one of them:

1. The colour-based trace dropped one-pixel dashes on the wrist while its check passed. The tool now reads brightness, and the check compares brightness pixel by pixel.
2. With curves fitted at four times the picture's size, one stretch of the cuff's top edge sat a quarter pixel high and the worst pixel was 51 off. The check failed. Curves are now fitted at eight times.
3. The green dash on the cuff's top edge was as bright as the picture there, so no brightness test could see it. It was found by eye on the sheet. The check now tests the colour of every shape, and that test alone catches it.

Other evidence:

- `python3 design/tools/build_brand.py --check` passes with the four hand files included.
- Second renderer: the three picture files were drawn at four times their size in Chromium and in CairoSVG. Brought down to the picture's size the two differ by 0.10 to 0.16 of 255 on average and by 21 at the worst pixel; at four times, at most 0.001% of pixels differ by more than a quarter of full brightness.
- Blender 5.3 (the `bpy` module) imports `hand-coins.svg` in 1.4 s as five curve objects named after the layers, with 546 closed splines, 23,390 points and each layer's colour as its material.
- `design/preview/hand.png` is rendered with headless Chromium from the committed files.
- **Not** tested: Qt's SVG renderer in a Plasma session, Inkscape, or print. The chosen colours have not been seen on a real boot screen. Nothing here is wired into the OS.
- The check leaves out the picture's last column and last row (1,463 pixels), because the tool does not read them.

## Still open

1. **Its licence here.** The founder says the picture is his team's own work. Whether it carries this repository's licence or is reserved as the project's mark is undecided, like the logo's ([07](07-brand.md#still-open)).
2. **What the picture does not show.** The parts of the two back coins that the coin in front hides, the sleeve past the right edge and the fingertips past the bottom. A 3D scene that lifts a coin or pulls the camera back has to draw those new, and that is new artwork for him to approve. The relief in [10](10-hand-relief.md) shows only what the picture shows.
3. **Small sizes.** Under about 160 px tall the hatching closes up. A simplified drawing for small sizes has not been made and may not be needed.
