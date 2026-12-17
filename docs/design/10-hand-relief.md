# 10 — The hand and coins in 3D

**Status:** first draft (2026-11-29). The founder chose this as the next piece to build the same day. His drawing now stands up as a relief in Blender, in the colouring he chose, and there are two pictures of it: the whole drawing and a close-up of the coins. How it looks (the camera, the lights, the finishes, how deep the relief is) is proposed and is his to accept or change. Nothing in it moves. The boot sequence made from it, in which the camera and the lights move, is [11](11-boot-sequence.md).

![The relief, whole](../../design/preview/hand_relief_still.jpg)

![The coins, close](../../design/preview/hand_relief_close.jpg)

## What was asked

The founder wants a boot screen in 3D built on his hand-and-coins drawing ("go 3d that would be sick"). Of the drawing he said: "the original has some detail we dont want to lose."

So the 3D build draws nothing. [09](09-hand-and-coins.md) traced his picture into five layers of filled shapes. Here every one of those shapes keeps its outline and is given the one thing it did not have, a height. Seen from straight above the relief is his drawing again, and that is checked by laying the two over each other ([evidence](#evidence)).

## How it is built

`design/blender/hand_relief.py` reads `design/brand/src/hand-coins.paths.json`, the same file the SVG pictures are built from. It needs nothing but Blender's own Python.

1. **Outlines.** Each curve is cut into straight pieces that stay within 0.02 px of it.
2. **Triangles.** Each layer is filled with triangles. The script stops if a layer's triangles do not cover the area its outlines enclose, to within half a square pixel.
3. **Heights.** A layer's triangles are lifted to its height, and a wall goes down from every edge of its outline.

Heights are in pixels of the picture. The picture is 664 wide and its lines stand 8 above the ground, so away from the coins the relief is as shallow as the face of a coin.

| Part | Height above the ground |
|---|---|
| Ground | 0 |
| Cuff | 5 |
| Hand | 6 |
| Every outline and hatch stroke | 8, a ridge 2 above the hand |
| Back coin, its face | 18. The coin is 10 thick and lies flat on the lines of the hand |
| Middle coin, its face | 18.0 at its low side, 37.8 where it lies on the back coin |
| Front coin, its face | 18.0 at its low side, 38.9 where it lies on the middle coin |
| The rim, dots and figure of a coin | 1.6 above that coin's face |

## Where one coin ends and the next begins

The trace holds the three coins as one layer of bronze and one of gold. The picture has nothing between a coin and the coin it lies on except the upper coin's rim line, and all the lines are one colour. To lift each coin on its own, the script has to say which coin every piece of gold and bronze belongs to. It reads that from the drawing:

- **On the hand or the ground** a coin ends where the trace cut it, 7 px outside its face circle.
- **On another coin** it ends at the outer edge of its own rim line, as drawn. The script looks out from the coin's centre in 1,440 directions, a quarter of a degree apart, and in each takes the outer end of the outermost gold that begins within a rim's width of the face circle.
- **Where the rim is broken**, the edge runs straight on from one end of the break to the other.
- **Where a line of the coin beneath runs into the rim**, the two are one gold shape and no edge is drawn. The edge is carried across at the middle value of the 41 nearest directions that do have one, which is about ten degrees of the rim.

The middle coin lies on the back coin over 418 of the 1,440 directions. Its edge follows the drawn rim at 334 of them and is carried across at 84. The front coin lies on the middle coin over 364, follows the drawn rim at 321 and is carried across at 43.

The script stops if any gold or bronze ends up on none of the three coins, or if a coin shows less than half of its rim where it is said to lie on another.

## Coins that lean

In the drawing the coins overlap, so in 3D each has to be above the one it covers. The first build lifted each coin flat, a whole coin higher than the last. The front coin then stood on a tall wall and read as a thick puck.

So each coin leans. It rests on the lines of the hand on the side away from the coins beneath it, and tilts just far enough for its underside to clear the raised lines of the coin it lies on by half a pixel. A lean changes heights and nothing else: seen from above no outline moves.

The drawing does not show what is under a raised coin. A coin's wall is its own metal for the coin's thickness and matt black from there down to the hand, so the space under it reads as shadow. Filled with the coin's metal, it read as a thick gold wall.

## The three views

| `--view` | What it shows | Default size |
|---|---|---|
| `still` | The whole drawing as cast metal on a black ground, seen from in front and above | 1920 × 1080 |
| `close` | The same scene with the camera down among the three coins | 1920 × 1080 |
| `flat` | From straight above with no light, every part in its flat colour. This is the drawing again, and it exists for the check | 2656 × 3200, four times the drawing |

**Finishes.** Every part is metal in its token colour, so the slate goes to gunmetal and the lines are the most polished thing in the picture.

| Part | Token | Finish |
|---|---|---|
| Ground | `color.bg.well` | Matt, and it reflects nothing, so it stays as black as its token |
| Cuff | `color.bg.raised` | Metal, roughness 0.5 |
| Hand | `color.bg.chassis` | Metal, roughness 0.45 |
| Lines | `color.step.onA` | Metal, roughness 0.25 |
| Coins | `color.step.softB` | Metal, roughness 0.5 |
| Lines on the coins | `color.step.onB` | Metal, roughness 0.2 |

Every edge is rounded by 0.7 px in the shading only (Blender's Bevel node). A ridge catches a line of light along its edge, and its outline stays exactly as traced.

**Lights.** Five square panels of light. Their numbers are the `LIGHTS` table in the script.

| Light | Where it is | What it does |
|---|---|---|
| Sky | Behind the picture and above, twice as wide as the picture | Every flat top mirrors it, so no line goes dark |
| Card | Behind and to the right, higher, smaller and brighter | A slope of light across the palm |
| Rake | Low on the left | A glint down one side of every ridge |
| Cool | Low on the right, in the interface's blue (`color.state.info`) | Colours the edges that are turned away from the rake |
| Warm | Low in front, in the accent amber (`color.accent.base`), pointed at the coins | Lights the walls of the coins |

The blue light is kept low and to one side because blue light on gold turns green.

The boot sequence ([11](11-boot-sequence.md)) uses these finishes and these lights as they are. For the swing of the hand it turns all five of them with the camera about the wrist, which is the picture of the hand turning under lights that stand still, and twice in a loop it makes the amber one up to 35% stronger.

**Cameras.** Both have a shallow depth of field, the way a lens close to a small object does. The still is sharp at the middle coin, and the cuff and the fingertips go soft. The close-up is sharp between the middle coin and the front coin.

## Run it

```sh
blender --background --python design/blender/hand_relief.py -- --view still --jpeg --out design/preview
blender --background --python design/blender/hand_relief.py -- --view close --jpeg --out design/preview
python3 design/tools/check_hand_relief.py
```

Options after the `--`: `--view still|close|flat`, `--width N`, `--jpeg` (a JPEG at quality 92 instead of a PNG), and the ones every script here takes: `--samples N` (128 unless given), `--cpu`, `--out DIR`.

On the RTX 5070, leave out `--cpu`. The script prints the device it used, and `device CPU` means the card was not found ([05](05-asset-pipeline.md#where-it-runs)). It has not been run on that card.

## Evidence

`python3 design/tools/check_hand_relief.py` renders the `flat` view at 16 samples a pixel and lays it over CairoSVG's drawing of `design/brand/hand-coins-on-dark.svg` at the same size, 2656 × 3200, which is four times the drawing. All six checks pass. On four CPU cores the whole check takes 26 seconds.

| Question | Result |
|---|---|
| Did the script build the relief? | Yes. The 129,660 triangles of the five layers cover the area the outlines enclose, to within 0.01 square pixels a layer. No gold or bronze is on none of the coins. Each upper coin shows its rim across most of the coin it lies on |
| Is the render the drawing's shape? | Yes, exactly four times its size |
| Does every part show its own colour? | 7,683,987 of the 8,499,200 pixels lie three or more inside one of the drawing's six flat colours. Every one of them is exactly that colour in the render |
| Do the edges fall in the same places? | The furthest pixel is 50 of 255 from the drawing; the limit is 64. The worst patch of 2 × 2 pixels is 10 off in all four; the limit is 16. A pixel here is a quarter of a pixel of the founder's picture |
| Is it close overall? | Mean difference 0.094 of 255; the limit is 0.15 |

No pixel well inside a shape differs at all, so every difference is at an edge, where each program works out for itself how much of a pixel a shape covers. With 64 samples a pixel instead of 16 the furthest pixel is 34 off, the worst patch 6 and the mean 0.055, so part of what is left at 16 is the grain of so few samples.

**The check can fail.** Each fault below was put into a copy of the files, one at a time, and the check was run on the copy. A copy with nothing changed passes.

| Fault | What failed |
|---|---|
| The lines sunk below the hand (5.5 against 6) | Colour, far pixel, patch and mean. The hand hides the 0.75 px of each line that it runs under: 149,348 pixels are past the limit |
| The lines on the coins sunk below the coins' faces | Colour, far pixel, patch and mean: 54,224 pixels past the limit |
| The camera moved a quarter of a pixel of the drawing | Far pixel (206), patch and mean (1.122) |
| The camera moved a sixteenth of a pixel | Far pixel (102), patch and mean (0.289) |
| The view made a thousandth wider, so the drawing comes out that much smaller | Far pixel, patch and mean |
| Curves followed to half a pixel instead of a fiftieth | Far pixel, patch and mean. The script's own area test passes this, because it compares the triangles with the same loose outlines |
| One triangle in 500 left out | The script stops: the cuff's triangles cover 49,882.38 square pixels and the drawing 49,952.74 |
| A coin dot of 36 square pixels taken out of the traced file but not out of the picture file | Colour, far pixel and patch |
| One of the smallest gold specks on a coin, 2.4 square pixels, taken out the same way | Far pixel and patch: 32 pixels past the limit |
| The cuff given the hand's colour | Colour (all 647,753 cuff pixels), patch and mean |
| The coins stacked in the opposite order | The script stops: the middle coin shows its rim at only 82 of the 366 directions where it would lie on another coin |

**What the comparison cannot see.** Two of the planted faults change nothing in the view from above, and the comparison passed both with the same figures as the true relief:

- **The coins stacked in the opposite order.** Every shape is still in its place and in its colour. What gave it away was the script's own report: in the wrong order a coin's rim is drawn at 82 of 366 and 138 of 416 of the directions where it is said to lie on another, against 334 of 418 and 321 of 364 in the right order. The script now stops when a coin shows less than half of that rim, which is the last row of the table.
- **The cuff raised above the hand** (6.5 against 6). The cuff and the hand share no area in the trace. Wherever they meet, a line lies over the join, so nothing changes from above. This one still passes.

So the comparison answers one question: seen from above, is it the drawing? It says nothing about a height that does not change that view: how thick a coin is, how far it leans, or which coin a carried edge gave a few pixels of rim to. For those the evidence is the two pictures at the top, looked at, and the enlarged pictures described next.

It also compares the relief with a file built from the same traced paths. Whether those paths are the founder's picture is the question `check_hand_trace.py` answers ([09](09-hand-and-coins.md#evidence)).

**Found while building it.** Three faults in the relief were seen by eye before any check knew of them, and a fourth was in the comparison itself. The first three showed in enlargements of the view from above in which each coin's shapes are tinted a different colour. Those enlargements were looked at again, after the fixes, at the break and the bay in the middle coin's rim and at all four places where two rims cross. They are not in the repository.

1. **Notches in two rims.** The first rule for a coin's edge took the gold nearest the face circle. Where a slit or a row of dots splits a rim, that is the rim's inner half, and the outer half stayed down at the height of the hand's lines, at the bottom of the front coin and the left of the middle coin. On the hand and the ground a coin now ends at the trace's own cut, and on another coin at the outer end of the outermost rim gold. The script's test for gold on none of the coins came from this.
2. **The front coin's rim cut short.** Where it lies on the middle coin that rim is drawn 8.4 to 12.8 px outside the face circle, and the edge had been held to 7. On another coin the edge is no longer held.
3. **A bay filled in and a break bridged with a tab.** The middle coin's rim has a bay, where its edge comes in to 0.8 px, and a break 7 px long. An earlier rule cut straight across the bay and laid a tab of the upper coin over the break. The drawn edge is now always followed inwards, and a break is crossed in a straight line.
4. **Hairlines in the comparison itself.** The first comparison had 1,710 pixels more than 48 off, in lines one pixel wide along the edges. Blender mixes the colours that share a pixel as light, and a 2D program mixes them as the numbers stored in the file. The `flat` view now takes its colours as stored numbers and writes them out untouched.

Other evidence:

- Render times on a four-core cloud CPU, at 1920 × 1080 and 128 samples: the still 192 s, the close-up 366 s.
- The two JPEG files in `design/preview/` are the script's own output for `--view still --jpeg` and `--view close --jpeg`, with `--cpu`.
- The script and the check ran on Blender 5.3 as the `bpy` Python module (`python design/blender/hand_relief.py -- …`). The `blender --background` command line was **not** run here, and neither was the branch of the check that calls it.
- **Not** tested: the RTX 5070, OptiX or CUDA, the Blender application. Nothing is wired into the OS.

## What is approximate

- **Carried edges.** At 84 directions on the middle coin and 43 on the front coin the drawing gives no edge, and the script supplies one as described above. That is seven stretches of rim: three on the middle coin (7.3, 7.3 and 19.5 px long) and four on the front coin (1.6, 4.5, 4.5 and 7.0 px). The longest is at the right-hand end of the middle coin's edge on the back coin, where the two rims cross and are one gold shape.
- **Spurs.** The drawn edge is followed until it stands 2.5 px outside the steady edge. Where a line of the lower coin joins a rim, up to 2.5 px of that line's end can be lifted with the upper coin.
- **Rounded edges are shading.** The 0.7 px rounding is not in the model. Seen exactly edge-on, a ridge has a square corner.
- **Under the coins.** The lean, the thickness of a coin and the black under it come from this script, not from the drawing. They are the least that makes three overlapping discs stand in 3D.
- **Focus.** In the still the cuff's hatching is soft because the lens is focused on the coins. It is all there in the model, and sharp in the `flat` view.

## Still open

1. **The look is the founder's to accept.** The camera, the lights, the finishes and how deep the relief stands are a first proposal. Each is a few numbers at the top of the script.
2. **A coin that lifts or turns.** The relief shows only what the drawing shows. A coin that lifts off the hand or flips uncovers what the drawing hides (the hand under the coins and the covered parts of the two back coins) and shows a back that was never drawn. Those are new artwork for him to approve ([09](09-hand-and-coins.md#still-open), point 2). The same goes for pulling the camera back past the edges of his picture.
3. **Its use on the boot screen.** [11](11-boot-sequence.md) is a preview of the animation. The relief stands up and its hand swings from the wrist. Both are made by moving the camera and the lights, and no part of the relief moves against another. Nothing is wired into the OS. How the sequence would be played at boot (Plymouth, the login screen, the Plasma splash) is planned there and needs the VM.
4. **The logo in 3D.** Not built. Blender imports the logo's SVG files directly ([07](07-brand.md)).
