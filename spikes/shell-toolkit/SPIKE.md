# D06 toolkit spike: the mixer in Iced and in egui

**Moved on 2026-12-01.** The founder chose Iced, so the Iced slice, the shared core, the editor probe and its script
now live in [`shell/`](../../shell) as the XynOS shell (crates `xyn-shell-core`, `xyn-shell`, `xyn-editor-probe`;
variables `XYN_SHELL_*`), and the stand-in service gave way to `xyn-control-preview` and `xynd` from main. The egui
slice was removed. This write-up, `tools/measure.py` and `tools/mockup.js` stay as the record: the names, paths and
commands below are those of commit `856352a`, where both slices can still be built.

The roadmap asks for the GUI toolkit, Iced or egui, to be chosen after editor tests (`phases/01-december.md`, D06;
`docs/13-rust-tui.md`: "XynShell GUI | Rust / Iced or egui | native plugin window ownership tested"). This spike
draws the same slice of the mixer with each toolkit, against a control session with a fake engine, and measures the
two on the same work. The slice is the slim strips of the first window of `design/preview/mixer.html`: the scale,
the master, two docks of fifteen strips in all, and the column that adds a track.

Everything here ran on a cloud host with four cores and **no graphics card**, in a virtual X screen (Xvfb), with
OpenGL done by Mesa in software (llvmpipe). No figure here is from the founder's RTX 5070, from Wayland or from the
VM. The ratatui prototype the roadmap also names for D06 is not part of this spike.

## Verdict

**Iced: the founder chose it on 2026-11-30**, from the lean below. The plugin editor test, on X11 with a stand-in for a plugin's editor, went the same in both: each
passed every question ([below](#the-editor-window-test-on-x11)). So it does not change the lean. What it could not
test, a real plugin and Wayland, is the same question for both, since both open their windows through winit 0.30.

- Without a graphics card Iced drew a frame of moving meters with 5 ms of processor time and egui with 24 ms, and
  egui could not keep sixty frames a second on four cores. A VM without 3D acceleration draws in software too.
  Iced keeps what does not move and redraws only what changed; egui draws the whole window every frame.
- Iced's own test kit draws the window to pixels with no display and no card, so a picture of the mixer can be
  compared in CI. egui's kit drives input without drawing, but drawing a picture needs `wgpu`, which this host
  cannot run, or a renderer supplied by hand (a software one exists, `egui_software_backend` 0.0.3, not tried); the
  egui picture here needed an X screen and software OpenGL.
- Maolan, the lead engine candidate (`spikes/maolan/SPIKE.md`), builds its own widgets (`maolan-widgets` 0.1.8)
  on Iced 0.14, the version pinned here.
- For egui: its prototype is a quarter shorter, it has no ordering trap (below), and its input tests need no
  renderer at all. And egui keeps the pointer's place while it is over an editor; Iced does not (below).

Both drew the mockup equally well: the likeness is set by the shared list of shapes, not by the toolkit.

## What was built

| Part | What it is |
| --- | --- |
| `core` | What both prototypes share, with no toolkit in it: a control session (`xyn-control`) with an engine that accepts every command and plays nothing (`desk.rs`), the mixer's state as the session reports it (`mixer.rs`), and the strips as a list of plain shapes from the mockup's measures, the design's tokens and its rendered sprites, with what a pointer is on (`paint.rs`). `xyn-spike-control-service` stands in for the control service. 20 tests. |
| `mixer-iced` | Iced 0.14.0 with tiny-skia (drawing in software) and winit: a stack of canvases, with the bar over them in Iced's own widgets. 5 tests. |
| `mixer-egui` | egui and eframe 0.37.0 with glow (OpenGL) and winit: one painted area, with the bar in egui's own widgets. 2 tests. |
| `assets/fonts` | The label font (Barlow Semi Condensed 600 and 700, SIL Open Font License) as TTF, made from the WOFF2 files in `design/preview/fonts`, because neither toolkit reads WOFF2. |
| `editor-probe` | Stands in for a plugin's editor window: makes a child window of the shell's window, as a plugin does on X11, and checks through the screen and XTEST what the shell does with it. x11rb 0.13.2. |
| `tools` | `mockup.js` shoots the mockup's strips in Chromium; `measure.py` says how far a prototype's picture is from it; `editor.sh` runs the editor-window test. |

Only what the control API can do today works: a fader's level, arming a track, selecting a strip, and undo. The
light, the knobs and the other keys are pictures only, because the API has no call for them yet
(`docs/design/08-tracks.md`). A change is shown only once the session has applied it; a refused change leaves the
strip as it was, and the bar says why. Both prototypes' tests press the arm key, select a strip, press on the
pictures (nothing may happen) and drag a fader to the top, the middle and past the foot, then undo the drag in one
step, and read back from the session what it holds.

The demo is made through the control API too, and the session would let Undo take that setup back, track by track.
So the desk keeps the project in a file held in memory: once the demo is made the session saves it and opens it
again, and Undo reaches only what was done after that. With a file open the session journals each edit and refuses
edits once 4,096 are journaled, so the mixer saves after each change. A press on a fader's lane moves the fader;
a press on the meters beside it does nothing.

## Findings

| | Iced | egui |
| --- | --- | --- |
| Likeness to the mockup, at twice its size (1240 × 724): pixels the same | 77.8% | 77.2% |
| Mean difference of a colour value, of 255 | 2.00 | 2.08 |
| Pixels off by more than 32 (mostly edges of letters and of the knob bodies) | 1.70% | 1.79% |
| Meters moving, frames a second (asked for 60) | 59.5 | 54.6 |
| Processor time a frame, every thread of the program | 4.9 to 5.2 ms | 23.8 ms |
| Share of one core | 29 to 31% | 130% |
| The same, Iced with its caches off (`XYN_SPIKE_UNCACHED=1`) | 10.7 ms, 64% | |
| X server's time in those 10 s | 0.13 s | 0.30 s |
| At rest: processor time in 10 s, frames drawn | 0.00 s, none | 0.00 s, none |
| Memory in use (resident) | 20 MB | 132 MB |
| Threads | 6 | 11 |
| Clean release build, four cores | 103 s, 188 units | 127 s, 218 units |
| Debug rebuild after a change to `main.rs` | 24 s | 28 s |
| Program, release (stripped) | 14.3 MB (10.1 MB) | 19.3 MB (13.8 MB) |
| Crates built into the program (normal and build, Linux) | 188 | 218 |
| Lines of the prototype, without tests, comments or blank lines | 507 | 373 |

Frame times are the program's processor time over 10 s, read from `/proc` after 4 s to settle, divided by the
frames it drew in that time (its own count). The meters move with a clock; everything else stands still. egui's
figure includes Mesa's software OpenGL, which runs inside the program. Each was measured once (Iced with caches on
twice: 5.2 and 4.9 ms).

**Licences.** Every crate either program is built from is under a permissive licence (MIT, Apache-2.0, BSD,
Zlib, ISC, Unicode), besides the project's own AGPL crates. `self_cell` is "Apache-2.0 OR GPL-2.0-only" and is
taken under Apache-2.0. Both programs link only the C library, `libm` and `libgcc_s`; X11, Wayland and OpenGL are
loaded at run time.

**Iced.** A canvas layer is drawn in a fixed order, its shapes, then its pictures, then its text, whatever order
they were added in, and every frame of one canvas goes into the same layer. So a mark that lies on a picture (the
sign on a key, the pointer on a rendered knob) was hidden under it. The prototype sorts the shapes into layers by
what lies on what, one canvas each, stacked (two layers for these strips), with the meters on a third that also
takes the pointer. Text turned on its side is drawn as outlines, not as the toolkit's cached letters. The canvas
caches halve the cost of a frame.

**egui.** It has no arcs (a point every five degrees stands in), its lines end square (a dot at each end makes them
round), and it has no font weights (each cut is a family of its own). Text turns about a corner, so the names on
the plates are placed with the anchor the text shape offers. Everything is drawn again every frame, which is
egui's way.

**The same in both.** Neither reads WOFF2, so the label font was converted to TTF. Both take the sprite sheets as
pictures with straight alpha and cut the cells from them. Neither drew the glow around a lit light, the soft
shadow inside a fader's well (three lines stand in for it) or the spacing between letters; those are left out of
the shared list.

## The editor-window test, on X11

A plugin shows its editor inside a host by making a window of its own a child of a native window the host hands it.
`editor-probe` does what such a plugin does. From a connection of its own to the X server it makes a 240 x 160
child of the shell's window, over seven strips with their lights and meters, and paints a picture in two colours
the shell does not use. From a second connection it looks at the screen and sends presses and keys through XTEST,
as a person would. Each shell, started with `XYN_SPIKE_EDITOR=1`, prints the X11 id of its window, as both
toolkits hand it out (Iced through `window::run` and the window's raw handle, eframe through the window handle of
its `Frame`), and logs each press and key it gets. `tools/editor.sh` runs the two on an X server of its own.

Six questions, put to each shell with the meters still and with them moving sixty times a second:

| Question | Iced | egui |
| --- | --- | --- |
| The editor is a child of the shell's window and is shown | ok | ok |
| The shell does not draw over it: ten looks at the screen in one second, every pixel the editor's own | ok, 0 wrong | ok, 0 wrong |
| A press on the editor reaches the editor and not the shell | ok | ok |
| With the shell's window given the keyboard, as a window manager would, and the pointer on the editor, a key reaches the editor and not the shell | ok | ok |
| When the editor closes, the shell paints where it was | ok: 0 of 38,400 still pixels differ; with the meters moving, at most 36 of about 38,100 (0.09%) in three runs | ok: 0 of 38,400; moving, at most 76 (0.20%) in three runs |
| After the editor, the shell gets a press and a key again | ok | ok |

All four runs passed every question. The still pixels are those that were the same in three looks before the
editor opened. With the meters moving, a few meter pixels look still by chance and then differ, hence a limit of
0.5%; a shell that did not paint at all would leave the editor's colours there, and none were left.

**Can it fail?** Five faults were planted, one at a time, in a copy of the probe, and each copy was run against
both shells: the editor made a child of the screen instead of the shell's window (the first question fails, and
the key goes to the shell), its square not drawn (1,600 pixels wrong), presses not taken by the editor (the press
reaches the shell), keys not taken by it (the key reaches the shell), and the shell stopped with SIGSTOP while the
editor closes (all 38,400 pixels keep the editor's colours). In both shells each fault failed the question it
should and no other, and the unchanged probe passed.

**One difference.** While the pointer is over a child window, Iced counts the pointer as gone from its window, so a
press that passes through the editor to the shell (when the editor does not take presses) reaches Iced with no
place. egui keeps the place. An editor takes its own presses, so this matters only to a host that wants to see
presses through one.

**What it does not show.** It is X11 only. On Wayland a program cannot put another program's window inside its
own; editors that are X11 windows would need the shell to run under XWayland, or to show each editor as a window of
its own beside the shell. Neither was tried. The stand-in is not a plugin: no VST3, CLAP or LV2 editor was opened,
and the stand-in runs as a program of its own, not inside the shell's process as a plugin does (it has a connection
of its own to the X server either way). The Maolan spike opened Dragonfly Room's VST3 editor in an X11 window of the
host's own (`spikes/maolan/SPIKE.md`, patch C), the same way. Resizing the editor, scales other than 1, and a
window manager were not tried: none ran, and the probe gave the shell's window the keyboard itself.

## Wired to a control service

The Iced shell can now run against a control service instead of a session of its own:
`xyn-spike-mixer-iced --socket PATH`. It reaches the service as the `xyn` command line does, through the socket of
`xyn_control::unix`, one request to a connection. There is no real service yet (a daemon, `xynd`, is proposed in the
wiring plan of PR #70), so `xyn-spike-control-service` stands in: the same control session with the engine
that plays nothing, seeded with the demo, served on `control.sock` in `$XDG_RUNTIME_DIR/xyn` or the folder it is
given, and saved after each request so that its journal never fills.

- **The strips are the service's tracks.** The shell reads the project and makes a strip for each track: the master,
  the demo's tracks in the demo's order, and any other track after them in the order of its id, since the control
  API keeps no order of tracks yet. A track the demo knows keeps the demo's look; any other gets a plain one (a
  number such as `N1`, a colour in turn, the knobs in the middle).
- **Every change goes to the service**, and is shown once the service has applied it, as before. Undo is the
  service's: it takes back the service's last step, whoever made it.
- **A change made elsewhere shows.** Four times a second the shell asks for the project and reads it again if its
  revision has moved. New or removed tracks give new strips, a new layout and a window to fit them; the selection
  stays on its track, and so does a fader held while strips move. The answer to any command can bring new strips
  too (an Undo may take back a track made elsewhere), so the shell checks after every message, not only after a
  poll.
- **A service that is not there** is said so: the shell will not start, and a service that stops answering is
  named in the bar.
- **The stand-in restarts.** Stopped with Ctrl+C it leaves its socket behind; the next start removes a socket no
  service answers on, and refuses to start if one does.

Checked: five tests start the stand-in in a thread and drive the mixer through the socket (the service's project
shows as the demo shows its own; a change made in the shell is held by the service and seen by a second client;
a gain set by another client shows after a refresh; a track made by another client gets a strip of its own, and
its undo removes it; a missing service is reported), and two Iced tests against it: an Undo from the shell that
takes back a track made elsewhere gives a new layout, and a fader held while a strip before it is removed keeps
moving its own track. Each of the two fails without its fix (the first by a panic in the drawing). End to end under Xvfb: the stand-in, the Iced shell on its
socket, then the real `xyn` command line, built from `crates/xyn-cli`, ran `ch4 vol -18` with a bindings file
naming the demo's Clap as channel 4. Within a second the shell showed Clap's fader at the foot and `-18.0` under it,
and no other strip changed (1,442 pixels, all in Clap's fader and level).

Two things this found in the stand-in, both fixed there: the command line sends a script as one transaction, so the
quiet engine now accepts transactions; and two clients in one process used the same request ids, which a session
refuses, so request ids now carry the process, its start time and a count.

Not done: the shell asks the service from its update, on the window's thread, so a service slow to answer would
hold the window (up to the socket's 3 seconds). A real shell would ask in the background, or be told of changes
(the control API has no change feed on `main`). The egui prototype was not wired, since Iced was chosen.

## Not tested here

- **A real plugin's editor, and Wayland**: the editor-window test above used a stand-in, on X11.
- The RTX 5070 and `wgpu`: this host has no card and no Vulkan. On the card both would draw with the card rather than the processor; how much that saves was not measured.
- Wayland and KDE Plasma: both are built with Wayland support, but no compositor ran here.
- The VM: neither prototype ran in VirtualBox.
- Keyboard use, a screen reader, input methods, and scales other than 1 and 2. egui is built with AccessKit here;
  Iced 0.14 does not depend on AccessKit, so no screen reader support was found in it.
- The ratatui prototype that D06 also names.

## Reproduce

```sh
cargo test --workspace             # 27 tests; the Iced tests also write target/shots/iced-strips-tiny-skia.png
cargo build --release --workspace
tools/editor.sh iced animate       # the editor-window test: iced or egui, with or without animate; needs Xvfb
cargo run -p xyn-spike-mixer-iced  # XYN_SPIKE_ANIMATE=1 moves the meters; XYN_SPIKE_UNCACHED=1 turns the caches off
target/release/xyn-spike-control-service /tmp/xyn-spike &   # the stand-in service
target/release/xyn-spike-mixer-iced --socket /tmp/xyn-spike/control.sock
cargo run -p xyn-spike-mixer-egui  # XYN_SPIKE_SHOT=out.png XYN_SPIKE_SCALE=2 writes a picture and stops
node tools/mockup.js target/shots/mockup-strips.png
python3 tools/measure.py target/shots/mockup-strips.png target/shots/iced-strips-tiny-skia.png
```

Under Xvfb the egui window needs `libxkbcommon-x11` and `LIBGL_ALWAYS_SOFTWARE=1`. The mono and UI fonts
(JetBrains Mono, Inter) are read from the system's font folders, or from the folders `XYN_SPIKE_FONTS` names.
`cargo fmt --check` and `cargo clippy --all-targets` give no warnings. CI does not build this workspace.

## Rules kept

A workspace of its own, so neither toolkit enters the main `Cargo.lock`; both pinned exactly (`=0.14.0`,
`=0.37.0`). The Codex crates are used as path dependencies and not changed. No engine internals are used: the fake
engine stands behind the control API. Nothing of a commercial DAW's pixels or assets is used; the pictures are the
project's own mockup, tokens and sprites.
