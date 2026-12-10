# 02 — Tokens

The values live in [`design/tokens/xyn.tokens.json`](../../design/tokens/xyn.tokens.json). This page explains them; if the two disagree, the JSON wins. Sizes are logical pixels at scale 1.0 and multiply with the display scale.

![Component sheet](../../design/preview/components.png)

## Colour

### Surfaces

Steel-blue slate. The arrangement is dark; the tool windows that sit on it are a lighter grey.

| Token | Hex | Use |
|---|---|---|
| `color.bg.well` | `#12181D` | Sunk areas: displays, meter troughs, fader slots, value fields, tool palettes, note previews |
| `color.bg.base` | `#1B232A` | Window background, gaps between panels |
| `color.bg.panel` | `#262F38` | Docked panels: browser, pattern picker, the insert rack |
| `color.bg.raised` | `#303B45` | Title bars, the menu row, rulers, the status bar |
| `color.bg.control` | `#3A4651` | Buttons, an uncoloured channel button |
| `color.bg.chassis` | `#454F59` | **Body of the tool windows:** channel rack, mixer strips, transport row |
| `color.bg.hover` | `#4A5864` | Hover fill; the selected mixer strip |
| `color.bg.overlay` | `#2D3842` | Menus, tooltips |

### Edges and text

| Token | Hex | Use |
|---|---|---|
| `color.border.strong` | `#0C1014` | Outline of buttons, step sockets, displays and windows. Dark, so a control looks cut into the surface |
| `color.border.subtle` | `#192026` | Hairline between rows in a list |
| `color.bevel.light` | `#FFFFFF2B` | Translucent light edge along the top inside of anything raised |
| `color.bevel.dark` | `#00000059` | Translucent dark lip along the bottom inside of anything raised |
| `color.border.focus` | `#B09BEE` | 2 px keyboard focus ring |
| `color.text.primary` | `#E9EEF1` | Names, values (11.6:1 on panel, 7.1:1 on the tool-window grey) |
| `color.text.secondary` | `#BEC8CE` | Labels, tree items, hints (8.0:1 on panel, 4.9:1 on the grey) |
| `color.text.muted` | `#95A2AA` | Units, placeholders, muted names (5.2:1 on panel, 3.2:1 on the grey). Never the only carrier of information, and not for labels on the grey |
| `color.text.onAccent` | `#1A1206` | Text on amber, on track colours, on notes and on the violet of a selected strip's number |

A raised control is `bevel.light` on top, `bevel.dark` below (`size.bevel.lip`, 2 px) and a `border.strong` outline. A sunk one is the well colour with a dark inner shadow at the top. Only floating windows cast a shadow onto what is behind them.

### Meaning

| Token | Hex | Means |
|---|---|---|
| `color.accent.base` | `#FF9E3D` | Xyn amber, "active": current tool, playhead, knob arc, fader fill, open tab, primary button |
| `color.accent.hover` / `pressed` / `dim` | `#FFB566` / `#E07F1C` / `#5C3D1C` | Hover; pressed; pending |
| `color.select.base` / `fill` | `#B09BEE` / `#40376A` | "Selected": outline, loop range, focus; selected row fill |
| `color.state.play` | `#3DDC84` | Playing (engine-confirmed); the lit mute light |
| `color.state.record` | `#FF4D5E` | Record arm, recording, error |
| `color.state.solo` | `#FFD23F` | Solo light, warning |
| `color.meter.low` / `mid` / `high` / `clip` | green / yellow / amber / red | Below −12, −12 to −3, −3 to 0, and 0 dBFS or over |

There is no mute colour. Mute is the light going out.

### Step buttons

| Token | Hex | Use |
|---|---|---|
| `color.step.offA` / `offB` | `#1C2228` / `#40230E` | Unlit: black slate group, dark bronze group |
| `color.step.onA` / `onB` | `#DDE6EB` / `#F5BC5A` | Lit: silver, gold (12.7:1 and 8.4:1 against unlit) |
| `color.step.softA` / `softB` | `#7E8B94` / `#A6713A` | Lit at low velocity |
| `color.step.slot` / `slotLit` | `#46525E` / `#FFFFFF` | The small window near the top of the cap. Unlit it is a dim lens: lighter than an unlit cap, darker than a soft one. Lit it is white |

The unlit colours were deepened on 2026-11-29 after the founder found the first renders "more grey than black" and the brown "a bit washed". The generator now requires an unlit step to stand at least 1.5:1 below the tool-window grey.

### Caps

Things you grab or press that are rendered as objects.

| Token | Hex | Use |
|---|---|---|
| `color.cap.base` | `#1C2228` | Black satin: knob bodies and transport buttons. Also the body of the vector knob |
| `color.cap.pressed` | `#11161A` | The same cap held down; the skirt of a knob; the bezel of a light |
| `color.cap.metal` | `#9CA7AF` | Satin metal fader cap. Light on purpose, so a fader's position reads at a glance against its dark slot (5.5:1) |
| `color.cap.index` | `#0C1014` | The engraved line across a fader cap |

### Grid and keys

Grid lines are **darker** than the lane they divide, as in FL Studio 12, so an empty playlist reads as one calm surface.

| Token | Hex | Use |
|---|---|---|
| `color.grid.lane` / `laneAlt` | `#2A3742` / `#25313B` | Lane; black-key rows in the piano roll |
| `color.grid.barAlt` | `#2F3D49` | Lighter shading on every second block of four bars |
| `color.grid.sub` / `beat` / `bar` | `#212C35` / `#1E2830` / `#0E1418` | Snap line, beat line, bar line |
| `color.key.white` / `black` / `lit` | `#C9D2D7` / `#0E1216` / `#FFC78F` | Piano keys; a key whose note is sounding |

### Track colours

Twelve hues at the same perceived lightness (OKLCH L 0.74, C 0.12), so the dark label colour reads on every one and no track shouts louder than another. Each has a `Dim` partner (L 0.45) for the clip body.

`red` `orange` `amber` `lime` `green` `teal` `cyan` `sky` `blue` `violet` `magenta` `pink`

New channels take the next colour in this order. The `Dim` colour is the face of a channel button, of a playlist track tag and of a clip body, always under light text. The full colour is the clip's name bar, the notes and waveform inside it, the cap of a mixer strip and the notes in the piano roll, always under dark text. The generator checks both pairings for all twelve.

## Type

| Token | Size | Face | Use |
|---|---|---|---|
| `font.size.display` | 20 | Mono | Tempo and position |
| `font.size.title` | 15 | Label | Dialog headings; window titles are 13 |
| `font.size.body` | 13 | UI | Lists, menus |
| `font.size.label` | 12 | Label | Names on channel buttons, track tags, mixer strips, picker rows, buttons, menus and tabs |
| `font.size.small` | 11 | UI | Hints, fields, the status bar |
| `font.size.micro` | 10 | UI or Mono | Knob labels, scales, clip and note names. Digits or uppercase only |

- **Label face: Barlow Semi Condensed**, weight 600. Narrow and bold, so long names fit small buttons and the screen has the dense, confident look of FL Studio 12 without using its typeface. SIL OFL 1.1. The previews load it from `design/preview/fonts/`. nixpkgs has a `barlow` package; whether it ships the Semi Condensed cut under that attribute has **not** been checked.
- UI face: **Inter** (`pkgs.inter`). Numeric face: **JetBrains Mono** (`pkgs.jetbrains-mono`). Both SIL OFL 1.1. Add all three to the SBOM when packaged.
- Weights 400, 500, 600 (700 for the logo and the pattern/song switch). No italics, no light weights.
- Anything that changes while you watch it is mono with tabular figures.

## Space, shape, size

- Spacing scale: **2, 4, 8, 12, 16, 24, 32**. Nothing in between.
- Radius: 4 (step buttons and controls), 6 (windows). Borders 1 px; focus 2 px.
- Bevel: `size.bevel.lip` 2 px dark lip under a raised control; `size.bevel.press` 1 px of travel when pressed.
- Control heights: 20 compact, 24 default, 32 large. Minimum pointer target 20, with two exceptions: the light (8 px drawn, 20 px hit area), and the keys on a mixer strip. Two keys share the 36 px of a slim strip, so each is 14 drawn with an 18 by 18 target; on a wide strip they are 16 drawn with an 18 by 20 target.

| Thing | Size |
|---|---|
| Top bar | 64 high: 24 menu and hint row, 40 transport row |
| Transport button | 28 × 28 |
| Status bar | 22 high |
| Browser | 240 wide; tabs 24, rows 22, info panel 88 |
| Knob tiny / small / medium / large | 16 / 24 / 32 / 48 |
| Step button | 14 × 24, 4 apart, evenly spaced; groups of four differ by colour only |
| Channel rack row / channel button | 30 high / 140 × 22 |
| Light | 8 across |
| Playlist picker | 132 wide |
| Playlist track header: tag / inserts / sends / I/O | 140 / 160 / 80 / 76 wide |
| Insert slot, send and I/O field | 16 high |
| Playlist track row mini / small / medium / large | 20 / 36 / 56 / 96 high |
| Mixer strip slim / wide | 36 / 84 wide. The first pixel is the bevel and the last the border, so the face is 34 / 82, an even number: a part centred on it starts on a whole pixel |
| Mixer strip key | 14 square on a slim strip, 16 on a wide one |
| Mixer folder band / number row / gap between docks / track panel | 3 high / 15 high / 4 wide / 196 wide |
| Fader travel / cap | 120 / 18 × 28 |
| Meter bar | 4 wide, 1 gap between L and R |
| Tool button | 24 × 20 |
| Piano roll keys / row / velocity lane | 72 wide / 16 high / 96 high |

## Motion and audio constants

- `motion.instant` 0 ms for anything tied to audio and for the press itself; `fast` 80 ms for hover and for a cap coming back up; `normal` 160 ms for panels.
- Knob sweep 270° starting at −135° (7 o'clock). Filmstrips, where used, have 64 frames.
- Meter floor −60 dB, peak hold 1.5 s, decay 20 dB/s. Display ballistics to confirm against the engine's metering once one is chosen.
- Fader tops out at +6 dB with 0 dB at three quarters of the travel.

## Other targets

- **KDE Plasma:** `design/kde/XynDark.colors`, generated. Window and header use `bg.raised`, views use `bg.panel`, buttons use `bg.control`, selection is violet, hover decoration is amber.
- **Rust shell:** not generated yet because the toolkit (Iced or egui) is not chosen. Both take plain RGB and float sizes, so the generator will emit a `const` module when the spike picks one.
- **Terminal view (Ratatui):** use the same hex values as 24-bit colour; sprites do not apply. Fallback for 16-colour terminals: amber → yellow, violet → magenta, lit → green, record → red, solo → bright yellow, lit steps → white and yellow, surfaces → default background. A muted row prints its light as `○`, an active one as `●`.
