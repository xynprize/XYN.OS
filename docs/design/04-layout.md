# 04 — Shell layout

This turns the founder's sketch of 2026-11-29 into measurements, revised twice after the founder asked for a layout closer to FL Studio and then to FL Studio 12 in particular. The sketch showed: a row of knobs along the top, a column of seeds down the left, the playlist across the work area, a channel rack floating over the lower middle, and the mixer on the right.

Mockup: [`design/preview/layout.png`](../../design/preview/layout.png) (1920 × 1080), source `layout.html`.

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ XYN  menus │ hint line                              audio preset │ file name │ 24  menu row
│ knobs ×7 │ PAT/SONG ▶ ■ ● │ tempo TAP │ position │ pattern │ snap │ windows   │ 40  transport row
│                                    │ rec options │ scope + meter │ CPU MEM   │
├───────────┬──────────────────────────────────────────────────────────────────┤
│ tabs      │ PLAYLIST  title bar: tools, snap                                 │
│ search    │ picker │ track head │ ruler: bars, loop, sections                │
│ SEEDS     │ 132    │ 380        │ lanes and clips                            │
│ tree      │        │            │                                            │
│ 240       │        │   ┌─ CHANNEL RACK ───────┐                              │
│           │        │   │ light pan vol # name │ steps     ┌─ MIXER ───────┐  │
│           │        │   └──────────────────────┘           │ strips │panel │  │
│ info      │        │                                      └───────────────┘  │
├───────────┴──────────────────────────────────────────────────────────────────┤
│ engine · saved · sample rate · latency                     Recall · warnings │ 22  status bar
└──────────────────────────────────────────────────────────────────────────────┘
  KDE panel stays below (not part of the shell)
```

## Regions

| Region | Size | Contents | From the sketch |
|---|---|---|---|
| Top bar | 64 high, full width. Dark menu row over a grey transport row | See [Top bar](03-components.md#top-bar) | The yellow circles ("knobs") on the left and the yellow boxes on the right |
| Browser | 240 wide, resizable 180 to 400, collapsible | Tabs, search, tree, info panel | The blue "seeds" column |
| Playlist | Fills the rest, docked, dark | Title bar with tools, column switches and row height; picker; track headers (380 wide: tag 140, inserts 160, sends 80; 36 high; I/O adds 76); ruler; lanes. See [08 Tracks](08-tracks.md) | The red frame labelled "playlist" |
| Channel rack | Floating, grey, about 553 wide, 30 px per channel | Rows of step buttons or note previews for the current pattern | The red box labelled "channel rack" |
| Mixer | Floating at the lower right, grey, 818 × 392 in the mockup: 36 px per strip, a 4 px gap between docks and a 196 px panel for the selected track | Selected meter and master, the tracks in playlist order, the returns, the track panel. See [08 Tracks](08-tracks.md#the-mixer) | The red block on the right (confirmed as the mixer) |
| Piano roll | Floating or maximised over the playlist | See [06 Piano roll](06-piano-roll.md) | Not in the sketch |
| Status bar | 22 high | Engine state, save state, sample rate, latency, Recall, warnings | Not in the sketch; required by [03 DAW](../03-daw.md) |

## Windows

- The playlist is the docked background of the work area. The rack, mixer and piano roll are **floating windows** over it, as in the sketch. Each can be closed, moved, resized, **docked** to the bottom edge, or maximised over the work area.
- Floating windows have a dark outline and cast the one large shadow in the system. They snap to the 4 px grid and to each other, and stay inside the work area.
- Tool windows (rack, mixer) keep their grey body whether floating or docked, so they always read as hardware on top of the arrangement.
- The five window toggles in the top bar show and hide browser, playlist, piano roll, rack and mixer; each is lit when its window is open. Proposed keys: F5 playlist, F6 rack, F7 piano roll, F8 browser, F9 mixer, the ones FL Studio users know. Check them against KDE defaults before binding.
- Named layouts (Arrange, Compose, Mix) recall window positions. They are layouts of one project, not modes.
- Any window can detach to a second monitor as an ordinary KDE window.

## Sizes to support

| Screen | Behaviour |
|---|---|
| 1920 × 1080 (reference) | As in the mockup |
| 1366 × 768 (minimum) | Browser collapses to its tab strip; rack and mixer dock to the bottom as tabs; the playlist opens with INSERTS only; top bar drops macros first, then scope, then recording options |
| 2560 × 1440 and up | More lanes and strips; nothing scales up |
| HiDPI | Everything multiplies by the display scale. Vector parts stay sharp; sprites are rendered at 3x, which covers scales up to 300%. Render a 4x set if a display ever needs more |

The VirtualBox window in the sketch is about 1280 × 800, so the minimum layout is what the VM will show most of the time.

## Stacking order

Playlist → docked windows → floating windows → menus and tooltips → modal dialogs. Native plugin editors are separate windows managed by KDE and are not part of this order.
