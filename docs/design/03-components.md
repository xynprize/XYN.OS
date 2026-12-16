# 03 — Components

Each component lists anatomy, states and behaviour. Sizes and colours refer to [tokens](02-tokens.md). The picture for all of them is [`components.png`](../../design/preview/components.png); it shows every rendered part next to its vector fallback.

Shared states for every interactive control: **rest**, **hover** (`bg.hover`), **pressed** (the face moves down 1 px and darkens, the lip disappears), **focus** (2 px violet ring, 1 px offset), **disabled** (muted text, no bevel), **pending** (dim amber until the engine confirms).

Two build rules carry the look:

- **Raised** (anything you press): face colour, a translucent light edge on top, a 2 px dark lip at the bottom, a 1 px dark outline.
- **Sunk** (anything that shows a value): the well colour, a dark inner shadow at the top, a 1 px dark outline.

## Mute light

The one on/off control for a channel, a playlist track and a mixer strip.

| State | Looks like | Also |
|---|---|---|
| On | Lit green with a soft glow | Name in primary text |
| Muted | Dark lens | Name dims; the button, tag or strip loses its colour; clips go grey; the strip's meter stops |
| Solo | Lit yellow with an outer ring | Every other light goes out |

- **Click toggles. Right-click solos**, and right-click again restores what was lit before. `M` toggles and `S` solos the selected item from the keyboard.
- 8 px drawn, 20 px hit area. Rendered as a small domed lens in a dark bezel (`leds@3x.png`: off, on, solo, record); the glow is added by the interface.
- The same object everywhere: muting a channel in the rack mutes its strip and dims its playlist clips, because they are one track.

## Knob

- **Anatomy:** value arc track (`bg.well`), value arc (amber), body, pointer line (`text.primary`), optional label under it (micro, uppercase) and mono readout.
- **Body:** from 24 px up it is the rendered `knob_body@3x.png`, a black satin knob with a thin light rim, a black outline and a shadow below. The body has no pointer of its own, so one picture serves every value and every size; the pointer and the arc are vectors drawn on top and stay sharp. At 16 px the whole knob is vector, because a rendered body that small is only a blur.
- **Sizes:** 16 for rack rows and for insert mix, send level and stereo separation in the mixer; 24 for the top bar and strip pan; 32 for plugin parameters; 48 for a hero control.
- **Sweep:** 270°, minimum at 7 o'clock. **Bipolar** knobs (pan, pitch) draw the arc from 12 o'clock in violet so pan is never mistaken for level. Stereo separation is bipolar too and draws its arc in blue (`state.info`), so the two knobs on a strip differ in size, place and colour.
- **Behaviour:** drag vertically, 200 px for full range; Shift for fine; double-click or Alt-click resets; scroll wheel steps 1%; Enter to type a value. The readout appears in the hint line while dragging.
- A fully rendered knob with its own pointer (a 64-frame filmstrip) is still available from `knob_filmstrip.py` for plugin faceplates.

## Editing tools

One palette, identical in the playlist and the piano roll. The palette is a sunk tray; the current tool is a raised amber key.

| Tool | Key | Does |
|---|---|---|
| Draw | P | Click places one item; drag moves it |
| Paint | B | Drag places a run of items end to end |
| Delete | D | Click or drag removes. Right-click also deletes with any tool |
| Mute | T | Click silences a clip or note without removing it |
| Slip | S | Drag moves the content inside a clip without moving its edges |
| Slice | C | Drag a line across clips or notes to cut them |
| Select | E | Drag a box; Ctrl-drag does this from any tool |
| Zoom | Z | Drag a box to zoom into it |
| Audition | Y | Click and hold to hear from that point |

The letters are the ones FL Studio users already have in their hands. The icons are our own line drawings. The hint line names the tool and what the next click will do.

## Step button

The part the founder cares about most. It should feel like a button on a drum machine, not a cell in a table.

- **Shape:** 14 × 24 rounded cap (radius 4) standing in a black socket, with a small window near the top. Buttons are 4 px apart and evenly spaced. Groups of four alternate between black slate and dark bronze, so beats are counted by colour.
- **Unlit:** `step.offA` or `offB`, near black, with the window a dim lens. **Lit:** silver (`onA`) or gold (`onB`), and the window turns white, so lit and unlit differ in shape as well as colour. **Soft** (velocity under 50%): `softA` or `softB`, with the window dark against the cap.
- **Rendered:** `steps@3x.png` holds the six states. Satin plastic with a thin light edge along the top, a face that is slightly lighter above than below, a dark lip, a black outline exactly one pixel wide and a short hard shadow underneath. The founder asked for the contours of the vector drawing with the realism of the render; this is that.
- **Pressed:** the cap sinks 1 px while the pointer is down, then lights.
- **Behaviour:** click lights; right-click clears; drag paints or clears a run. Alt-drag sets velocity. The graph button in the rack title bar opens per-step velocity, pan and pitch lanes under the selected channel.
- There is no playing-position marker in this draft; see [still open](README.md#still-open).

## Channel rack

![Channel rack close-up](../../design/preview/rack.png)

A grey tool window. Each row is 30 high:

`light · pan · level · track number · channel button · select slot · sixteen steps or a note preview`

- **Light:** see Mute light.
- **Pan and level:** 16 px knobs; pan is bipolar.
- **Track number:** in a small sunk display. It is the number of the same track's playlist row and mixer strip, because a channel, its row and its strip are one track ([08](08-tracks.md)). There is nothing to route.
- **Channel button:** 140 × 22, raised, filled with the channel's dim colour, name centred in the label face. A channel with no colour yet is `bg.control` grey. Click opens the instrument; drag reorders; right-click offers piano roll, rename, colour and routing.
- **Select slot:** a thin sunk slot that fills violet when the channel is selected. The selected channel's button also takes a violet outline.
- **Steps or preview:** a channel with only steps shows the buttons. A channel with piano-roll notes shows a miniature of those notes in a sunk display; clicking it opens the piano roll.
- **Title bar:** window menu, channel filter ("All"), title, a Swing slider, and the step view and graph view toggles.
- **Foot:** a `+` button under the channel buttons, and a scroll bar under the steps for patterns longer than sixteen. Dropping a seed on the rack adds a channel.
- A muted row keeps its place and its steps; its light is dark and its button loses its colour.

## Mixer strip

![Mixer close-up](../../design/preview/mixer.png)

A grey tool window. The strips are the playlist's tracks in the playlist's order. The whole mixer, its docks, the receive keys and the track panel are specified in [08 Tracks](08-tracks.md#the-mixer); this is the strip as a part.

**Slim** (36 wide, default), top to bottom: folder band · number · colour cap · name written upward in the label face · light · pan knob (24, rendered) · separation knob (16) · invert phase and swap keys · a sunk slot holding the fader and a stereo meter · level in dB · record-arm and effects keys · receive key.

- The selected strip is a lighter grey with a violet outline, its number is dark on violet, and the panel to the right of the strips shows **its** input, inserts, sends, EQ, stereo line, output and latency.
- Every strip has the same rows at the same heights. A row or a key a strip has no use for (arm on a bus, receive on a track) is left empty, so each row reads straight across the mixer.
- **Whole pixels.** The first pixel of a strip is its bevel and the last its border, so its face is 34 wide (82 on a wide strip). Every part is centred on that even width and so starts on a whole pixel, which leaves nothing to a renderer's rounding. On a face 35 wide the two bars of a meter came to 3.5 px each, and the browser drew them 4 and 3 wide.
- **Strip keys** are 14 square on a slim strip, two to a row, their outer edges in line with the fader slot's. Rendered, a key is a black satin cap in a socket from `strip_keys@3x.png` (up, down, on, armed and off, at 14 and again at 16), and its mark is drawn on top. A key's size includes its socket, so a rendered key covers exactly the box of the vector key.
  - **Invert phase** (a circle with a stroke through it) and **swap left and right** (two opposed arrows) sit above the fader. Each is a raised key that fills amber while it is on.
  - **Record arm:** a raised key with a dark red dot, below the fader at the left; armed, the whole key is red. Audio and instrument tracks only.
  - **Effects** (`FX`), beside arm: its letters are lit green while the track's plug-ins run. Off, it is a dark socket with the letters struck through, and every plug-in of the track is drawn held wherever it is listed.
- **Separation:** the small knob under pan. Middle: as it is. Right: the sides merge towards mono. Left: wider.
- **Receive key:** a sunk socket on a bus, a return and the master; a raised amber key where the selected track plays in; with a 16 px level knob beside it where it does so through a send. Rendered, these are the `off` and the `on` cell of the strip keys.
- **EQ handles** in the track panel mark the bands on the curve: beads of 6 px in the band's colour, from `eq_handles@3x.png` (amber, violet and blue, and grey for a band that is switched off). A handle is a glossy bead with no bezel, so it is not taken for a light.
- **Wide** (84 wide) is the console view for tracking and mixdown: four insert slots and two sends on the strip, as the same keys the playlist uses; one row with the light, pan and separation; one row with arm and effects at the left and phase and swap at the right (16 square); the output as a named field; and a name plate in the track colour at the foot. Same light, same fader.
- What each of the four extras does, and what the engine still lacks for them, is in [08 Tracks](08-tracks.md#the-four-strip-extras).

## Fader and meter

- **Fader cap:** rendered (`fader_cap@3x.png`), 18 × 28: a satin metal cap with two finger ridges and an index line across the middle in `color.cap.index`, casting a shadow into the slot. It is the one light-coloured cap in the system, so the fader position reads at a glance.
- **Slot:** 4 px wide, in a sunk dark panel, with an amber fill from the bottom to the cap. 0 dB at 75% of travel, +6 at the top. Double-click resets; Shift for fine; the level field is editable.
- **Meter:** two 4 px bars the height of the fader travel, 0 dB full scale at the top and 60 below at the foot. Green below −12, yellow to −3, amber to 0. A 1 px peak line holds 1.5 s; a red clip block latches until clicked. The number under a strip is its fader level; the selected meter in the mixer's left dock carries the scale and shows the selected strip's peak as a number.
- The output meter in the top bar is the same thing laid on its side, next to a scope.

## Playlist

- **Picker** (132 wide): everything you can paint, grouped as Patterns, Audio and Automation, each row with its colour and an icon for its kind. The selected row is what Draw and Paint place.
- **Track header** (380 wide by default, the full height of the row): a tag filled with the track's dim colour, holding its number, name, light, arm and monitor (the strip's own 14 px keys), then the track's INSERTS and SENDS as slots, and I/O when switched on. It is specified in [08 Tracks](08-tracks.md#the-playlist-track-header). Rows are 36 high by default. There are no unused rows: under the last track is the place where a new one starts.
- **Ruler:** bar numbers, a violet bar for the loop range, and coloured section markers (Intro, Hook, Verse).
- **Grid:** dark bar lines, fainter beat lines, alternate four-bar blocks slightly lighter.
- **Clip:** name bar in the full track colour with dark text; body in the dim colour, slightly see-through so the grid shows; notes, hits, waveform or automation curve drawn in the full colour. Selected: 2 px light outline. Muted: grey name bar and body.
- **Part:** one track's share of a pattern that plays several tracks. The pattern's block, with its name, is on the folder row; each part under it has no name bar, only a line in its track colour along the top. A proposal; see [08](08-tracks.md#patterns-that-play-several-tracks).
- **Playhead:** a 1 px amber line through ruler and lanes.

## Browser

- Tabs across the top: All, Seeds, Plugins, Project, Recall. The open tab has an amber underline.
- A search field, then a tree with 22 px rows. **Icons are coloured by kind** so the eye sorts the list before reading it: folders amber, sounds green, patterns blue, plugin presets violet, channel strips orange, Recall captures pink. The selected row uses `select.fill`.
- An info panel at the bottom shows the selected seed: waveform, name, length, sample rate, bit depth, detected root note and location.
- Click auditions through the preview bus; drag drops onto the rack (new channel), the playlist (audio clip), a channel button (replace sample) or an insert slot (plugin or preset).

## Top bar

Two rows.

1. **Menu and hint row (24, dark):** logo, menus in the label face, the hint line in a sunk display, then the audio preset and device, then the project file name.
2. **Transport row (40, grey):** seven knobs (Master, Monitor, Pitch, Swing, three macros) · a bay with the Pattern/Song switch and Play, Stop, Record · tempo display and Tap · position display with a bars or minutes switch · pattern selector and `+` · snap · window toggles (browser, playlist, piano roll, rack, mixer; lit when open) · recording options (metronome, count-in, wait for input, overdub, loop record) · output scope and peak meter · CPU, memory and xruns.

- **Transport buttons** are rendered caps (`buttons@3x.png`: up, down, playing, recording) with a vector icon on top. At rest the cap is black satin. Play is a green cap only while the engine reports playing; Record is a red cap only while it is recording.
- **Displays** (tempo, position, pattern, meters) are sunk wells with mono digits. **Bays** are shallow sunk trays that group buttons.
- An xrun count above zero turns yellow and stays until clicked.

## Buttons, fields, menus

- Button: 24 high, radius 4, raised, 12 px label face. One **primary** (amber, dark text) per dialog at most.
- Field and dropdown: sunk; mono for numbers; a small triangle marks a dropdown.
- Menus and tooltips: `bg.overlay`, dark outline, floating shadow, 22 px rows.

## Not designed yet

Automation editing, Session grid, Patch graph, Lab and Recall views, the instrument and sampler window, the plugin picker, sidechain routing, plain folders, and dialogs. They should be built from the parts above; each needs its own pass.
