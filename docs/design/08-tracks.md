# 08 — Tracks: one track in the playlist, the rack and the mixer

**Status:** proposed, first draft (2026-11-29). It answers two questions from the founder: do the tracks on the left of the playlist line up with the mixer, and where does a plug-in go on a track in the playlist. The mixer part was then redrawn against the three FL Studio mixer pictures he sent as references, and the four strip controls he asked to keep from them (invert phase, swap left and right, stereo separation, all effects off) were added the same day. Nothing here is implemented in a shell; the pictures are HTML mockups.

![Playlist tracks](../../design/preview/tracks.png)

## The short answer

- **Yes, they line up.** A playlist row, a channel rack row and a mixer strip are one track. The seventh row of the playlist is the strip numbered 7, with the same name, colour and light.
- **Plug-ins go on the track where it is arranged.** Every playlist row has an INSERTS column beside its name. Drop a plug-in there. The same list is in the mixer.

This follows [03 DAW](../03-daw.md), where a track is a "universal REAPER-like identity" and the "UI may present an FL-style channel and an automatically linked mixer strip, but both reference same track by default". There is no separate step of routing a channel to a mixer track.

## One track, every view

| Shared by every view | How |
|---|---|
| Number | `1, 2, 3 …` for instrument and audio tracks, `B1 …` for buses, `R1 …` for returns, `M` for the master. It is the track's place in the playlist, so it changes when tracks are reordered |
| Name and colour | One name, one of the twelve track colours |
| Light | Lit is on, dark is muted, yellow with a ring is solo. Muting in one view mutes in all |
| Order | Top to bottom in the playlist is left to right in the mixer and top to bottom in the rack |
| Selection | Selecting the 808 anywhere selects its row, its strip and its rack row |
| Plug-ins and sends | One list each, shown in the playlist row, in the mixer panel and on a wide strip |

- **No spare strips.** A track and its strip are made together. The mixer ends in a `+`, and so does the playlist.
- **The master** is the last row of the playlist and the first strip of the mixer.
- **Returns** (the Reverb and Delay that sends feed) sit after the tracks in the playlist and in their own dock at the right of the mixer.
- The channel rack shows the tracks that have an instrument. Its small number box is the track number; it used to be described as "the mixer track this channel feeds", which no longer applies.

## A bus is a folder

`B1 Drums` is a bus, and in the playlist it is also the folder of the six tracks that play into it.

- Its children are indented under it, with a band in the bus colour down their left edge. In the mixer the same band runs along the top of the bus and of each strip that feeds it.
- The arrow on the bus row folds the children away.
- Dragging a track into the folder routes it to the bus. Routing a track to the bus moves it into the folder. They are one fact.
- The spec keeps folders "separate from audio routing unless explicitly linked". This is the linked kind. A plain folder that only groups rows and carries no sound is not designed yet.

## The playlist track header

Left to right: **tag** (140) · **INSERTS** (160) · **SENDS** (80) · **I/O** (76). INSERTS and SENDS show by default, I/O is one click away. The three switches are in the playlist title bar, next to the row height.

| Part | What it holds |
|---|---|
| Tag | Filled with the track's colour. Number in a sunk box, name, light, a thin level meter at the right edge. Audio and instrument tracks also have **arm** (red when armed) and **monitor** (amber when you hear the input), both the strip's own key, 14 square. A folder has its fold arrow |
| Insert slot | A raised key: a light, then the plug-in's name. Two slots to a line, read left to right and then down |
| Next free slot | A sunk socket with a `+` |
| Send | The return's colour, its name and the level in dB. One to a line |
| I/O | Where the sound comes from, over where it goes: an instrument or a hardware input, then a bus or the master |

### What you do with a slot

| You do | It does | Asks the engine for |
|---|---|---|
| Drop a plug-in or preset from the browser on the `+`, or anywhere in the column | Adds it at the end of the chain | `fx.add` with no `slot` |
| Drop it on an existing slot | Inserts it before that slot | `fx.add` with `slot` |
| Click the name | Opens the plug-in's own window | no call exists yet; see the gaps below |
| Click the light | Bypasses it. It keeps its place | `fx.bypass` |
| Drag a slot to another place in the chain | Reorders it | `fx.move` |
| Select a slot, press Delete | Removes it | `fx.remove` |
| Click the `+` of SENDS, pick a bus | Adds a send, after the fader, at 0 dB | `send.add` |
| Drag the number on a send | Sets its level | `send.set` with `gainDb` |
| Right-click a send, "Before the fader" | Takes the send before the fader; the key shows `PRE` | `send.set` with `tap` |
| Click arm | Arms the track for recording | `track.set` with `arm` |
| Pick an output in I/O | Plays the track into that bus, and moves its row into that folder | `route.connect`, `route.disconnect` |

Until the engine answers, the slot is **pending**: dim amber with three dots, never drawn as done. If the engine refuses, the slot is outlined red with a mark and the hint line says why. No dialog opens.

Engine slot numbers start at 0; the interface and the DSL count from 1, as [03 DAW](../03-daw.md) requires.

### Row heights

| Row | High | Inserts shown | Sends shown |
|---|---|---|---|
| Mini | 20 | Lights only, up to eight | Up to four, as colour marks |
| Small (default) | 36 | Four | Two |
| Medium | 56 | Six | Three |
| Large | 96 | Ten | Five |

- A chain longer than the row ends in a `+3` key that opens the whole list.
- A chain that exactly fills the row shows every plug-in and has no `+`. Dropping on the column still adds to the end.
- The title bar sets the height of every row. Dragging the lower edge of one row sets just that row. Heights should be saved with the project, which the SoundCraft review also asks for.

### Slot states

Active (light on) · bypassed (light out, name dimmed) · pending (dim amber, three dots) · failed (red outline and a mark) · held (name struck through, the light kept but dimmed) · selected (violet outline) · empty (sunk socket, `+`) · drop target (dashed violet) · more (`+3`). Each differs in shape or mark as well as colour.

**Held** is not a state of one plug-in. It means the track's effects key is off on its mixer strip ([below](#the-four-strip-extras)), so every plug-in of the track is drawn held at once, and each keeps its own state underneath: a bypassed plug-in that is held shows a dark light and a struck name.

## The mixer

![Mixer close-up](../../design/preview/mixer.png)

Left to right: the **left dock** (selected meter, master) · the **tracks** in playlist order, ending in `+` · the **right dock** (returns) · the **track panel**. When the window is narrower than its strips, the tracks scroll and the two docks stay where they are.

**Slim strip** (36 wide, 362 high), top to bottom. Every strip has the same rows, so a row reads straight across the mixer; a row or a key a strip has no use for is left empty.

| Row | Notes |
|---|---|
| Folder band | 3 high, the bus colour, over a bus and every strip that feeds it |
| Number | The row of numbers along the top of the mixer. The selected strip's number is dark on violet |
| Colour | 4 high, the track colour |
| Name | Written upward in the label face |
| Light | Mute and solo, as everywhere |
| Pan | 24, the rendered knob body, violet arc from the centre |
| Separation | 16, blue arc from the centre. See [the four strip extras](#the-four-strip-extras) |
| Phase and swap | Two keys, 14 square: invert phase at the left, swap left and right at the right |
| Fader and meter | In one sunk slot. See [Fader and meter](03-components.md#fader-and-meter) |
| Level | The fader's position in dB |
| Arm and effects | Two keys, 14 square: arm at the left (audio and instrument tracks only; its place stays empty on the others), the effects key at the right |
| Receive | Buses, returns and the master only. See below |

A slim strip no longer writes where it plays to (`M`, `B1`, `1-2`). That row repeated what the folder band and the lit receive key already show, and it is what made room for the four extras at 1080p. The wide strip and the panel still name the output.

### The four strip extras

The founder asked for all four of FL Studio's small strip controls. Their places and looks are ours.

| Control | Where on the strip | What it does | What you see |
|---|---|---|---|
| **Stereo separation** | A small knob under pan | In the middle the sound is as it was. Turned right, the left and right sides are merged, and full right is mono. Turned left, they are pulled further apart | A blue arc from the middle. The panel says it in words: `0%`, `40% wider`, `60% merged`, `Mono` |
| **Invert phase** | The left key above the fader, a circle with a stroke through it | Inverts both channels of the strip | The key fills amber while it is on |
| **Swap left and right** | The right key above the fader, two opposed arrows | Exchanges the two channels | The key fills amber while it is on |
| **Effects** | The `FX` key below the fader, beside arm | Off, every plug-in of the track is held at once. Each keeps its own bypass state, so switching back on restores the chain exactly. Sends are not effects and are not touched | Lit letters while the plug-ins run. Off, the key is a dark socket with the letters struck through, the light on the panel's INSERTS heading goes out, and every slot of the track is drawn **held** in the playlist, on a wide strip and in the panel |

- **Lit means running**, as with the mute light and the light on a slot. So a mixer in its normal state shows a row of lit `FX` keys, and the one that is dark stands out. The two keys above the fader work the other way round, because their normal state is off: they are amber only while the strip is inverted or swapped.
- The knob resets with a double-click like every knob. The three keys are plain toggles. All four belong to the track and should be saved with the project.
- **Hit areas.** The keys are 14 px drawn. Two share a slim strip's 36 px, so each has an 18 by 18 target, 2 short of the 20 the tokens ask for. On a wide strip they are 16 drawn with an 18 by 20 target. This is a stated exception in [02 Tokens](02-tokens.md#space-shape-size), not an oversight.
- Nothing in the engine holds any of the four yet; see [what the engine cannot hold](#what-the-engine-cannot-hold-yet).

**Receive key.** It answers "where does the selected track go". It is a sunk socket on every strip that can take a send. It becomes a raised amber key on the strip the selected track plays into, and on every return the selected track sends to; a send also has its **level knob** beside the key. Click a socket to send the selected track there. Right-click a lit key for "play only into this bus", before or after the fader, and remove.

**Selected meter.** The first column of the left dock. It carries the scale that every meter in the row shares (0 at the top, then 6, 12, 24, 36 and 48 dB below full scale; the foot is 60 below), two wider bars for the selected strip, and its peak as a number. The `POST` key above it is the meter tap for the whole mixer, after or before the fader, which [03 DAW](../03-daw.md) asks for.

**Track panel** (196 wide), for the selected track: input · the insert list, numbered from 1, each line with its light and a mix knob, under a heading whose light is the strip's effects key (it goes out and the heading says `ALL OFF` when the effects are off) · `+ Plug-in or preset` · the send list with the return's number, name, before or after the fader, level and its knob · `+ Send` · the strip EQ · the stereo line: invert phase, swap left and right, the separation in words and its knob · output · latency (from `mixer.latency`). A button in the title bar hides the panel.

**Wide strip** (84 wide, 412 high), the console view for tracking and mixdown: the first four inserts and two sends are on the strip as the same keys the playlist uses, 75 wide like the narrower of the playlist's two slot columns, so a name that fits in the playlist fits on the strip. Under them one row holds the light, pan and separation, and the next holds arm and effects at the left and phase and swap at the right. Then the fader, the level, the output as a named field, the receive key, and the name on a plate in the track colour at the foot.

## From the three FL Studio mixer references

The references were used for structure and behaviour. Nothing was traced, sampled or measured from them, the pictures are not in the repository, and every part is drawn from our own tokens and sprites, as [AGENTS.md](../../AGENTS.md) requires.

| In the references | Here |
|---|---|
| A row of track numbers along the top, the selected one marked | Taken. The selected number is violet |
| A left dock with a large meter for the current track and the master; a right dock | Taken. The docks stay put while the tracks scroll. The right dock holds the returns |
| A dB scale beside the large meter | Taken, as the scale for every meter in the row |
| A row of arrows at the foot: lit where the selected track is routed, click to send, a knob for the send level | Taken as the receive key |
| A side panel for the selected track: input, a slot list with an on light and a mix knob, an EQ, latency, output | Taken, plus the send list. Slots are a list that grows, not a fixed ten |
| A layout menu and a button that shows or hides the panel | Taken: Slim or Wide, and the panel button |
| Record arm on every strip | Kept, on audio and instrument tracks |
| Numbered insert tracks that are there whether used or not (in FL Studio a channel is routed to one by number) | **Not taken.** The spec asks for one track, not three identities. A strip exists because its track does |
| Cables drawn between strips for sends and sidechains | **Not taken.** The lit keys say the same thing without lines across the faders |
| Invert phase, swap left and right, stereo separation and an all-effects-off switch on every strip | **Taken, all four,** on the founder's word ("all of them", 2026-11-29). See [the four strip extras](#the-four-strip-extras). The spec does not list them and the engine has nothing to hold them yet |
| A latency clock on every strip | **Not taken.** The panel shows the selected track's latency as a number |

## Patterns that play several tracks

The layout picture draws the spec's pattern, a "named reusable multi-track event collection":

- `Pattern 1 · Drums` is one block on the Drums folder row, with a line of marks for each drum in it.
- Under it, the Kick, Clap, Open hat and Snare rows each show their own part of that block, with no name bar. The marks are the same steps the channel rack shows for that drum.
- Hat and Perc are not in that pattern. They have patterns of their own (`Hats A`, `Hats roll`, `Perc`) on their own rows.
- Proposed rule for the rack: each rack row shows the pattern that is selected on its track, and choosing a pattern that spans several tracks switches every row that has a part in it.

This is a proposal, not a decision. See the first gap below.

## What the engine cannot hold yet

The interface above draws these, and the control API on `main` (read 2026-11-29, `crates/xyn-protocol`) has no call or field for them. None is invented here; each needs the backend's owner.

1. **Patterns across tracks.** A protocol pattern is one row of steps or notes, placed on one track. Grouping several into one block, and the folder-row summary, have nowhere to live.
2. **Mute, solo, pan and input monitor** on a track. `track.set` sets `arm` and `gainDb` and nothing else about the strip.
3. **Colour, display order, row height and the fold state** of a track. The service keeps tracks sorted by id.
4. **Bus or return.** Both are made with `bus.create`. The interface needs to know which dock a bus belongs in, or must work it out from the routing.
5. **Meter levels.** `crates/xyn-meter` measures peak, RMS, true peak and loudness, but no call or event carries a level to the interface. The meter tap (before or after the fader) is in the same position.
6. **The main output of a track.** `route.connect` joins one channel to one channel. Whether a track routed to a bus still plays into the master is the engine's to define.
7. **Moving or copying a plug-in to another track with its settings.** There is `fx.add` and `fx.remove`, and `track.clone` for a whole track. A move built from those could only copy the parameters one by one and would lose anything a plug-in keeps to itself. Dragging a slot onto another track is therefore not offered yet, although the spec asks for copy.
8. **A mix knob per insert, and the strip EQ.** Drawn in the track panel, with no engine parameter behind either.
9. **Opening a plug-in's own window.** There is no call for it. Its parameters can be listed and set (`fx.parameters`, `fx.setParamValue`), so a plain panel of knobs is possible today, the plug-in's own face is not.
10. **Sidechain.** The API has it (`route.connect` to a sidechain input). The interface for it is not drawn.
11. **Invert phase, swap left and right, stereo separation and the effects switch** of a track. `track.set` has a field for none of them, and `fx.bypass` switches one plug-in. Asked of the backend: a phase flag that inverts both channels; a swap flag; a separation amount from -1 to 1 (proposed meaning: the difference between the two sides is multiplied by 1 minus the amount, so 1 is mono, 0 is untouched and -1 is twice as wide); and one switch that holds every insert of a track without changing any insert's own bypass flag. Where the four sit in the strip's signal path, before or after the inserts, pan and the fader, is the engine's to define. Until then the interface would draw each as pending.

## Smaller screens

- Below 1600 wide the playlist opens with INSERTS only; SENDS and I/O stay one click away. Mini rows show the whole chain as lights in 20 px.
- At 1366 × 768 the mixer is docked along the bottom, as [04 Layout](04-layout.md#sizes-to-support) already says. Its docks stay, the tracks scroll, and the track panel is the first thing to close.

## Evidence

- `node design/preview/check.js` passes, 38 checks. It opens the rendered pages and compares what is on them: the fifteen playlist rows and the fifteen mixer strips carry the same numbers, names, colours, lights, selection and arm state in the same order; each of the eight rack rows matches its playlist row; the selected track's inserts and sends are the same list in the playlist row and in the mixer panel; the lit receive keys are the selected track's output and sends and nothing else; no strip, slot or send name is cut off, on the layout, the tracks close-up or the component sheet; track 7 has one plug-in list in its playlist row, its wide strip and its panel; a strip, a wide strip and the track panel are one size on every page that draws them; the rack and mixer windows hide no track row, do not overlap and stay inside the work area; and the top bar and the playlist title bar fit 1920.
- The check can fail: seven faults were put into the loaded page one at a time (a narrower column, a long name, two strips swapped, the mixer moved up, a rack light put out, the rack moved under the mixer, an extra line in the panel) and each changed the reading it should.
- Checks 21 to 23 exist because the first twenty read only the layout and the mixer close-up, and two faults got past them onto the tracks close-up: "Compressor" was cut off on the wide strip, which was 76 wide, and a caption style of that page pushed the colour cap of its strips down by 6. Both are fixed (the wide strip is 84, the caption has its own class). Putting each fault back makes its check fail, and so do six more put into the loaded page (a long name in the panel and on the wide plate, a slot removed from the wide strip, the panel in another order, another plug-in in the row, a wider panel on one page).
- Checks 24 and 25 exist because a reviewer found the playlist's level meters ending in yellow and amber at any level. A meter's colours are laid over its scale from the foot in pixels, and the playlist stretched its meters to the height of the tag while giving the colours as a share of the bar. The playlist now builds each meter at the height of its tag. On all four pages a meter has to turn yellow at 80% of its scale and amber at 95%, which is 12 and 3 dB below the top of a 60 dB scale, and a playlist meter has to fill its tag: 220 meters, 60 of them in a playlist. Both checks read what the page draws. The styles as they were before failed the first one for every playlist meter, 58 at the time, and five more faults put into copies each fail one of the two (a pixel too few in the script, a tag space changed in the styles only, the old override put back, a wrong threshold on every meter, and colours painted in a way the check cannot read).
- Eleven checks came with the four strip extras. Every strip has an effects key, a separation knob and both stereo keys. The tracks whose effects key is off are exactly the tracks whose plug-ins are held in the playlist, and all of their plug-ins are. With the 808, Vox and Melody selected in turn, the strip and the panel say the same about phase, swap, effects and separation, and the panel holds its insert lines only when the effects are off. Track 7 says the same on its slim strip, its wide strip and its panel. A wide strip holds its slots exactly when its effects key is off. Every separation readout says where its own knob points, and each of its four forms is drawn somewhere. Every slim strip (72 on four pages) and every wide strip (4) has its parts in the same places. Every part of a strip and of the panel starts and ends on a whole pixel, and a strip's meter bars are 4 wide as their token says. The knob is read from the pointer the page draws, not from the number it was built from.
- Those checks can fail: nineteen faults were put into copies of the mockups one at a time and each failed the check it should. They were a page style reaching into the key row; the strip's face one pixel wider; the fader slot two pixels narrower; a line 15.39 high above the component sheet's strips; the playlist not holding plug-ins, or holding only the first; the panel's phase key, swap key or separation knob not following the track; the readout naming the wrong direction, or saying Mono too early; a strip with no effects key, or no separation knob; a wide strip not holding its slots; the panel not holding its lines, or keeping its INSERTS light lit; a strip's effects key staying lit; the stereo line running over the panel's edge; and an armed strip's keys a pixel lower than the rest.
- Writing them found faults that were already there or were made while drawing the extras, all fixed:
  1. The first name chosen for the strip's key row was already a class of the tracks close-up, whose style cut the second key of every row off on that page only. It was seen on the picture first; the same-places check is there so the next one is not left to the eye.
  2. A strip's face was 35 px wide, so every part centred on it sat on a half pixel and the fader slot left its two meter bars 3.5 px each. At 1x the browser drew the left bar of every strip's meter 4 px wide and the right one 3. The face is now 34 (82 on a wide strip) and both bars are 4.
  3. A line of text 15.39 px high at the top of the component sheet put every part of its strips 0.39 px off the pixel grid. The picture did not show it, because the browser draws such a part on the nearest whole pixel. The line is now 16 high, so the page says what is drawn.
  4. The lights, knobs and keys of the panel's lines, and the lights of the slots, sat on half pixels. The playlist's slots were 75.5 wide; they are now 76 and 75.
  5. Two things were designed but drawn nowhere, so nothing could check them. One was a separation readout between the middle and mono: a planted fault that said Mono too early went unnoticed, and that is how the gap was found. The other was the panel with its effects off, found by reading the pages and not by any check. Both are drawn now (Melody at 40% wider and a sample line at 60% merged; the third mixer in the close-up), and the faults planted in each fail.
- What whole pixels changed in the pictures was measured against the renders of the commit before (`8163e1c`): each part's box was read from the page as it was and as it is, and the two crops were compared pixel by pixel. On the layout and the component sheet, both drawn at 1x, the pan knob and the light of all 24 slim strips are pixel for pixel the same as before: the browser had already put each on a whole pixel, and none was soft. Their meter bars changed, from 4 and 3 px wide to 4 and 4 on all 24. The rule stays so that nothing is left to a renderer's rounding. How the shell's own toolkit rounds a half pixel is not known, because none is chosen yet.
- Two checks came with the rendered small keys and EQ handles (2026-11-30). Every small key on every page has to paint the cell of its own state and its own size from `strip_keys@3x.png`, into a box exactly as large as a cell, so that it is neither the wrong cap nor a stretched one. There are 354 of them: arm, monitor, effects, phase, swap and receive keys. Every EQ handle, 15 of them, has to paint the cell of its band in the same way. The order of the cells is read from the JSON file beside the sheet, and what a key paints is read from the page. Writing the first check found the playlist's arm and monitor keys 16 wide and 14 high, which would have stretched their cap. They are now the strip's own 14 px key.
- Those two can fail: seven faults were put into copies one at a time and each failed the check it should. They were an armed key painting the amber cell; the playlist's keys 16 by 14 again; the playlist's keys painted from the 16 px cells; an effects key that is off painting a cap; the sheet's file reordered under the page; the third band painting the second handle; and a handle's cell painted a pixel small. No page draws a pressed key or the handle of a band that is switched off, so those two cells are checked on the sheet itself ([05](05-asset-pipeline.md#checking-a-sheet-against-its-file)) and not on a page.
- `python3 design/tools/build_tokens.py --check` passes with one new rule: the dark number on the violet of the selected strip is 7.7 to 1.
- **Not** tested: any of this in a real toolkit, with a real engine, with a pointer or a keyboard. The behaviour tables are a specification, not a recording of something working. The rules for small screens are written down, not drawn. The four strip extras have no engine behind them, so nothing about how they sound has been heard.

## Still open

1. **Three choices inside the four strip extras** are the founder's to confirm. (a) The separation knob turns right to merge, as FL Studio's does. Reaper's track width and the Utility device in Ableton Live turn right to widen, so it is the other hand for anyone coming from those. (b) A slim strip no longer writes where it plays to, to make room. (c) The `FX` key is lit while the effects run, like the mute light, and not lit while they are off.
2. **Patterns across tracks** (above) needs the architect as well as the founder, because the protocol has to carry it.
3. **The mix knob on each insert and the strip EQ.** Both are habits from FL Studio that the engine does not have. Keep them and ask the backend for them, or drop them and use plug-ins.
4. **How the DSL names a bus, a return and the master.** The spec writes `mixer[8]` for a strip. Whether `mixer[B1]` and `mixer[M]` are the right spelling belongs to the DSL's owner.
5. **Plain folders, sidechain routing and the Session grid** are not drawn.
