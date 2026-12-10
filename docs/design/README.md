# XynOS design system

**Status:** Proposed, draft 4 (2026-11-29), with a first draft of the logo, a first draft of tracks (plug-in slots on every playlist row and a mixer redrawn to match), the founder's hand-and-coins drawing traced for the boot screen and stood up as a 3D relief in Blender, a preview of the boot sequence made from that relief (second draft: the hand now swings from side to side, as the founder asked), and the small keys of a mixer strip and the EQ handles rendered in Blender (2026-11-30). Nothing here is implemented in a shell yet; the founder accepts or changes it. It refines the "dark neutral theme with color-coded tracks and readable meters" line in [03 DAW experience](../03-daw.md) and stays inside ADR 005 (Rust shell, Iced or egui undecided) and ADR 006 (KDE/Wayland base, one Music environment).

The look in one sentence: **the workflow and feel of FL Studio 12 for a trap producer, kept honest by Pro Tools metering.** Steel-blue slate, grey tool windows that read as hardware sitting on the arrangement, a channel rack of chunky buttons you want to press, a playlist you paint patterns onto, a clean piano roll, a light for "on" everywhere, and a seeds browser that is always open. Parts that look better as objects (step buttons, fader caps, knob bodies, lights, piano keys, transport buttons, the small keys of a mixer strip, EQ handles) are rendered in Blender; everything else is vector.

![Shell layout mockup](../../design/preview/layout.png)

![Channel rack close-up](../../design/preview/rack.png)

![Mixer close-up](../../design/preview/mixer.png)

![Piano roll mockup](../../design/preview/pianoroll.png)

## Read in this order

| Doc | What it settles |
|---|---|
| [01 Principles](01-principles.md) | What we take from FL Studio, Pro Tools, REAPER and Ableton, and the rules every screen follows |
| [02 Tokens](02-tokens.md) | Colour, type, spacing, sizes, motion. The numbers |
| [03 Components](03-components.md) | Mute light, knob, tools, step button, channel rack, mixer strip, fader, playlist track, clip, browser, top bar |
| [04 Layout](04-layout.md) | The founder's sketch turned into a measured shell layout |
| [05 Asset pipeline](05-asset-pipeline.md) | What is rendered in Blender and what stays vector, how to run it on the RTX 5070, and where Figma and image models fit |
| [06 Piano roll](06-piano-roll.md) | Keys, grid, notes, ghost notes, slides, velocity lane |
| [07 Brand](07-brand.md) | The Xyn.OS logo: what is the founder's artwork, how the .OS was drawn, the files and how to use them |
| [08 Tracks](08-tracks.md) | One track in the playlist, the rack and the mixer: numbering, a bus as a folder, insert and send slots on every playlist row, the mixer's docks, receive keys and track panel, and what the engine cannot hold yet |
| [09 Hand and coins](09-hand-and-coins.md) | The founder's drawing for the boot screen, traced into curves: what his picture is, how it was traced without losing a hatch stroke, the layers and the three coins, the colouring chosen for Xyn.OS, and how the trace was checked |
| [10 The hand and coins in 3D](10-hand-relief.md) | That drawing as a relief in Blender: the height each part is given, where one coin ends on another, why the coins lean, the lights and finishes, and how the relief is checked against the drawing |
| [11 The boot sequence](11-boot-sequence.md) | The boot screen as a preview: the drawing printed in by falling rack steps, stood up as metal, its hand swung from side to side as a hand shows what it holds, and printed over by the logo. How the frames are made, how the pieces are checked against each other, and a plan for playing it at boot |
| [12 Getting the most from the RTX 5070](12-rtx-5070.md) | What the card is for in this project: rendering the artwork in Blender, outside the OS, and drawing the interface inside it, and why it stays out of the audio. The settings that matter, what Blender's public benchmark says to expect, what the desktop profile already sets, and what has to be tested on the real machine. Nothing in it was run on the card |
| [13 The XynOS look in the OS](13-os-look.md) | The boot splash, the login screen, Plasma's splash, colours and wallpaper, and the shell window, as the OS shows them: cut from the boot clip, switched on by `modules/look`, and what was seen on a screen. The VM test is pending |

## Files

| Path | Purpose |
|---|---|
| `design/tokens/xyn.tokens.json` | **Source of truth.** W3C design-token format. Edit only this |
| `design/tokens/xyn.tokens.css` | Generated CSS variables (used by the previews) |
| `design/kde/XynDark.colors` | Generated KDE Plasma colour scheme |
| `design/tools/build_tokens.py` | Generator and contrast checker. `--check` fails on stale output or a broken contrast rule |
| `design/preview/*.html`, `*.png` | Static mockups drawn from the tokens and the sprites: `layout`, `rack`, `mixer`, `tracks`, `pianoroll`, `components`, `skin`, the logo sheet `brand` and the hand-and-coins sheet `hand`. `node design/preview/shot.js` re-renders the PNGs. `hand_relief_still.jpg` and `hand_relief_close.jpg` are the two Blender pictures of the hand and coins in 3D, and `boot_storyboard.jpg` is eight frames of the boot sequence |
| `design/preview/check.js` | Opens the rendered mockups and fails if the playlist, the rack and the mixer disagree about a track, if a name is cut off, if a part is a different size on one page, if a floating window hides a track row, if a level meter does not turn yellow and amber where its scale says, if a strip, a wide strip and the panel disagree about phase, swap, separation or the effects key, if a track with its effects off does not show its plug-ins held, if a strip's parts are not in the same places on whole pixels on every page, or if a small key or an EQ handle paints the wrong cell of its sprite sheet or paints it stretched |
| `design/preview/fonts/` | Barlow Semi Condensed (SIL OFL 1.1) for the previews, with its licence |
| `design/blender/*.py` | Blender scripts: step buttons, fader cap, knob body, lights, piano keys, transport buttons, the small keys of a strip, EQ handles, knob filmstrip, wallpaper, the hand and coins as a relief, and the 3D frames of the boot sequence |
| `design/assets/skin/` | The rendered sprites and a JSON description of each. Committed, so the OS build never needs Blender |
| `design/tools/check_skin.py` | Fails if the sheet of the strip's small keys or the sheet of the EQ handles does not match the JSON file beside it: the picture's size, parts that reach the edge of a cell, a part off centre or the wrong size, a cell that does not hold the state its place names. Needs no Blender |
| `design/brand/` | The Xyn.OS logo as SVG: on dark, on light, one colour, the stroke alone, the icon. `src/xyn-os.paths.json` holds the two outlines traced from the founder's artwork. Also the hand-and-coins picture: as made, in the colours chosen for Xyn.OS, lines only, and a guide to its coins. `src/hand-coins.paths.json` holds its five traced layers |
| `design/tools/build_brand.py` | Builds the logo files and the hand-and-coins files. `--check` fails on stale output |
| `design/tools/trace_brand_source.py`, `outline_fit.py` | Made the traced outlines from the founder's source file. Needed again only if the artwork changes |
| `design/tools/trace_hand_source.py`, `check_hand_trace.py` | Traced the hand-and-coins picture, and check the built files against it. Both need the founder's picture, which is not in the repository |
| `design/tools/check_hand_relief.py` | Renders the 3D hand and coins from straight above and fails if that is not the drawing in `design/brand/hand-coins-on-dark.svg`. Needs Blender |
| `design/boot/sequence.json` | The boot sequence's timing and layout: frames a second, the length of each phase, where the drawing, the logo and the row of steps sit in the frame, and how the hand swings in the loop (its pivot, how far to each side and when) |
| `design/tools/build_boot.py` | Puts the boot sequence together from its 3D frames: draws the flat phases, lays the row of steps over every frame, and writes the preview clip and the storyboard. It builds only from frames that `frames.json` says were rendered from the files it finds. Needs no Blender |
| `design/tools/check_boot.py` | Fails if the boot sequence does not start on the drawing, if its loop does not close, if the hand does not swing as far as the spec says, leaves the frame or comes near the row of steps, if a flat phase does not meet a 3D one, if it does not end on the logo, if the row of steps ever goes back, if a build that stops could cost the clip of an earlier one, if a build touches a file beside its two that it did not make, if the builder would build from frames that were not rendered from the files it finds, or if the storyboard does not show the swing as the spec gives it. Needs Blender |

Change a colour: edit the JSON, run `python3 design/tools/build_tokens.py`, run `node design/preview/shot.js`, look at the PNGs, commit all of it.

## Try the colour scheme in the VM

Not yet wired into the Nix modules (that is an OS-owner change to `modules/desktop`, untested here). By hand, inside the guest:

```sh
mkdir -p ~/.local/share/color-schemes
cp design/kde/XynDark.colors ~/.local/share/color-schemes/
plasma-apply-colorscheme XynDark
```

This is a per-user setting that a rebuild does not manage. It has **not** been applied in a VM from this change; treat it as pending until someone looks at the result.

## Evidence for this draft

- `python3 design/tools/build_tokens.py --check`: all 48 contrast rules, 11 darker-than checks and 24 track-colour label checks pass, and the generated files are current.
- `node design/preview/check.js`: all 38 checks pass. What they cover, and how the check was shown to be able to fail, is in [08](08-tracks.md#evidence).
- The nine PNGs in `design/preview/` were rendered with headless Chromium from the committed HTML. The top bar of `layout.html` was measured in the browser and fits 1920 px with about 10 px to spare.
- The eight sprite scripts, the knob filmstrip and the wallpaper ran to completion on Blender 5.3 (the `bpy` Python module) with **CPU** rendering. The eight sheets in `design/assets/skin/` are the direct output of their scripts at 3x and 192 samples: six re-rendered for draft 4 with the deeper lighting described in [05](05-asset-pipeline.md#how-the-sprites-are-lit), and the strip keys and the EQ handles added on 2026-11-30. `knob_filmstrip.py` and `wallpaper.py` were re-run at small sizes only, to confirm they still work with the shared helpers. Run again on 2026-11-30, each sprite script alone takes 1.6 to 6.9 seconds on four cores and its sheet comes out as committed: five pixel for pixel, and the steps, the lights and the EQ handles within 3 of 255 as seen over a background. What changes from run to run beyond that is the colour left in fully clear pixels, which is never drawn ([05](05-asset-pipeline.md#using-a-sprite-sheet)).
- `python3 design/tools/check_skin.py`: all eight checks pass. The two new sheets are as large as their files say, nothing reaches the edge of a cell, every key and handle is centred and the size its file gives, and every cell holds the state its place names. Seven planted faults fail it, and seven more fail the two new checks in `check.js`. One of them was real: a stray pixel the noise filter left on the handle sheet, found before it was committed. The figures, and what the tool does not check, are in [05](05-asset-pipeline.md#checking-a-sheet-against-its-file).
- `python3 design/tools/build_brand.py --check` passes. How closely the traced logo matches the founder's artwork is measured in [07](07-brand.md#evidence).
- `python3 design/tools/check_hand_trace.py` on the founder's picture: all 10 checks pass. None of the drawing's 276 shapes is lost or made up, and no pixel of the built file is more than 39 of 255 from his picture in brightness. The figures, and the eleven kinds of damage the check was shown to catch, are in [09](09-hand-and-coins.md#evidence).
- `python3 design/tools/check_hand_relief.py`: all six checks pass. Seen from straight above, the 3D hand and coins is the drawing: every pixel well inside a shape is exactly its colour, and no pixel at an edge is more than 50 of 255 off. Eleven planted faults fail the check or stop the script. `hand_relief.py` ran on the CPU like the other scripts; its still took 192 seconds and its close-up 366 at 1920 × 1080 and 128 samples. The figures, and what the comparison cannot see, are in [10](10-hand-relief.md#evidence).
- `python3 design/tools/check_boot.py`: all seventeen checks pass. The first frame of the boot sequence's 3D part is the drawing, in its flat colours and where `design/boot/sequence.json` puts it. The rise and the loop join pixel for pixel, the flat phases start and end on the 3D frames, and the last frame is the logo. The row of steps only ever fills, and its sixteenth step lights as the logo's dot does. The hand swings to the side and as far as the spec says, stays in the frame and stays clear of the row of steps. The builder puts the clip and the storyboard in place together or not at all. It leaves alone every file it did not make, and it refuses frames that were not rendered from the files it finds. The storyboard shows the ends of the swing in the order the spec gives them. Fifteen faults planted in the first draft's scripts all failed the check, and so did thirteen more planted in the builder's way of putting its files in place. Sixteen planted in this draft's scripts all fail it too: in the swing, in what `frames.json` records and in the builder's two new questions. On four cores it takes 57 seconds. The 147 frames of the preview were rendered before the last two fixes. On them the check fails in three places, none of which shows in the clip: the two spare frames at the joints differ from the loop's first frame in 61 pixels by 1 of 255, and the folder's `frames.json` is of the earlier kind. Its question about a jolt in the swing, which is asked only of a whole loop, passes there. The figures, and what the check cannot see, are in [11](11-boot-sequence.md#evidence).
- **Not** done: on the RTX 5070 only the boot sequence has been rendered; its final clip was built and checked there ([11](11-boot-sequence.md#evidence)). Nothing has run inside the VM. The colour scheme, the boot splash, the login screen and the shell window are switched on by `modules/look` ([13](13-os-look.md)); the VM test that checks them is pending. The sprites have been drawn by a real toolkit only in the two prototypes of the toolkit spike ([SPIKE.md](../../spikes/shell-toolkit/SPIKE.md)); the previews are HTML.

## Rules that come from AGENTS.md

- **FL Studio's workflow and feel, not its pixels.** The rack, playlist, tools, mute lights and shortcuts work the way an FL Studio 12 user expects, and the controls have the same button-like build. The founder's FL Studio 12 screenshots were studied for structure, proportions and how light or dark each area is; the three FL Studio mixer pictures he sent later were used for structure and behaviour only, and [08](08-tracks.md#from-the-three-fl-studio-mixer-references) lists what was taken from them and what was not. The colours, icons, typeface and artwork are our own: no value in the tokens is copied from FL Studio, every sprite is modelled from scratch in `design/blender`, and the icons are original line drawings. No proprietary DAW source, assets, icons, fonts or pixel-for-pixel layouts, and no feeding DAW screenshots to image models to clone a look. Reference screenshots stay out of the repository.
- Music only. No theme "modes"; one dark theme for v1. A light theme is not planned.
- State is never colour alone. Lit versus unlit, a ring for solo, a glyph for record, a lit slot on a lit step.
- The UI shows playing or recording only after the engine confirms it.

## Decisions made by the founder (2026-11-29)

| Question | Decision |
|---|---|
| Overall direction | More FL Studio, with a trap producer's look. The first draft's step sequencer read as EDM |
| Which FL Studio | **FL Studio 12.** Look closely at it, the channel rack above all, which "should have a video game like feel" |
| Rendered assets | Render in Blender wherever it makes the OS more attractive ("example faders"), and take advantage of the RTX 5070 for whatever looks better rendered. This replaces the earlier "vector knobs" answer: knob bodies are now rendered, with a vector pointer and arc |
| Seeds | Anything you drag out of the browser |
| Top-bar knobs | Master, Monitor, Swing and three macros for now, with more controls in the bar in the manner of FL Studio |
| The block on the right of the sketch | The mixer |
| Mute | A light, as in FL Studio: lit is on, unlit is muted. The same light in the channel rack, the playlist and the mixer. No blue or orange mute button |
| Solo | **Right-click the light** |
| Depth of the renders | "The shades look more grey than black and the brown looks a bit washed"; he prefers the contours and shading of the vector drawing but the realism of the render. Draft 4: unlit steps, knob bodies and transport buttons are near black, the bronze is richer, and every rendered cap has a black outline, a light top edge and a dark lip |
| Logo | Take the XynPrize logo, "cut the Prize and add a cool .OS to it". Done in [07](07-brand.md): his X-y stroke and n are traced, the .OS is drawn to match, and the dot is the accent amber. Of the two tail lengths shown to him he chose the one shortened to the new word |
| Boot screen picture | The hand and coins, in 3D ("go 3d that would be sick"), with "something fresh" in the redrawing, but "the original has some detail we dont want to lose". [09](09-hand-and-coins.md) traces his picture shape for shape and offers a second colouring in the interface's slate, bronze, silver and gold. He chose that colouring for the boot screen; his neon original is kept. On 2026-11-29 he chose the 3D hand and coins as the next piece to build, and [10](10-hand-relief.md) is its first draft. The boot sequence made from it is [11](11-boot-sequence.md), a preview. After its first clip (2026-11-30) he asked for one change, "having the hand swing more naturally and wider/ side to side, to give it a more human feel almost as if the hand is showcasing or showing off the coins", and the second draft swings the hand from the wrist |
| Strip extras | Asked which of FL Studio's extra strip controls he uses (invert phase, swap left and right, stereo separation, all effects off), he answered "all of them". All four are on the mixer strip, on the wide strip and in the track panel: a separation knob under pan, phase and swap keys above the fader, an `FX` key beside arm. See [08](08-tracks.md#the-four-strip-extras) |
| Piano roll | Must be clean |
| Tools | Draw, paint, delete, mute, slip, slice, select, zoom and audition, as in FL Studio |

## Still open

1. **"Video game like feel."** Draft 3 reads this as: controls are chunky objects you press (rounded caps in sockets, bevelled buttons with a lip, a slot that lights on a lit step), matte like FL Studio 12, with no glow except the small lights. If it should go further (movement, sound, bolder colour), say how.
2. **Playing-step indicator.** Draft 2 underlined the step that is playing. FL Studio 12's rack shows nothing of the kind in the reference shots, so draft 3 removes it. It is easy to bring back.
3. **What else belongs in the top bar.** It has seven knobs, pattern/song, transport, tempo and tap, position, pattern selector, snap, window toggles, recording options, a scope and peak meter, CPU, memory and xruns. Say what is missing or unwanted.
4. **Record arm** stays as a small button with a red dot at the foot of each mixer strip. It is needed for recording vocals and guitar.
5. **Steps are silver and gold** on black slate and dark bronze groups. This is the "trap" palette. FL Studio 12 uses grey and red-brown groups with a pale blue lit step; ours is one token edit and one re-render away from any other pair. The **fader cap is satin metal**, the one light cap in the system, so a fader's position reads against its dark slot; a black cap was tried and was harder to read.
6. **Label typeface.** Names on buttons, tags and strips use Barlow Semi Condensed, a narrow bold face in the spirit of FL Studio 12's labels. Its nixpkgs attribute still has to be checked before it is packaged.
7. **Right-click on the light** used to open a menu in draft 2. With solo on right-click, the menu (rename, colour, route) moves to right-click on the name.
8. **The logo** has three open points of its own: its licence, the original typeface and how the name is spelled in text. They are listed in [07](07-brand.md#still-open).
9. **Tracks and the mixer.** The founder asked whether the playlist's tracks line up with the mixer and where a plug-in goes on a track, then sent three FL Studio mixer pictures. [08](08-tracks.md) is the proposal that answers him. He has not accepted it yet. He has answered one of its open points: all four of FL Studio's extra strip controls go on the strip, and they are drawn. Three choices inside them are his to confirm: which way the separation knob turns, the output label leaving the slim strip to make room, and the `FX` key being lit while effects run.
10. **Window names.** The SoundCraft review (PR 34) points out that "Channel rack" and "Playlist" are FL Studio's names and suggests Xyn names in the interface. The mockups still say Channel rack and Playlist. The names are the founder's to choose.
11. **The hand and coins** has three open points of its own, the first being its licence. They are listed in [09](09-hand-and-coins.md#still-open).
12. **The hand and coins in 3D.** The camera, the lights, the finishes and the depth of the relief are a first proposal for the founder to accept or change. A coin that lifts or turns needs artwork the drawing does not have. See [10](10-hand-relief.md#still-open).
13. **The boot sequence.** How it looks and how long each part lasts are a proposal for the founder to accept or change, and so is the swing of the hand he asked for: whether it is wide enough and reads as a hand showing its coins. Its final clip, rendered on the RTX 5070, is now wired into the OS as the boot splash, Plasma's splash and the login screen ([13](13-os-look.md)), pending the VM test. See [11](11-boot-sequence.md#still-open).
