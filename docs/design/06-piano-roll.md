# 06 — Piano roll

The founder's requirement is one word: **clean**. The piano roll is where melodies, 808 lines and hi-hat rolls get written, so everything that is not a note stays quiet.

![Piano roll mockup](../../design/preview/pianoroll.png)

Mockup source: `design/preview/pianoroll.html`. The picture shows an 808 line in F minor with slides, three notes selected, the Counter channel as ghost notes, and the F2 key lit because the playhead is on an F2.

## What "clean" means here

1. **Three line weights only:** bar, beat and step, all darker than the lane, as in FL Studio 12. Step lines are barely visible; bar lines are the only ones that read from a distance.
2. **Rows are shaded by key colour, not outlined.** Black-key rows are one step darker. There are no horizontal lines except one under each C.
3. **Notes are the only saturated thing.** They take the channel's colour. The keyboard, grid and lanes are blue-greys.
4. **Ghost notes are outlines.** Notes from other channels appear as thin pale outlines with almost no fill, so they guide without competing.
5. **One row of controls.** Tools, snap, scale and ghost channel sit in the title bar. No side panels, no second toolbar.

## Anatomy

| Part | Size | Details |
|---|---|---|
| Title bar | 28 high | Channel colour and name, pattern name, the [nine tools](03-components.md#editing-tools), snap, scale, ghost channel, hint text |
| Ruler | 22 high | Bar numbers; beat numbers smaller beneath; violet loop bar |
| Keyboard | 72 wide | Rendered in Blender (`keys@3x.png`): one octave of real-looking keys, tiled up the column, with black keys exactly on the grid's black rows. Every C and every root note is labelled with its octave. Root notes of the chosen scale carry an amber dot. A key is tinted peach (`key.lit`) while its note sounds or is under the pointer. Click to audition |
| Grid | 16 px rows by default, zoomable 10 to 32 | See above |
| Lane header | 18 high | Which lane is shown (velocity, pan, pitch, any plugin parameter) and a readout of the selection |
| Lane | 96 high | One stem per note in the note's colour, with a square handle on top and a short flag pointing along the note, so stacked notes that start together can be told apart. Drag a handle to set the value, drag across to draw a ramp |

## Notes

- Rounded rectangle, radius 3, in the channel colour with a 1 px dark edge, a light top edge and a dark lip: the same raised build as a button, kept thin.
- The **note name** is printed on the note in dark text once it is wide enough.
- A darker 3 px strip on the right edge is the resize handle.
- **Selected:** a 2 px light outline. The marquee is a dashed violet box with a faint violet fill.
- **Muted:** grey fill, keeps its outline.
- **Slide** (for instruments that support it, P1 in [03 DAW](../03-daw.md)): a thin line in the channel colour from the end of one note to the start of the next. Instruments without slide support do not offer it.
- Velocity is shown in the lane, not by fading the note, so every note stays readable.

## Behaviour

| Action | Result |
|---|---|
| Click empty grid with Draw | Add a note with the last used length and velocity, and audition it |
| Drag a note | Move, snapped; Alt for free; Shift to lock pitch or time |
| Drag the right edge | Resize; the new length becomes the default |
| Right-click a note | Delete |
| Paint tool, drag | A run of notes at the snap length: hi-hat rolls in one stroke |
| Ctrl-drag | Box select from any tool |
| Ctrl-D | Duplicate the selection after itself |
| Ctrl-Q | Quantise to snap |
| Shift-wheel / Ctrl-wheel | Scroll time / zoom time |
| Alt-wheel on a note | Velocity |

Snap choices: line, cell, 1/6, 1/4, 1/3 and 1/2 step, step, 1/4 and 1/2 beat, beat, bar, none. Triplet values matter for hat rolls, so they are in the main list, not a submenu.

## Scale highlighting

Choosing a scale puts an amber dot on its root notes on the keyboard and labels them, as in the mockup. An optional setting also dims the rows outside the scale by one surface step. It guides and never blocks: out-of-scale notes can still be drawn. The default is no scale.

## Not decided

- Whether chord and arpeggio helpers live in a menu or a small pop-over. Either way they stay out of the title bar.
- Per-note colour groups (the founder may want them for layering). The mockup uses one colour per channel.
