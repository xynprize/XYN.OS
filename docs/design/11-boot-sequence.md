# 11 — The boot sequence

**Status:** second draft (2026-11-30). A preview of the boot screen, not a boot screen yet. The founder chose "3D hand and coins" on 2026-11-29: the drawing in 3D, a still to look at, then the boot animated. The still is [10](10-hand-relief.md). This is the animation: his drawing prints in like a terminal, stands up as metal, swings its hand from side to side as a hand shows what it holds, lies down again, and is printed over by the Xyn.OS logo. The swing is the one change he asked for after the first clip, and it is what is new in this draft. It exists as frames, a storyboard and a preview clip. How it looks and how long each part lasts are proposed, and are his to accept or change. Since 2026-12-01 the final clip is wired into the OS as the boot splash, Plasma's splash and the login screen ([13](13-os-look.md)), pending the VM test. On the RTX 5070 the 147 frames were rendered once as a trial, on 2026-11-30 ([evidence](#evidence)). The preview's clip and storyboard are from frames rendered on a cloud CPU.

![The sequence in eight frames](../../design/preview/boot_storyboard.jpg)

## What was asked

The founder wants a boot or loading screen of his own, "unique… like nix or kali or parrot", in 3D ("go 3d that would be sick"), built on his hand-and-coins drawing and ending on the Xyn.OS logo. He also said: "consider matrix/ TUI style effects". Of the drawing: "the original has some detail we dont want to lose."

After the first clip (2026-11-30) he asked for one change: "perhaps the only thing id change or adjust is having the hand swing more naturally and wider/ side to side, to give it a more human feel almost as if the hand is showcasing or showing off the coins". On a screenshot of the clip he drew two arrows that start at the bottom middle of the frame and sweep out and up, one to the left and one to the right.

How this draft answers each:

- **His drawing is the only picture in it.** The 3D part is the relief of [10](10-hand-relief.md), in which every traced shape keeps its outline. The hand swings as one piece. No part of the relief moves against another, and no coin lifts or turns, because that would need artwork his drawing does not have ([10](10-hand-relief.md#still-open), point 2).
- **The hand swings from the wrist.** In the first clip the hand lay still and the camera drifted 4° to each side. Now the hand turns about its wrist, 22° to the viewer's left and 22° to the right, and it moves between those places the way a hand does ([the loop](#how-the-3d-frames-are-made)).
- **The terminal effect is made of the product's own parts.** What falls down the screen is not text. It is the step buttons of the channel rack, silver and gold by turns of four as they are in the rack, and they print his drawing cell by cell.
- **It ends on the logo**, and the logo's amber dot is the last thing to light.

## The sequence

24 frames a second. The lengths are in `design/boot/sequence.json`.

| Phase | Frames | Seconds | What happens | Made by |
|---|---|---|---|---|
| Print | 72 | 3.0 | The frame opens on the bare ground. Steps fall in 80 columns. Where the head of a column passes, that cell of the drawing is printed: its lines first, then the hand, the cuff and the coins fill in | `build_boot.py`, flat |
| Rise | 48 | 2.0 | The lights come up, the flat colours turn to metal and the camera comes down from straight above to the view the hand rests in | `boot_sequence.py`, 3D |
| Loop | 96 | 4.0 | The hand swings from the wrist: its fingers go to the viewer's left, across to the right, and back to rest. It repeats for as long as the boot takes. The preview plays it twice | `boot_sequence.py`, 3D |
| Settle | 49 | 2.0 | The rise played backwards: it lies down flat again | the rise's frames |
| Resolve | 66 | 2.75 | The steps fall once more and print the Xyn.OS logo over the drawing. The dot lights last | `build_boot.py`, flat |

With the loop played twice that is 427 frames, 17.8 seconds.

**The row of steps.** Sixteen steps along the bottom of the frame are the progress of the boot. They are the rack's own step sprites, four slate and four bronze by turns. They fill from the left, the next one to come is shown soft, and the sixteenth lights in the frame the logo's dot begins to light. In the preview the first fifteen are spread evenly over the time before that. On a real boot they would follow the boot.

**Where things sit.** Positions are shares of a 16:9 frame, in the same file:

| Thing | Where |
|---|---|
| The drawing, flat | 80% of the frame's height, its top 5% down, centred |
| The logo | 45% of the frame's width, its middle at half the width and 45% of the height, which is the middle of the drawing |
| The row of steps | 30% of the frame's width, its middle at half the width and 92.5% of the height |

## How the 3D frames are made

`design/blender/boot_sequence.py` builds the relief with `hand_relief.py`'s own functions and uses its lights and its metals. Three things change from frame to frame: where the camera is, where the lights are and how strong, and how far each part has turned from its flat colour into metal. The swing of the hand is made of the first two.

**The first frame is the drawing.** The camera starts straight above, 988 units away behind a 2000 mm lens. From that far the raised parts are hardly drawn larger than the ground: no point of the relief is shown more than a tenth of a pixel of the drawing from its place (the most is 0.08, on the front coin). Every part carries two materials mixed by one number, its flat token colour and its metal. At 0 the frame is the drawing in flat colours, placed where the file above says. That is checked ([evidence](#evidence)).

**The rise** is timed in shares of its 48 frames:

| What | From | To |
|---|---|---|
| The lights come up | 0 | 0.4 |
| The parts turn from flat colour to metal | 0.1 | 0.85 |
| The camera comes down | 0.15 | 1 |

The flat colour is let go slowly on purpose. Seen from high up, a metal face mirrors the dark above it. In a first version the coins went almost black halfway down, because their flat colour had already gone.

On the way down the lens shortens from 2000 mm to 70 mm and the camera closes in from 988 units to 21, so the picture gains depth as it tilts. The frame is narrowed by as much as the tilt shortens the drawing, so the drawing fills the same share of the frame all the way and never leaves it.

**At rest** the camera is the still's: 6° round to the left, 38° up, a 70 mm lens at f/0.45, sharp on the middle coin. It looks at a point 75 px of the picture lower than the still does and 35 px further to the right. So the hand sits higher in the frame and a little left of its middle: in the preview's frame of 1280 × 720 it is 61 px from the top, 57 px above the row of steps, 200 px from the left side and 255 px from the right. That is where the swing needs it ([room for the swing](#room-for-the-swing), below).

**The loop** is the swing of the hand. In the first clip the hand lay still while the camera drifted 4° to each side and the lights swept over it. The founder asked for the hand to "swing more naturally and wider/ side to side", "as if the hand is showcasing or showing off the coins".

| What | How |
|---|---|
| The pivot | The wrist, where the hand goes into the cuff: the point (432, 240) of the drawing |
| How far | Its fingers go 22° to the viewer's left, then across to 22° on the right, then back to rest |
| When | Furthest left 1.1 seconds into the loop, furthest right at 2.7, at rest again at 4 |
| How it moves between those places | It leaves a place gently, is fastest half way and arrives gently. This is the curve with the least change of acceleration, which is the one a hand follows from one place to another. Crossing from left to right it reaches 52° a second |
| The amber light on the coins | Up to 35% stronger at the widest |

These are the `swing` numbers in `design/boot/sequence.json`: `wrist`, and `at`, which lists places in the loop as shares of it with the degrees there, below zero to the left. The script refuses a list that does not start and end at rest.

**Nothing in the relief moves for it.** The renderer prepares the relief once and keeps it from frame to frame, and the rule of this sequence is that no part of the relief moves against another. So the swing is made the way every other frame is: the camera and all five lights turn together about the upright line through the wrist, the other way. The ground is the same all round and the sky is one colour, so that is the picture of the hand turning under lights that stand still. The two were rendered side by side ([evidence](#evidence)).

### Room for the swing

Turned 22° to the left the hand points straight down the frame, and it is at its tallest there. The place of rest is set so that it then stays about as far from the top of the frame as from the row of steps: 38 px of 720 from the top and 40 px above the row. Over the whole loop it never comes nearer than 31 px to the top (`loop_061`) or 37 px to the row (`loop_016`). The fingers are the long end of the hand, so it reaches further to the right than to the left, and it rests left of the middle for that: turned furthest left it stays 111 px of 1280 from the left side, and turned furthest right 81 px from the right side. These are measured on the preview's frames. The check asks about the frame's edge and the row of steps in every run ([evidence](#evidence)).

The first clip with the swing did not have this room. The hand rested where the first draft had it, lower and right of the middle. Turned to the left its fingertips ran under the row of steps, by up to 11 px in 30 of the loop's 96 frames, and to the right the frame's side stopped it at 17°. The founder was sent that clip with the fault named. The place of rest was moved for it, and with the room that made the swing became 22° to both sides.

**How wide it can go.** Test stills at 640 × 360 give the limits with this place of rest. At 26° each way the hand stays 28 px of 720 from the top and 58 px of 1280 from the right side. At 30° it is 24 px from the top and 38 px from the right side. Two other pivots were tried on stills in the first framing: one at the far end of the cuff swings the hand like a pendulum and took it out of the frame at 18°, and one in the palm stayed in the frame at 25° both ways but reads as a plate turning and not as a hand. Whether 22° is wide enough is the founder's call.

The swing starts from rest and comes back to rest. So the loop joins the rise before it, itself, and the rise played backwards after it, without a jolt. The frame after the rise's last and the frame after the loop's last are both the loop's first frame again, pixel for pixel, and that is checked. That holds for frames rendered on a processor. The card repeats no frame to the pixel, so of its frames the check asks only that a joint differ from the loop's first frame by no more than the card's own noise ([evidence](#evidence)).

**Grain.** The renderer's grain changes with a number called the seed, which goes up by one each frame, as film grain does. Until the camera moves (the first eight frames of the rise) the seed is held, each pixel gets at least 64 samples, and the noise filter is left off. The filter would soften the finest hatching, and a flat frame has no noise to clean.

**The same frame from any run.** A frame should come out the same whichever frames a run renders. Otherwise a run that is carried on, or one that renders the loop alone, does not fit the rest. Twice it did not, and one rule now answers both: every run begins with the `lines` frame, as a whole run does. A run that would begin with another frame renders the lines once first and throws that picture away.

- *The first frame's samples.* With fewer than 64 samples a pixel, a lit frame came out with other grain along its edges in a run that began with it than in a run that began with a flat frame, which always gets 64. At 480 × 270 and 12 samples that was 62,471 of the frame's 129,600 pixels, by 1.7 of 255 on average and by up to 131.
- *Hiding the hand.* The `lines` frame hides the fills of the hand, the cuff and the coin faces, and the frames after it show them again. In a run whose first render showed the fills and which came to the `lines` frame later, a frame rendered after it differed from the same frame rendered before it: at 1280 × 720 and 32 samples in 61 of the 921,600 pixels, by 1 of 255. The full-size run of this draft was such a run, and that is how its two joints came to differ ([evidence](#evidence)). In a run that begins with the lines the frame is the same before and after, pixel for pixel, and it is the frame of a run that never hid the fills.

Why the renderer does either is not known here. Only what was measured is given.

Frames written: `lines` (the first frame with only the lines of the drawing, for the print), `rise_000` to `rise_047`, `loop_000` to `loop_095`, and the two joints `rise_048` and `loop_096`. The joints are never shown. They are the frames the check compares with `loop_000`.

## How the flat phases are made

`design/tools/build_boot.py` needs no Blender. It draws nothing by hand:

- **The drawing** in the print and the resolve is the first 3D frame itself (`rise_000`), and `lines` for the part of the print before the fills come in. So where a flat phase meets a 3D one the picture does not change by a single pixel.
- **The logo** is `design/brand/xyn-os-on-dark.svg`, drawn by CairoSVG where the file says, with and without its dot.
- **The steps in the row** are `design/assets/skin/steps@3x.png`, the sprites the rack uses.
- **The falling steps** are flat shapes in the six `color.step` tokens. The frame is a grid of 80 by 29 cells. Each cell holds one step at the rack's proportions: 14 wide in a pitch of 18, 24 high in a pitch of 28, corners of 4. Columns take the silver and the gold colouring by turns of four.

Each column starts a little late and falls at its own speed. Which column gets which is fixed by a small formula in the script, so every build makes the same frames.

| | Print | Resolve |
|---|---|---|
| A column starts | 1 to 15 frames in | 1 to 9 frames in |
| It falls | 1.0 to 1.6 rows a frame | 1.2 to 1.8 rows a frame |
| The last cell is printed by frame | 43 | 33 |
| Then | the fills come in over frames 44 to 62 | the dot lights over frames 44 to 52 |

A cell is printed whole, in the frame the head of its column reaches it. The step that printed it stays lit for one frame, is soft until the third, dark until the sixth, and has faded by the tenth. Nothing falls in a phase's first frame, so the print opens on the bare ground and the resolve on the drawing lying flat.

## Run it

```
blender --background --python-exit-code 1 --python design/blender/boot_sequence.py -- --out build/design/boot --width 1280 --samples 32
python3 design/tools/build_boot.py build/design/boot
python3 design/tools/check_boot.py
```

`boot_sequence.py` takes `--frames` (any of `lines`, `rise`, `loop`, `joints`, or runs such as `rise:12` and `loop:0-23`, separated by commas), `--width N` (a multiple of 16; the frame is 16:9) and `--skip-existing`, which carries on a run that was cut short. Like every script here it takes `--samples N`, `--cpu` and `--out DIR`.

It writes `frames.json` beside the frames. That file lists the frames that belong together, with the seconds each took, the size, the samples, the device, the version of Blender, and a short code for each file a frame is made from: the spec, the traced drawing, the tokens, the script and the two it imports. Line endings do not count in a code. If any of those has changed since the frames in a folder were made, `--skip-existing` stops instead of carrying on, and a run without it starts the list again. `build_boot.py` uses only the frames on the list, so a picture an earlier run left behind is refused and not shown. It also builds only from frames whose codes are those of the files it finds. If the spec, the drawing, the tokens or a script has changed since the frames were rendered, or `frames.json` is of the earlier kind that holds no codes, it stops before it writes anything and names the file. Render the frames again then, or build them with the commit that rendered them.

`build_boot.py` writes `boot_preview.mp4` and `boot_storyboard.jpg` beside the frames, or to `--clip` and `--storyboard`. `--no-clip` makes the storyboard only, and `--turns N` sets how often the clip plays the loop. With `--turns 0` the clip has no loop and the storyboard leaves its three loop frames out. The clip needs `ffmpeg`. A frame with an odd number of rows, such as 720 × 405, gets one more row at the bottom of the clip in the ground's colour, because the clip's format cannot hold an odd number. A build that stops leaves the clip and the storyboard of an earlier build as they were. It looks at the two places, and for every 3D frame it needs, before it writes anything. It writes each of the two files in a folder it makes for it beside the file's place (named like `boot_preview.build-k3x9a2qf`) and puts both in their places at the end, both or neither: the file a place held waits in that folder until both are in place, and is moved back if one of them cannot be put there. The folders are new, and the build removes them at the end. So it writes over, moves and removes only what it made itself: any other file beside the two places is left as it is, whatever its name. Both tools need Pillow, numpy and CairoSVG.

On the RTX 5070, leave out `--cpu`. The script prints the device it used, and `device CPU` means the card was not found ([05](05-asset-pipeline.md#where-it-runs)). The scripts need Blender 5.3: under 5.0.1 `hand_relief.py` stops at a guard of its own, "edge numbering is not the one this script expects", before a frame is rendered. `--python-exit-code 1` makes Blender end with an error when a script stops at one; without it Blender exits 0 either way. In PowerShell put a list of frames in quotes (`--frames "loop:0,loop:27"`), because an unquoted one is split at its commas. `--out` can be any path: the scripts make it absolute before Blender sees it, because Blender on Windows puts a path without a drive letter on the system drive.

On Windows the builder and the check run with tools of their own, from `design/tools/windows-tools.txt`, and nothing is installed in Windows. Put `micromamba.exe` 2.10.0 in `build\tools\mamba` (its address and SHA-256 are at the top of that file), and in PowerShell, from the project's folder:

```
build\tools\mamba\micromamba.exe create -y --no-rc --no-shortcuts -r build\tools\mamba -p build\tools\env --file design\tools\windows-tools.txt
$env:PATH = "$PWD\build\tools\env;$PWD\build\tools\env\Library\bin;$PWD\build\tools\env\Scripts;$env:PATH"
build\tools\env\python.exe -s design\tools\build_boot.py build\design\boot
build\tools\env\python.exe -s design\tools\check_boot.py build\design\boot
```

micromamba refuses a package whose SHA-256 is not the one in the list. `--no-rc` keeps it from reading settings of the user's, and `--no-shortcuts` from adding to the Start menu. The `PATH` line holds for that window only; it lets CairoSVG find cairo and the builder find `ffmpeg`. `-s` keeps Python from loading packages from the user's own folder, where other versions of Pillow and numpy may be. On the founder's PC the window also had `TEMP` and `USERPROFILE` pointed at folders under `build\tools`, so that micromamba wrote nothing outside the project. Delete `build\tools` to remove it all.

The storyboard at the top of this page is committed. The clip is not: it is 6.7 MB, its bytes depend on the version of `ffmpeg` that encodes it, and the first two commands above rebuild it. The founder is sent the clip in the project thread.

## Evidence

`python3 design/tools/check_boot.py` renders the seven frames it needs at 960 × 540 and builds all 427 frames of the clip at that size. On four cores that takes 54 seconds. All seventeen checks pass. An eighteenth, whether the swing moves without a jolt, is asked only of a folder that holds the whole loop; it passes on the preview's frames.

| Question | Result |
|---|---|
| Did the script render the frames? | Yes. It builds the relief with `hand_relief.py`, which stops by itself if the relief is not the drawing |
| Were the frames rendered from the files that are here? | `frames.json` holds a short code for each of the six files a frame is made from (the spec, the traced drawing, the tokens and the three scripts), and each is the code of the file as it is now |
| Is the first frame of the rise the drawing? | CairoSVG draws `hand-coins-on-dark.svg` where `sequence.json` puts it. 454,796 of the frame's 518,400 pixels lie two or more inside one of the drawing's flat colours, and every one is within 2 of 255 of that colour in the frame (the renderer adds a grain of 1). After both pictures are given the same blur of 1.5 px, the furthest pixel is 7.6 off and the mean is 0.227; the limits are 12 and 0.3 |
| Does the rise end where the loop begins? | Yes: `rise_048` is `loop_000` pixel for pixel |
| Does the loop end where it begins? | Yes: `loop_096` is `loop_000` pixel for pixel |
| Does the hand swing as far as the spec says? | The coins are found by their colour. Where the spec turns the hand 22° to the left (`loop_027`) they lie 9.2% of the frame's width left of where they rest, which is 0.42% a degree. Where it turns the hand 22° to the right (`loop_065`) they lie 8.1% to the right, 0.37% a degree. The limits are 0.32% and 0.48% a degree, to the side the spec says |
| Does the hand stay in the frame? | Along the frame's edge, 2% of it on every side, the frame at rest is nowhere brighter than 36 of 255 (the limit is 48), and the frames at the two ends of the swing differ from it there by at most 6 (the limit is 12) |
| Does the hand stay clear of the row of steps? | Where the builder draws the row, and for 3% of the frame's height above it and beside it, the frame at rest is nowhere brighter than 18 of 255, and the frames at the two ends of the swing differ from it there by at most 4. The limits are the same two |
| Does the swing move without a jolt? | Asked of the preview's 96 loop frames at 1280 × 720. All the way round the loop, the coins' step from one frame to the next changes by at most 0.094% of the frame's width, at frame 35; the limit is 0.15%. The largest step is 0.89% |
| Do the flat phases meet the 3D frames? | Yes, pixel for pixel: the print opens on the bare ground and ends on `rise_000`, and the resolve opens on `rise_000` |
| Are the 3D frames played in order? | Yes. Each of the 289 is a neighbour of the one before, and they start and end on `rise_000` |
| Is the last frame the logo? | The check draws the logo itself where `sequence.json` puts it. Outside the row of steps the furthest pixel of the last frame is 0.5 of 255 off; the limit is 2 |
| Does the row of steps only ever fill? | Read from the frames: over all 427 the lit steps are always the first few, their number goes from 0 to 16 and never falls |
| Does the sixteenth step light as the dot does? | It lights at frame 405. The dot is 0% lit the frame before and 100% lit half a second later |
| Does the builder put the clip and the storyboard in place together, or neither? | The builder's own way of doing it is run on eight cases, on small files in a folder of the check's own. Where both files were written, both are in place and nothing of the build's is left beside them. Where one could not be put in its place, or the writing broke off, both places hold what they held before. In two of the cases files that are not the build's lie beside the two places: four under the names the builder once gave its own spare files (such as `boot_preview.kept.mp4`) and a folder named like the ones it works in, with a clip in it. They are as they were afterwards |
| Does the builder refuse frames that were not rendered from the files here? | The builder's own question is put to seven folders of the check's own, each with a `frames.json` and no pictures. Where `frames.json` says nothing of the files (as an earlier `boot_sequence.py` wrote it), holds no code for the spec, holds another code for the spec or for a script, or names a file by a path that leaves the design, the builder stops before anything else, names the file and writes nothing. Where it holds the codes of the files that are here, the builder goes on to the pictures |
| Does the storyboard show the swing as the spec gives it? | The storyboard's plan is made for five swings: the spec's, the same the other way round, to the left only, to the right only, and to neither side. Each time its frames come in the order the clip plays them, an end of the swing is shown for each side the hand turns to and for no other, and the words under it name that side |

**The joints of frames from a graphics card.** The two questions about the joints ask for the same pixels, and the check's own frames, rendered on the processor, give them. The founder's card does not. Measured at three sizes, two renders of one frame differ there in 0.005% to 0.008% of the pixels, and in none by more than 1 of 255 (on the founder's card, below). So where `frames.json` gives the device as `GPU`, which is what `boot_sequence.py` writes for a card, a joint may differ from the loop's first frame in at most 0.05% of the pixels, and in none by more than 1 of 255. That is six times the widest share measured. Any other word for the device, or none, is asked for exact joints.

The rule was tried on eleven copies of a folder rendered as the check renders its own (960 × 540 and 8 samples, on the processor, joints exact), each with the device given in `frames.json` and pixels of one joint changed by hand, at places picked at random. With `GPU`: the unchanged frames pass. 43 pixels changed by 1, which is the most the card did at that size, pass at either joint. 259 changed by 1 pass and 260 fail (the limit there is 259.2). 518 changed by 1 fail, 43 changed by 2 fail, and one pixel changed by 40 fails. With `CPU`, with another word (`OPTIX`) and with no device given, one pixel changed by 1 fails. Seven faults were then planted in the rule, one at a time, in copies of the check: the share of the pixels not asked, the size of a difference not asked, differences of 2 allowed, the limit one pixel wider, every folder taken for a card's, a card's frames asked to be exact, and any word but `CPU` taken for a card. The eleven cases reported each fault, by the cases it should change and no others, and nothing on the unchanged check. The cases are not part of the check: they were run by hand, for this change.

On frames from the card the rule has passed twice, on whole runs at 1280 × 720 and at 1920 × 1080 (on the founder's card, below).

**Does the check catch a real fault?** Faults were planted, one at a time, in a copy of the files (the Blender script, the builder and the spec), and the check was run on each copy. For a fault in the Blender script or the spec the check rendered its own frames. For a fault in the builder it was given frames from the unchanged script. There are two sets.

**The first draft's fifteen.** The check failed on all fifteen and passed on the unchanged copy. They were planted in the scripts as they were then, and have not been planted again in the scripts of this draft.

| Fault planted | The check that failed | What it reported |
|---|---|---|
| **In the Blender script** | | |
| The top camera aimed a quarter of a pixel to one side | The first frame is the drawing where the spec puts it | Furthest pixel 18.6, mean 0.457 |
| The top camera's lens 100 mm, not 2000 mm | The same | Furthest pixel 27.9, mean 0.630 |
| The drawing half a percent too large | The same, and the flat colours | Furthest pixel 62.6, mean 1.369. Ten pixels inside a flat colour off, by up to 38 |
| The metal already begun in the first frame | The flat colours, and the place | Almost every pixel inside every colour off, by up to 23. Mean 5.610 |
| The loop does not come round | The loop ends where it begins | 51,561 pixels of `loop_096` differ, by up to 113 |
| The rise ends half a degree high | The rise ends where the loop begins | 174,376 pixels of `rise_048` differ, by up to 252 |
| **In the builder** | | |
| The fills stop at 98% | The flat phases meet the 3D frames | The print does not end on `rise_000`: 57,573 pixels differ |
| Steps already falling in a phase's first frame | The same | The print does not open on the bare ground (711 pixels differ) and the resolve does not open on `rise_000` (692) |
| The settle skips a frame | The 3D frames are played in order | `loop_000` is followed by `rise_046` |
| The row fills from the right | The row of steps only ever fills | At frame 25 the lit steps are not the first one |
| A step goes out for 30 frames | The same | At frame 200 the lit steps fall from 7 to 6 |
| The sixteenth step 30 frames early | The sixteenth step lights as the dot does | It lights at frame 375, and half a second later the dot is 2% lit |
| The logo one pixel to the right | The last frame is the logo, and the sixteenth step | Furthest pixel 201.4; the limit is 2. Where the check looks for the dot it is 93% lit, not 100% |
| The dot never lights | The same, and the sixteenth step | Furthest pixel 237.0. The dot is 0% lit half a second after the step |
| The fallen steps take 30 frames to fade, not 10 | The sequence fits its phases | The builder refuses to build: "the print does not fit its phase" |

The table holds the figures of a run made after the first four review fixes listed below, on copies of the scripts as they were committed then. Every figure is the same as in the run made before those fixes. The unchanged copy and the fifteen faults took nine and a half minutes on four cores.

**This draft's sixteen**, planted in the scripts as they are committed with it. Six are in the swing and one is in what `frames.json` records, and for each of those the check rendered its own frames. Nine are in the builder's two new questions. The check failed on all sixteen, and it passes on the unchanged scripts. The sixteen took nine minutes on four cores.

| Fault planted | The check that failed | What it reported |
|---|---|---|
| **In the swing** (the Blender script and the spec) | | |
| The swing half as wide | The hand swings as far as the spec says | The coins go 4.6% of the frame's width to the left and 4.3% to the right, 0.21% and 0.20% a degree; the limits are 0.32% and 0.48% |
| Left and right swapped | The same | The coins go 8.1% to the right where the spec turns the hand to the left, and 9.2% to the left where it turns it to the right |
| The pivot at the far end of the cuff, not at the wrist | The same, and the hand stays in the frame | The coins go 17.4% and 15.7%, 0.79% and 0.71% a degree. Along the frame's edge a frame of the loop differs from the frame at rest by 206 of 255; the limit is 12 |
| The camera turns where it stands, not about the wrist | The coins are found by their colour | In `loop_027` the coins are not found: under 0.5% of the pixels have much more red than blue |
| The hand rests where the first draft had it | The hand stays in the frame, and stays clear of the row of steps | Along the frame's edge a frame differs from the frame at rest by 122 of 255, and where the row of steps is drawn by 254; the limit is 12 for both |
| The lights do not turn with the camera | The hand swings as far as the spec says, and the hand stays in the frame | To the right the coins are found 6.0% from where they rest, 0.27% a degree. Along the frame's edge a frame differs by 18 of 255 |
| **In what `frames.json` records** | | |
| One of the three scripts left out of the codes | The frames were rendered from the files that are here | "frames.json holds no code for design/blender/xyn_common.py" |
| **In the builder** | | |
| The builder's question is never acted on | The builder refuses frames that were not rendered from the files here | In all six cases that must be refused, "the builder went on to the pictures" |
| A file that has changed is let through | The same | In the two cases with another code, for the spec and for a script, the builder went on |
| A `frames.json` of the earlier kind is let through | The same | In the two cases without codes the builder went on |
| The spec need not be among the codes | The same | "frames.json holds no code for the spec: the builder went on to the pictures" |
| A path may leave the design | The same | "frames.json names a file by a path that leaves the design: the builder went on to the pictures" |
| The builder's codes one character short | The same, and the frames were rendered from the files that are here | With the right codes "the builder refused the frames", and all six files are said to have changed |
| The storyboard's tiles left in a fixed order | The storyboard shows the swing in the order the spec gives it | For the swing the other way round, "the frames are not in the order the clip plays them" |
| The first end of the swing always taken for the left | The same | For the swing the other way round and for a swing to the right only, "the first end of the swing is said to come after another" |
| An end always called left | The same | For three of the five swings, "the frame where the hand is furthest to the right is said to show" a swing to the left |

The question about a jolt was tried on the preview's 147 frames with one frame of the loop shown twice. With `loop_046` showing `loop_045` it reported a change of 1.751% of the frame's width at frame 46, and with `loop_090` showing `loop_089` one of 0.433% at frame 90. The limit is 0.15%, and the frames as they are give 0.094%.

The check of the builder's two files came with the fifth review fix and was tried the same way by itself. Thirteen faults were planted, one at a time, in the builder's way of putting its two files in place, as it is after the sixth review fix: the earlier file not set aside, or not moved back; nothing undone at all, which was the fifth review finding; a new file left in a place that was empty; the earlier files, what the build wrote, or the build's folders left behind; the places not looked at first; each file put in its place by itself; three that give the build a fixed name to work under (for the earlier file, for the file it writes, or for its folder), which was the sixth finding; and the earlier file set aside under the very name the build writes to. The check reported each of the thirteen, and nothing on the unchanged builder.

**What the check cannot see.** Run by itself it looks at seven 3D frames, not at the 140 between them. The two ends of the swing are among the seven. The frames between are looked at only when it is given a folder that holds the whole loop, as the preview's was. At its own size it cannot see the order of a run: at 960 × 540 and 8 samples the frames came out the same in every order tried, and the 61 pixels at the joints showed only at 1280 × 720 and 32 samples, in a folder rendered with the loop first. In frames from a graphics card it cannot see a difference at a joint that is no larger than the card's noise is allowed to be: up to 0.05% of the pixels, by 1 of 255. Those 61 pixels are of that size, so in frames from a card it could not tell them from the noise. It measures the swing by where the coins are, and the room by the frame's edge and the row of steps; what the fingers do between those is seen by eye only. Whether the motion pleases, whether the light is good and whether the whole thing is worth watching are for the eye: the clip, and the storyboard above. It also cannot say that the falling steps look right, only that they start and end on the right pictures. And it reads the row of steps over the first frame wherever a 3D frame was not rendered, which is sound because the row is laid over the picture and does not depend on it.

Other evidence:

- The preview's 147 frames were all rendered again for this draft, at 1280 × 720 and 32 samples on a four-core cloud CPU, in one run, the loop first (`--frames loop,lines,rise,joints`). `frames.json` adds their times up to 69 minutes. A lit frame took 28 seconds (the median of 138; the quickest took 24, and the slowest 51 while other jobs had some of the cores). The `lines` frame took 8 seconds, and the first eight frames of the rise, which get at least 64 samples, 15 seconds each (the median).
- **Those frames are from the scripts of the commit before the last two review fixes** (`6e4b404`), and so are the clip and the storyboard made from them. They have not been rendered again on the cloud CPU since. The next four points say what that means for each part.
- `build_boot.py`, as it was at that commit, made the 427 frames of the clip and the storyboard from them in 36 seconds. The clip is 1280 × 720, H.264, 17.8 seconds, 6.7 MB. Twenty-two of its frames were decoded again and looked at, from every phase, and so was a sheet of every fourth frame of the loop with the row of steps laid over it. The builder as it is now refuses those frames, as it should: their `frames.json` is of the earlier kind and does not say which files they were rendered from. Given seven frames from the scripts as they are now, at the check's size, the builder of that commit and the builder as it is now wrote the same storyboard, byte for byte.
- `check_boot.py <frames>`, as it was at that commit, was run on the 147 frames. Twelve of its fourteen checks passed, the one about a jolt among them. The two that failed are the joints: `rise_048` and `loop_096` each differ from `loop_000` in 61 pixels, by 1 of 255. Neither frame is in the clip; they are rendered only to be compared. Against the drawing the furthest pixel of the first frame is 8.3 off and the mean is 0.203. The coins go 9.3% of the frame's width to the left and 8.1% to the right. Along the frame's edge no frame of the loop differs from the frame at rest by more than 5 of 255, and where the row of steps is drawn by more than 8. The check as it is now fails on that folder in three places: those two, and what `frames.json` records, which is of the earlier kind.
- **Where the 61 pixels came from**, in four frames at 1280 × 720 and 32 samples: the loop's first frame asked for three times (as `loop_000`, `rise_048` and `loop_096`), with the `lines` frame between the first and the other two. From the script of that commit, the two after the lines differ from the one before in 61 pixels by 1 of 255, and each is the preview's frame of that name. Without the `lines` frame between them the three are the same. From the script that begins every run with the lines, the three are the same with the `lines` frame between them, and they are the frame of the run without it. So, of the preview's frames: `loop_000`, `lines` and `rise_000` were rendered again that way and are the preview's, pixel for pixel. `rise_048` and `loop_096` are not, by those 61 pixels. The other 47 frames of the rise were rendered after the lines too, and were not rendered again. The other 95 frames of the loop were rendered before them.
- **The room, measured on those frames.** The hand is taken as every pixel brighter than 90 of 255; a level of 40 or of 120 moves no figure of the loop by more than 8 px. At rest the hand is 61 px of 720 from the top of the frame, 57 px above the row of steps, 200 px of 1280 from the left side and 255 px from the right. Over the loop the least are 31 px to the top (`loop_061`), 37 px to the row (`loop_016`), 111 px to the left side (`loop_024`) and 81 px to the right (`loop_063`).
- The storyboard in `design/preview/` is the output of `build_boot.py`, as it was at that commit, from those frames.
- Everything here ran on Blender 5.3 as the `bpy` Python module (`python design/blender/boot_sequence.py -- …`). The `blender --background` command line was run on the founder's PC only (below). The branch of the check that calls it was **not** run anywhere.
- After `hand_relief.py` was changed so this script could use its lights and metals, its still and its close-up were rendered again small and came out pixel for pixel as before, and `check_hand_relief.py` gave the same figures.
- **The hand turned, or the camera and the lights turned the other way: the same picture.** Both ends of the swing were rendered both ways at 640 × 360 and 16 samples: as the script makes them, and with the camera and the lights left at rest and the relief itself turned about the wrist. The two pictures differ by 1.1 of 255 on average at each end. Two renders of one picture that differ only in their grain differ by 1.9 and 2.1. The middle of the coins is in the same place to within a tenth of a pixel, and the box round the hand is the same to within a pixel. Whether the ground was turned with the relief or left still changed 179 and 132 of the picture's 230,400 pixels, each by 1 of 255: the ground is the same all round.
- **At the check's size the order of a run never showed.** At 960 × 540 and 8 samples the script as it is now was run in the order of a whole run, and again with the loop's first frame before the lines. The loop's first frame, both ends of the swing, the `lines` frame, the rise's first frame and the joint after the rise came out the same from both runs, pixel for pixel, and in the second run the two joints were the loop's first frame. The script of the commit before, run with the loop first, gave that same first frame, left end and joint. So the check's own render could not have found the 61 pixels. It took a folder rendered at full size with the loop first.
- **A fault found by eye, and not by the check.** The first full-size frames of the swing passed the check as it then was: it asked about the frame's edge and not about the row of steps. On the storyboard the fingertips could be seen under the row. The founder was sent that clip with the fault named, the place of rest was moved ([room for the swing](#room-for-the-swing)), and the check was given its question about the row. Planted again in the scripts as they are, the first draft's place of rest fails both questions (the table above).
- **Eight faults found in review** were each reproduced on the scripts as they were pushed at the time, fixed, and run again:
  - *A run that was carried on kept old frames.* `--skip-existing` compared only the size and the samples. After `sequence.json` moved the drawing 5% down, the run carried on and left the old `lines` frame beside a new `rise_000`: at 320 × 180 the drawing ended at row 153 in one and at row 162 in the other. Now that run stops and says why. A run without the flag starts the list in `frames.json` again, and `build_boot.py` then refuses the old picture: "is not listed in frames.json, so it is left from another run". Two runs with the same inputs add to one list.
  - *Frames with an odd height could not be made into a clip.* A width of 720 gives 720 × 405, and the encoder stopped with "height not divisible by 2 (720x405)". The clip of those frames is now 720 × 406, the added row in the ground's colour.
  - *The storyboard stopped the build.* Its eight frames were fixed numbers, so `--turns 0` stopped with "('loop', 0) is not in list" and a print of 64 frames with "('print', 70) is not in list". Both now build: a clip of 235 frames and a storyboard without its loop tiles for the first (five tiles, now that three of the eight show the loop), all eight tiles for the second.
  - *A build that stopped cost the earlier clip.* `build_boot.py` wrote the storyboard, started `ffmpeg` on the clip's own file, and only then met a frame it refuses. In a folder that held a complete build, the spec was changed and five frames were rendered again. The build then stopped at `rise_001` and left a new storyboard and, where the clip of 427 frames had been, a file of 48 bytes that does not play. A build interrupted while it encoded left a clip cut short. Now every 3D frame a build is made from is looked for before anything is written, and that build stops with "140 of the 145 3D frames this build is made from cannot be used, so nothing was written". The clip and the storyboard are written beside their places and put there together at the end. The earlier pair stayed byte for byte as it was after each of these: that build, an `ffmpeg` that fails at once, an `ffmpeg` that fails half way, and a build interrupted while it encodes. No `ffmpeg` was left running and no half-written file was left behind. A build that is killed outright while it writes cannot tidy up: it leaves the earlier pair as it was and what it had written beside it (since the sixth fault below, in its two folders).
  - *A build that could not put its second file in place cost the earlier clip.* The fix above put the two finished files in their places one after the other. A build with `--turns 0` whose storyboard was sent to a name that is a folder (`--storyboard output/review.jpg`) made a clip of 235 frames, put it where the clip of 427 frames had been, and only then stopped at the storyboard with an `IsADirectoryError`. Now the two places are looked at before anything is written, and that build stops with "is there and is not a file, so it cannot be written over. Nothing was written." The same goes for a clip sent to a folder, for a place in a folder that is not there, and for a clip and a storyboard sent to one name. If a place still cannot be taken when the files are put there, the file that was already replaced is moved back from where it waited. That was tried with a folder standing where the earlier clip would wait (`boot_preview.kept.mp4`): the build stopped with "could not be put in its place (Is a directory). Every file is as it was before the build." After each of these five the earlier clip and storyboard were byte for byte as before, and were still the same files on the disk, not copies. The eleven stop cases of the fault above gave the results they gave before the change. A first build into an empty folder, and a second over it, left no `.part` or `.kept` file. The first draft's clip and storyboard, built again from its 147 frames, came out byte for byte the same. One case is left open: a build killed outright during the moves themselves, a moment at the end, cannot undo them. That was tried by ending the process without any tidying before each of the four moves. No file is lost: each earlier file is then in its place or waits beside it, and each new one is in its place or beside it (as `.kept` and `.part` files then; since the sixth fault below, in the build's folder for that place, the earlier file as `earlier-boot_preview.mp4`). But the two places can be left with a new storyboard beside the earlier clip, or with one of them empty, until the earlier file is moved back by hand or the build is run again.
  - *A rebuild deleted a file that was not its own.* The fix above set the earlier file aside under a fixed name beside its place, `boot_preview.kept.mp4`, and first removed whatever had that name, taking it for what a killed build had left. So a shorter cut saved under that name (`--turns 0 --clip build/design/boot/boot_preview.kept.mp4`) was deleted by the next build with the defaults: reproduced, the cut of 235 frames was gone. The unfinished files had fixed names too (`boot_preview.part.mp4`). The check's new case, run on the builder as it was, found all four files under those names gone after one build. Now the build makes a new folder beside each place, writes its file there, lets the earlier file wait there and removes the folder at the end. It writes over, moves and removes nothing that it did not make. Tried again, the cut is the same file on the disk after the build. The ways a build can stop were then run in a folder that held a complete build and three things that were not the build's: a file under each of the two old names, and a folder named like the builder's own with a clip in it. After each of nine stops the folder held what it held before, the same files on the disk: the storyboard or the clip sent to a name that is a folder, both sent to one name, a place in a folder that is not there, no folder to work in, a clip that cannot be put in its place after the storyboard was, an `ffmpeg` that fails at once or half way, and a frame that is missing. A build interrupted while it encodes, by a signal to the builder alone and to its whole group, left the earlier pair and the saved cut as they were, and no `ffmpeg` running. A build that goes through changed the two places and nothing else. If the earlier file cannot be moved back either, the build says where it waits and leaves that folder. Ended without any tidying before each of its four moves, the build loses no file, as before. What a kill costs now: the build's two folders stay, with what it had written, and the next build leaves them alone, so they have to be deleted by hand.
  - *Frames of other files were built as if they were these.* `build_boot.py` read the spec as it is now and took the frames as they were. With the swing in `sequence.json` changed to 40° and nothing rendered again, it built without a word, and its storyboard put "The hand swings to the left to show the coins" under a frame rendered at 22°. `frames.json` held one fingerprint of everything a frame is made from, and only `--skip-existing` read it. Now it holds a code for each file, and the builder asks before it reads a picture. That build stops with "design/boot/sequence.json has changed since the frames were rendered" and writes nothing, and a `frames.json` of the earlier kind is refused with "an earlier boot_sequence.py wrote it". The check puts the question to seven folders of its own.
  - *The storyboard showed a swing that begins to the right the wrong way round.* Its two tiles of the swing came with the left end first whatever the spec said, and the words under them were fixed. With the swing turned round (22° to the right at 28% of the loop, 22° to the left at 68%) the tile at 7.7 seconds came before the tile at 6.1, and under the hand's first move it said "Then across to the right, and back to rest". Now the ends come in the order the spec gives them and the words name the side: "The hand swings to the right to show the coins", then "Then across to the left, and back to rest". A swing to one side only gets one tile. For the spec as it is nothing changes: from the same seven frames the builder before the fix and the builder after it wrote the same storyboard, byte for byte.
- **On the founder's card** (2026-11-30; his PC: Windows 11, RTX 5070, driver 621.01, Blender 5.3.0 unpacked beside the project and run as `blender --background --factory-startup --python-exit-code 1`):
  - *A first trial of three frames* of the loop, with the script of the commit before the last (`6e4b404`), printed "device OPTIX (NVIDIA GeForce RTX 5070)". Its first frame took 105 seconds and the other two 1.3 and 1.4. A second run of the same three began with a frame of 1.7 seconds, so that wait did not come again. The first trial's `--out` had no drive letter, and Blender put its three pictures on the system drive, under `C:\build\design`. The scripts now make the path absolute themselves, and on the PC a frame asked for with a relative `--out` then landed inside the project.
  - *The whole run of 147 frames*, with the scripts as they are committed here (`85a6abf`), at 1280 × 720 and 32 samples: 191 seconds from start to finish, and `frames.json` adds the frames' own times up to 183 seconds. A frame of the loop took 1.2 seconds (the median of 96; between 1.2 and 1.5), against 28 on the cloud CPU. The `lines` frame took 0.5 seconds and the rise's first frame 0.2. At the most 8.1 of the card's 12.2 GB was in use, about 6.7 GB of it by other programs before the render began. The 147 pictures are 131 MB.
  - *The codes.* The six codes that run wrote to `frames.json`, from a checkout on Windows, are the codes of the same files here.
  - *The joints are not exact on the card.* In that run `rise_048` differs from `loop_000` in 57 of the 921,600 pixels and `loop_096` in 43, each by 1 of 255. That is the card's own noise and not the order of the run: two runs of the loop's first frame differ from each other in 58 pixels by 1 of 255, and in each of three runs the three renders of that frame differ from one another in 43 to 57 pixels. The cloud CPU repeats the frame exactly. `check_boot.py` asked for exact joints then, and would have failed on these frames. It now asks less of frames from a card (the joints of frames from a graphics card, above).
  - *At the still's size*, 1920 × 1080 and 128 samples, three frames of the loop took 4.5, 3.8 and 3.8 seconds on the card, with 8.1 GB of its memory in use at the most. Each picture is 2.1 MB. At that rate the 147 frames would take about ten minutes, and they took ten (below).
  - *The card's noise at two other sizes.* The loop's first frame was rendered three times in one run, as `loop_000` and as the two joints. At 1920 × 1080 and 128 samples the three differ from one another in 99, 112 and 115 of the 2,073,600 pixels, and the first differs from the same frame of the trial above in 115. At 960 × 540 and 8 samples, the check's own size, the three differ from one another in 33, 43 and 36 of the 518,400 pixels. No pixel differs by more than 1 of 255 in any of these. With the 43 to 58 of 921,600 above, that is between 0.005% and 0.008% of the pixels over the three sizes. Why the card does this was not looked into.
  - *The tools there.* The builder's and the check's tools were put in `build\tools` from `windows-tools.txt`, as under [Run it](#run-it). The create took about ten minutes; the tools take 500 MB, and micromamba keeps 614 MB of packages beside them. CairoSVG draws there with cairo 1.18.6, and the clip is encoded by `ffmpeg` 9.1.
  - *A clip and a check of the run above.* `build_boot.py` built the folder of 1280 × 720 frames into a clip of 17.8 seconds (6.8 MB) in 88.5 seconds. `check_boot.py`, given that folder, passed every check in 141.4 seconds; its joints passed by the card's rule, with the 57 and 43 pixels above.
  - *The final render.* All 147 frames at 1920 × 1080 and 128 samples, with the same scripts, took 598 seconds; the slowest was `rise_008`, at 7.2. The builder made a clip of 11.4 MB in 42.1 seconds, and the check passed in 57.5. There `rise_048` differs from `loop_000` in 100 of the 2,073,600 pixels and `loop_096` in 104, each by 1 of 255. With the pictures the folder holds 289 MB. The clips and the frames have not left the PC.
- **Not** tested: CUDA, any real boot. Nothing is wired into the OS. The clip was not tried as a boot screen on any machine.

## How it would be played at boot

A plan. None of it is built, and all of it needs the test VM.

The frames are plain pictures, so anything that can show a numbered row of pictures can play them. A boot has three places for that:

1. **Plymouth**, from the first seconds until the login manager starts. Its script themes load pictures, swap the picture a sprite shows on a timer, and are told how far the boot has come. That covers the print, the rise and the loop, with the row of steps drawn by the theme from the boot's own progress instead of from a clock. A script theme is redrawn 50 times a second unless told otherwise, so the timing has to be set there. Plymouth is told to stop when the login manager is ready. It does not know that moment ahead of time, so it cannot time the settle and the logo to end with the boot.
2. **The Plasma splash**, between logging in and the desktop being ready. It is a small QML scene, so it can play the settle and the resolve and end on the logo with its dot.
3. **The login screen** (SDDM) is also QML and can hold the finished logo, or the loop, behind the password box.

Open points for whoever builds it:

- **Size.** Plymouth usually starts from the first boot image, where every megabyte is read before the disk is mounted. The 144 frames of the rise and the loop at 1280 × 720 are 135 MB as PNG files, a little under 1 MB each. Fewer frames, smaller frames scaled up, or frames cut down to the hand with the ground as a flat colour are all possible; which one still looks right has to be seen on a screen.
- **Other screen shapes.** In the lit frames the ground is not one flat colour at the edges of the frame. On a screen that is not 16:9 the frame needs a soft edge, or the frames have to be rendered wider.
- **The row of steps** should be sixteen separate sprites drawn by the theme, not baked into the frames as in the preview.
- **Who.** The branding module is the OS owner's (`docs/config-guide.md`, the boot splash row). This document and its frames are the artwork that row waits for. No Nix module is changed from the design work.

## What is approximate

- **It is a preview.** The frames are 1280 × 720 at 32 samples a pixel, cleaned by Cycles' noise filter and rendered on a CPU. That is enough to judge the motion, the timing and the light. It is not enough to judge fine detail: beside the still of [10](10-hand-relief.md), which is half as wide again and had 128 samples, the hatching here is visibly softer. Judge the hatching there. The final frames belong on the RTX 5070, at the size of the screen.
- **The row of steps follows a clock** in the preview, not a boot.
- **The loop is four seconds long.** On a long boot the eye will learn it. A longer loop is more frames, not more work.
- **The swing is one move.** The hand turns as one piece about one point, the same way every four seconds. A wrist that also tips, fingers that open or coins that slide would be new artwork.
- **The logo is flat.** The sequence ends on the logo as a 2D picture. A 3D logo is not built.
- **Timing between phases** (how long the finished drawing holds before it rises, how long the logo holds at the end) is a first guess.

## Still open

1. **The look and the timing are the founder's to accept**, and so is the swing: whether it is wide enough, and whether it reads as a hand showing its coins. Every number is at the top of one of the two scripts or in `sequence.json`.
2. **The coins do not move.** A coin that lifts, spins or lands needs artwork the drawing does not have ([10](10-hand-relief.md#still-open), point 2).
3. **The final render is made**, on the RTX 5070 at 1920 × 1080 and 128 samples, in ten minutes, and it passed the check ([evidence](#evidence)). Its clip is on the founder's PC. A change he asks for under point 1 means rendering it again.
4. **Wiring it into the OS**, as planned above: the Plymouth theme, the splash, the login screen. That is OS work in the VM, after the founder accepts the look.
5. **Sound.** There is none. Whether a boot has a sound at all is his call.
