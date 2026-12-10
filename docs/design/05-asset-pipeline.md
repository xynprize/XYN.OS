# 05 — Asset pipeline: Blender, Figma and image models

## The short answer

**Can Blender on the RTX 5070 generate the design system? It generates the part you can see and touch.**

A design system is two things. The first is decisions written as text: colours, sizes, component rules, layout. Those live in the token file and these docs, and no renderer produces them. The second is the artwork that makes a control feel like an object. That is Blender's job, and the founder's instruction is to use it wherever it makes the OS more attractive.

So the rule is: **rendered where it shows, vector where it must stay sharp.**

| Rendered in Blender | Why | Stays vector | Why |
|---|---|---|---|
| Step buttons | The heart of the rack; depth is the whole point | Text, numbers | Must be live and sharp at every size |
| Fader caps | A cap with ridges and a shadow reads as hardware | Icons | Thin lines blur when rendered and scaled |
| Knob bodies | Black satin body with a light rim and a shadow | Knob pointer and value arc | They move; vectors rotate for free |
| Lights | A domed lens looks lit, a flat dot does not | Meters, scope | They change sixty times a second |
| Piano keys | Black keys that cast a shadow on white ones | Grids, clips, notes, waveforms | Data, not decoration |
| Transport buttons | The three most-pressed buttons on screen | Channel buttons, track tags | Any width, any of twelve colours, any name |
| The small keys of a strip, EQ handles | Arm, effects, phase and swap sit on every strip, and a cap in a socket reads as a key even at 14 px | The letter or mark on a small key | Drawn on top, so one cap serves every key |
| Wallpaper, boot splash, login background | Pure artwork | Window frames, menus | Drawn by KDE and the toolkit |
| Plugin faceplates, logo, promo renders | Pure artwork | | |

![Rendered sprites](../../design/preview/skin.png)

Every sprite above was produced by a script in `design/blender` and is used by the mockups as it is. Sizes and colours come from the token file, so a token change followed by a re-render keeps art and interface in step.

A rendered control costs something: it has to be rendered again when its size or colour changes. That is why each one also has a **vector fallback** built from the same tokens (shown in [`components.png`](../../design/preview/components.png) and at the foot of [`rack.png`](../../design/preview/rack.png)). The fallback is what the shell draws if a sprite is missing, and what the terminal view is based on.

The 5070 is far more than these jobs need. Each sprite is a few hundred pixels across, and a 4K wallpaper fits easily in 12 GB of video memory. No render time on that card is quoted for these jobs, because none has been measured for them. The boot frames were timed on it once ([12](12-rtx-5070.md#first-figures-from-the-card)). On a four-core cloud CPU each of the eight sprite scripts takes between 1.6 and 6.9 seconds from start to finish, at 3x and 192 samples. The small keys take 4.0 and the EQ handles 1.9.

The hand and coins in 3D ([10](10-hand-relief.md)) is the first job here that is slow without the card. On the same CPU its still took 192 seconds and its close-up 366, at 1920 × 1080 and 128 samples. The boot sequence ([11](11-boot-sequence.md)) is 144 such pictures. Its preview was rendered small for that reason, at 1280 × 720 and 32 samples: a lit frame took about 28 seconds and all 147 frames 69 minutes. At the still's size and samples a frame would take somewhere between the still's 192 seconds and about 250 (the 28 seconds, for nine times the pixels and samples). That makes the 144 frames eight to ten hours on that CPU. It is an estimate; no frame of the sequence was rendered at that size.

## Where it runs

Render on the **host that owns the GPU** (Windows or Pop!_OS), not inside the VirtualBox guest; the guest has no access to the card. The scripts only read the repo and write PNG and JSON files. They write to `build/design/` (git-ignored) unless told otherwise; pass `--out design/assets/skin` to replace the committed sprites. The sprites are committed so the OS build never needs Blender or a GPU.

Use a current Blender release and a current NVIDIA driver. The scripts pick OptiX, then CUDA, then CPU, and print which one they used. If the line says `device CPU`, the card was not found. What the card is for in this project, the settings that matter and what to expect from it are in [12](12-rtx-5070.md).

## Scripts

All of them read `design/tokens/xyn.tokens.json`. Options after the `--`: `--out DIR`, `--samples N`, `--cpu`, and for the eight sprite scripts `--scale N` (pixel density, default 3).

```sh
cd XYN.OS
for s in step_sprites fader_cap knob_body led_sprites key_sprites button_sprites strip_key_sprites eq_handle_sprites; do
  blender --background --python design/blender/$s.py -- --scale 3 --samples 192 --out design/assets/skin
done
python3 design/tools/check_skin.py   # the strip keys and the EQ handles against the files that describe them
node design/preview/shot.js          # redraw the mockups with the new sprites
node design/preview/check.js         # and check what the pages paint
```

| Script | Output | What it is |
|---|---|---|
| `step_sprites.py` | `steps@3x.png` | Six cells: unlit, lit and soft for the slate group, then for the bronze group. A rounded cap in a black socket with a small window that is white on the lit cells. 3 px of margin per cell for the shadow |
| `fader_cap.py` | `fader_cap@3x.png` | One satin metal cap, 18 × 28, two finger ridges and an index line in `color.cap.index`. 5 px of margin |
| `knob_body.py` | `knob_body@3x.png` | One black knob body with no pointer, in a 48 px cell. The interface draws pointer and arc on top, so one image serves every value; it is scaled down for the 32 and 24 px knobs |
| `led_sprites.py` | `leds@3x.png` | Four cells: off, on, solo, record. A domed lens in a dark bezel. 3 px of margin |
| `key_sprites.py` | `keys@3x.png` | One octave of the piano-roll keyboard, C at the bottom, 72 wide and twelve rows tall. It tiles vertically and its black keys sit exactly on the grid's black rows |
| `button_sprites.py` | `buttons@3x.png` | Four cells of the 28 px transport cap: up, down, playing (green), recording (red). 3 px of margin |
| `strip_key_sprites.py` | `strip_keys@3x.png` | Ten cells of the small key of a mixer strip: up, down, on (amber), armed (red) and off (an empty socket), at 14 px and again at 16. One black satin cap serves arm, monitor, effects, phase, swap and receive, and the interface draws the letter or the mark on top. A key's size includes its socket. Every cell is 22 px, which leaves 3 px of margin round the larger key and 4 round the smaller |
| `eq_handle_sprites.py` | `eq_handles@3x.png` | Four cells of the 6 px handle that marks a band on an EQ curve: amber, violet, blue, and grey for a band that is switched off. A glossy bead in a black ring, with no bezel, so it is not taken for a light. 3 px of margin. Rendered without the noise filter; see [below](#checking-a-sheet-against-its-file) |
| `knob_filmstrip.py` | `knob_<size>.png` | A fully rendered knob with its own pointer, 64 frames stacked top to bottom. For plugin faceplates, where the knob is the artwork |
| `wallpaper.py` | `xyn_wallpaper_<w>x<h>.png` | An original step-sequencer landscape. `--seed` changes the pattern. Dark on purpose so panels read on top of it |
| `hand_relief.py` | `hand_relief_<view>.png` | The founder's hand-and-coins drawing stood up as a relief, in three views: `still`, `close` and `flat`. See [10](10-hand-relief.md) |
| `boot_sequence.py` | `rise_NNN.png`, `loop_NNN.png`, `lines.png` | The 3D frames of the boot sequence: that relief standing up, and its hand swinging from side to side. Both are made by moving the camera and the lights; no part of the relief moves against another. `design/tools/build_boot.py` makes the clip from them. See [11](11-boot-sequence.md) |
| `xyn_common.py` | | Shared helpers: token colours and sizes, GPU selection, the rounded-slab mesh, the black socket ring, the sprite-sheet scene and its lights, shadow clean-up |

Each sprite has a JSON file beside it with the cell size, the margin and the order of the states. The files of the two newest sheets also name the colour token of each state, and the strip keys' file gives their two sizes.

The logo is not rendered. It is vector, built by `design/tools/build_brand.py`; see [07 Brand](07-brand.md). The boot sequence ([11](11-boot-sequence.md)) ends on that flat logo. Blender imports those SVG files directly, which is how a 3D logo would be made; none is built.

### How the sprites are lit

One light rig for all of them, in `sprite_sheet()`, with a camera looking straight down. All the lights are parallel, so every cell in a sheet is lit identically and every sprite on screen agrees about where the light is.

| Light | Where it comes from | What it does |
|---|---|---|
| Key | The top of the screen and above | Faces show their token colour; a short, fairly hard shadow falls below each part |
| Edge | The top of the screen, almost level with the panel | Catches only the upper bevels, which draws a thin light edge along the top of every cap. It casts no shadow |
| Fill | Everywhere, weak (a tenth of the key) | Kept low on purpose, so lower lips and the gaps between parts stay dark instead of filling in with grey |

Four more things carry the depth the founder asked for (2026-11-29: "more grey than black", "can we try to show more depth/ definition"):

- **A black socket.** Every cap stands on a ring of flat black exactly one logical pixel wide (`socket()`), so it keeps a crisp black outline when the sprite is drawn at 1x. The first renders used a 0.7 px ring, which blurred to grey. The ring lies outside a cap's size, except on the small keys of a strip: two of them share the 32 px of a slim strip, so a key's size is its whole box and its cap is 2 px smaller. With the ring outside, it covered the outline of the selected strip.
- **A crowned face.** `material(crown=…)` leans the shading a little towards the top and bottom of the screen, so a flat face is lighter above and darker below. It changes the shading only; the outline stays exact.
- **Low gloss on dark faces.** Reflections are what turned black caps grey, so dark faces reflect little and take their definition from the edge light instead.
- **Face gain.** The lights add to a face seen from above. Each script multiplies its colour by a gain (about 0.8 for dark faces, 0.93 for lit ones, 0.7 for the metal) so the middle of a cap lands back on its token.

The view transform is "Standard". Measured on the committed sheets, the middle of each step face is within 14 units per channel of its token; dark faces sit on the light side because of the sheen. The caps of the strip keys are within 18. The three lit EQ handles are up to 36 lighter than their tokens, because a lit bead gives off light of its own; the grey one is on its token.

The shadow catcher leaves a faint haze over the empty part of a sprite. `render_to(..., alpha_floor=0.05)` removes it, so sprites can sit on any background.

### Using a sprite sheet

For a control in state *n* of a row of cells, draw the sub-rectangle `x = n × cellWidth` and place it so it overhangs the control's box by `padding` on every side; the overhang holds the shadow. A pressed control is the same picture moved down by `size.bevel.press`. A small key of a strip is the exception: it has a `down` cell of its own, rendered with the cap lower in its socket, and does not move. On a sheet that holds two sizes every cell is as large as the larger part needs, so the smaller part overhangs by more than `padding`: a 14 px key in its 22 px cell overhangs by 4. `design/preview/preview.css` does exactly this with `background-position`; look for `.skin`.

For a knob: draw `knob_body` at the knob's size, then the value arc and the pointer line in vector on top (`knob()` in `design/preview/preview.js`).

A fully clear pixel of a sheet is not always black. About one in ten holds a colour the renderer left there, as bright as 116 of 255 on the lights, and that colour changes from one run to the next. Nothing shows it as long as colour is multiplied by alpha before a sprite is scaled or filtered, which a browser does by itself. A toolkit that filters the stored values would pull that colour into the edge of a part. So the Rust shell has to multiply by alpha when it loads a sheet, or the scripts have to clear those pixels. Neither is done yet.

Both Iced and egui can draw a sub-rectangle of a texture; the exact call depends on the toolkit the spike chooses.

### Checking a sheet against its file

The interface never looks at a sheet to find out what is in it. It reads the JSON file beside it. So a sheet that does not match its file shows the wrong cap, or a cap cut in half, and nothing else would say so. `python3 design/tools/check_skin.py` asks four questions of the two newest sheets. It needs Pillow and numpy, and no Blender.

| Question | The strip keys | The EQ handles |
|---|---|---|
| Is the picture as large as its file says? | 660 × 66, for ten cells of 22 at 3x | 144 × 36, for four cells of 12 at 3x |
| Does every part stay inside its cell? | The outermost pixels of all ten cells are fully clear | The same in all four |
| Is every part in the middle of its cell and as large as its file says? | Each key spans its 14 or 16 px, to within 1.5 picture pixels | Each bead and its ring span 8 px, to within 1.5 |
| Does every cell hold the state its place names? | The middle of each cap is within 18 of 255 of its token, and 18 pairs of states differ the way their tokens do | Within 36, and all 6 pairs differ the way their tokens do |

The fourth question compares states in pairs because a dark cap comes out about 10 lighter than its token, which is enough for a pressed cap to be nearer the raised cap's token than its own. A raised cap still has to be lighter than a pressed one. A pressed cap and an empty socket cannot be told apart this way, because their tokens are almost one colour. The tool says so. They differ in shape, which it does not read.

**Does it catch a real fault?** Seven were planted in copies, one at a time, and each failed the question it should: the file naming `on` where `armed` is; naming `down` where `up` is; giving the two sizes the other way round; giving a cell of 20; giving the pressed cap the accent token; the picture moved four pixels to the right; and the EQ handles as they were first rendered.

That last one was a real fault, found by the check before the sheet was committed. One pixel in the empty top right corner of the handle sheet was 14% opaque, and it stayed at 192, 384 and 768 samples. Cycles' noise filter leaves it; without the filter the corner is clear. So the handles are rendered without it. They lose nothing by that. Measured against a render with 3,072 samples at every pixel, other random numbers and no filter, the sheet without the filter is 0.54 of 255 away on average over its four channels, and the sheet with the filter 0.63.

What the tool does not check: the six older sheets, whose files do not name a token for each state; whether a part looks good; and what a page paints from a sheet. The last is the job of two checks in `design/preview/check.js`, described in [08](08-tracks.md#evidence).

### Taking it further on the 5070

These models are deliberately simple: a slab, a bevel, three lights. They prove the pipeline and set the proportions. With the card you can afford to push the art without touching the interface code, as long as the cell sizes in the JSON stay the same:

- Real materials: a brushed grain on the metal fader cap, soft-touch rubber on the step caps, a translucent lens with a visible emitter on the lights.
- A truly curved top on the step caps and transport buttons, modelled instead of shaded, so the highlight rolls as the eye moves.
- A pressed cell for each step state, rendered with the cap actually lower in its socket, instead of moving the picture. The small keys of a strip already have one.
- 4x sprites for very dense displays.
- The small parts that are still vector. The 16 px knob under pan is one: the 48 px knob body is scaled down no further than 24. The icons are another. An icon is a thin line, which a render blurs at 16 px, so what can be rendered is the key under it, as on the strip's small keys.
- Shading maps for coloured buttons: render a channel button in neutral grey once, then let the interface tint it with any of the twelve track colours. Not done yet; channel buttons are vector for now.
- The boot sequence ([11](11-boot-sequence.md)) at the size of the screen and with more samples. Its preview is 1280 × 720 at 32.
- The wallpaper redone with the same caps as the rack, a login background, a 3D logo.
- Faceplates for RXLA plugins.

Replace the geometry in a script with your own models, or load a `.blend`, and keep the camera, light and output code.

Earlier wallpaper test (CPU, small size, rendered with an earlier palette):

![Wallpaper test](../../design/preview/blender_wallpaper_test.jpg)

## Other tools

| Tool | Use it for | Notes |
|---|---|---|
| **HTML previews** in `design/preview/` | Fast, exact mockups from the real tokens and sprites | Already here. Edit, run `node design/preview/shot.js`, look |
| **Figma** | Exploring screens by hand, dragging things around, commenting | Proprietary and cloud-hosted, so keep it for exploration and keep the repo as the source of truth. The token JSON is in the standard format that Figma token plugins import |
| **Penpot** | The same job, open source and self-hostable | Good fit if you want to stay on free software |
| **Inkscape** | Icons, logo, any vector asset | A first set of line icons (tools, window toggles, browser kinds) is drawn as paths in `design/preview/preview.js`; redraw them as SVG files in `design/assets/icons/` when the shell needs them |
| **Image models on the 5070** (ComfyUI with SDXL or a Flux-class model) | Mood boards, wallpaper ideas, textures for Blender materials | 12 GB runs SDXL comfortably and larger models in reduced-precision builds. Not usable for UI specs or sprites: text, alignment and exact sizes come out wrong |
| **Claude** (this project) | Tokens, specs, mockups, Blender scripts, review | What produced this draft |

Rules for generated images:

- Check each model's licence before shipping its output; some weights are non-commercial.
- Do not prompt with DAW product names or feed in DAW screenshots to copy a look. That is the imitation AGENTS.md forbids.
- Record the model, prompt and seed next to any generated asset you commit.
- Generated art goes through the same token colours: grade it to the palette, do not let it introduce new UI colours.

## Suggested order of work

1. Accept or change the look (what is [still open](README.md#still-open)).
2. Run the eight sprite scripts on the 5070, confirm the device line says OptiX, and compare the result with the committed sprites. They should match apart from noise, and `python3 design/tools/check_skin.py` should still pass. Then run `hand_relief.py` with `--view still` and note the time; the CPU figure to beat is 192 seconds. Then render the boot frames at the still's size, `boot_sequence.py -- --width 1920 --samples 128`, and note that time too; no CPU figure exists at that size.
3. Apply `XynDark.colors` in the VM and look at it on real Plasma.
4. Push the materials and models further, one sprite at a time, starting with the step caps.
5. When the GUI toolkit spike picks Iced or egui, generate a Rust token module and build the step button, the light, the knob and the fader first, each with its sprite and its vector fallback.
6. Design the missing views: automation, Session, Patch, the sampler window.
