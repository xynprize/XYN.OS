# 13 The XynOS look in the OS

**Status:** first draft (2026-12-01). The founder asked for "the boot splash, login theme and Iced window" in the OS
itself, so that the VM, rebuilt from main, boots and looks like XynOS. This is how each part is made and switched on.
The [VirtualBox screen comparisons](../runbooks/boot-evidence/README.md) cover the BIOS,
boot menu, Plymouth, recovery, Plasma and system identity. The SDDM greeter is skipped on
automatic login. The VM test below checks it separately.

## What happens from power on

| When | What shows | Made by |
|------|------------|---------|
| BIOS and loader | Optional XynOS firmware image, then a hidden GRUB menu. Tap Esc for previous generations. | `design/boot`, `modules/base/boot.nix`, [VirtualBox setup](../runbooks/windows-wsl-virtualbox.md#startup-and-recovery) |
| From the first boot image to the login manager | Plymouth plays the boot clip's print, rise and the hand's swing, and repeats the swing until the boot is done. Kernel and systemd messages stay off the screen (they are in the journal). | `design/os/plymouth`, frames 0 to 215 of the clip |
| Login (when there is one) | The last frame of the clip, the logo, with the user, the password and Log in under it. Restart and Shut down at the bottom right. | `design/os/sddm` (SDDM, Qt 6) |
| While Plasma starts | Plasma's splash plays the end of the clip: the hand lies down and the logo prints in. The logo stays until the desktop is ready. | `design/os/look-and-feel/contents/splash` |
| The desktop | Xyn Dark colours (from the tokens), Breeze Dark icons, the hand and coins at rest as wallpaper, and the XynOS shell window on the control service. | `design/kde/XynDark.colors`, `design/os/wallpaper`, `shell/` |

Test guests log in by themselves, so on the VM the login screen is skipped at boot and shows after logging out.
That is why the end of the clip plays on Plasma's splash rather than on the login screen: it is seen on every boot.

## Where the pictures come from

All of them are cut from the finished boot clip, `design/boot/xyn-boot-1080.mp4`: 1920 x 1080, 24 frames a second,
427 frames, rendered on the RTX 5070 and built and checked there on 2026-11-30 ([11](11-boot-sequence.md#evidence)).
It is the founder's own file, uploaded 2026-12-01; its size matches the one on his PC to the byte (11,395,042).
`design/os/build_look.py` cuts it when the OS is built, so the repository holds the clip once instead of hundreds
of frames:

- **Boot splash:** frames 0 to 215 (print 72, rise 48, one loop of 96) at 960 x 540 with 256 colours each, 25 MB
  in all. They go into the first boot image, which is read before the disk is mounted, so they are kept small.
  Plymouth scales them to the screen and fills the rest with the ground's colour (#11171D).
- **Plasma splash:** frames 312 to 426 (the settle and the resolve), 1920 x 1080 JPEG, 18 MB.
- **Login:** the last frame. **Wallpaper:** frame 120 (the hand at rest), cut above the row of steps and scaled back
  to 1920 x 1080.

Plymouth chooses each frame from the clock it reports with the boot's progress, not by counting its redraws, so a
slow machine skips frames instead of slowing the clip down. A frame is read when it is needed: all 216 decoded at
once would take about 450 MB.

## How it is switched on

`modules/look` (on every host with the desktop, `xyn.look.enable`, default on):

- `xyn.look.bootSplash`: Plymouth with the `xyn` theme, and a quiet boot.
- SDDM's theme `xyn`; `/etc/xdg/kdeglobals` with the Xyn Dark colours and the look-and-feel package
  `org.xynos.desktop`, whose defaults name the wallpaper and the splash; `/etc/xdg/ksplashrc`.
- `xyn.look.applyToUsers`: a user service applies the look at each user's next login after it changes, because a
  user who already had Plasma settings (the founder's VM) would otherwise keep Breeze. Once per version of the look.
- `xyn.look.shell` (on when the host runs `xynd` or the preview service): the user service `xyn-shell` opens the
  window in every Plasma session, after `xynd` says it is ready. If the service does not answer, the shell asks
  for ten seconds and then exits, and systemd starts it again.

Packages: `nix build .#xyn-look` (the theme files) and `nix build .#xyn-shell` (the window, with its 25 tests).

## The shell window

The Iced mixer of the D06 spike, moved to `shell/` ([SPIKE.md](../../spikes/shell-toolkit/SPIKE.md)). It finds
the control service where the `xyn` command line does (`$XDG_RUNTIME_DIR/xyn/control.sock`), shows the project's
tracks, sends every change there and reads the project again four times a second. `--demo` opens the mockup's demo
project instead.

From top to bottom (2026-12-01, after the founder's first look in his VM: "playlist not seen, buttons/knobs dont
actually do anything"):

- **The bar:** Play and Stop (Space toggles them), the counter in bars and beats, the tempo, Add track, the selected
  track, the session's answer to the last change, Undo (also Ctrl+Z). When the engine behind `xynd` stops answering,
  every change is refused until the service starts again, so the bar then offers **Restart engine**
  (`systemctl --user restart xynd.service`; `xynd` opens the project it had again).
- **The playlist:** a row for each track in the mixer's order with the master last, the project's pattern and audio
  clips on a timeline of bars, a ruler that moves the playhead, and the playhead, which runs on at the tempo
  between reads. A press on an empty part of a row places a pattern there: the last one placed, or a new one-bar
  pattern if the project has none, left empty (the shell writes no steps of its own) (the new pattern and its clip are one transaction,
  so a refusal leaves nothing behind and Undo takes both back). **On Maolan this is refused for now:** its adapter
  cannot place a pattern on the timeline yet, so the bar says so; the preview service places them. The grid
  follows the project's opening meter (3/4, 6/8), and audio clips follow every tempo change. The light in a row's
  header mutes the track, the red dot arms it, the row under the tracks adds one: an audio track, the kind Maolan
  takes (it has no instrument tracks yet). The wheel scrolls the rows, with Shift the bars.
- **The mixer:** the fader, arm and select as before; the light now mutes (`track.set` gained `muted`), and the
  column after the tracks adds one. Pan, stereo separation, invert phase, swap and the effects key still have no
  engine call (08, "What the engine cannot hold yet"): a press on one says so in the bar instead of doing nothing.

**Closer to the mockups (2026-12-01, the founder: "our DAW shouldn't show any fake or sample data"):**

- Nothing in the window is made up for a real project. The meters stay empty and the selected track's PEAK reads
  `—`, since the engine reports no levels yet (the master used to show the demo's -8.4). Pan and width knobs rest in
  the middle. Tracks are numbered as the mockups number them: `M`, `B1`.., `1`.. (no more `N1`). An audio clip
  shows no wave until the session reports the file's peaks. Only `--demo` draws the mockup's made-up look, and
  even the demo's plug-ins, sends and routes are now made in its session, so they too are what the session holds.
- **The bar** has the mockup's transport tray (drawn play, stop and record keys, lit while running; record is
  `transport.record`), the tempo in a sunk display and the counter as bar:beat:tick (`001:01:000`).
- **The playlist header** is the track's strip laid along its row (08): a tag in the track's colour with the number
  plate, name, light, arm key and meter wells, then INSERTS (two slots across, two lines, a socket with a plus for
  the next, `+N` when the chain is longer) and SENDS (the bus's colour, name and level), all from `project.get`'s
  `effectChain`, `effects` and `sends`. A bypassed plug-in has its light out and its name dimmed.
- **The mixer** has its title bar (`Mixer · 7 808`) and the selected track's panel: its plug-ins, its sends and
  where it plays into (a route's destination, or the master, as the session sums it). The panel leaves out what the
  session cannot hold yet (input, EQ, stereo width, latency) rather than drawing made-up values. A strip's receive
  key is lit from the session's routes and sends, no longer from the demo's numbers.

Not yet: moving, stretching or deleting clips (the API has no call to remove a clip; Undo takes one back), the
channel rack and piano roll, choosing a plug-in (it comes with the browser), the browser and the status bar, and a
picture of an audio clip's samples. Missing from the control API for the rest of the mockups: meter levels, pan,
stereo width, phase, swap, a track's colour, the order of tracks (strips of a real project follow their ids), and a
track's input.

## Evidence

On a cloud host (four cores, no graphics card, Xvfb), 2026-12-01:

- `nix build .#xyn-look`: built, 43 MB. `nix build .#xyn-shell`: built, its 25 tests pass in the build.
- **Boot splash:** Plymouth 26.134 from the pinned nixpkgs, with its X11 renderer at 1280 x 800, played the theme:
  the print, the rise and the swing in order, timed by its clock. (Counting redraws instead had slowed the clip
  to about 0.6 of its speed there, which is why the clock is used.)
- **Login:** SDDM's greeter in test mode, at 1280 x 800 and 1920 x 1080: the logo, the box under it clear of the
  logo and of the row of steps, the first user offered when no one has logged in yet.
- **Plasma splash:** `ksplashqml --test` from Plasma 6.8.3: the settle at 1.2 s, the logo printing at 3 s, the logo
  held at 6 s.
- **Shell:** the Nix-built `xyn-shell` on `xyn-control-preview`, with three tracks made by `xyn` and a gain of
  −18 dB set by `xyn` while it was open: all four strips, and the fader at −18.
- `nix flake check --no-build` passes; the Nix lint passes.
- **The VM test** (`tests/nixos/look.nix`, GitHub's `look-vm` job, started by hand with "look_test") passed on
  2026-12-01 (run 46587297108): the splash played from the first boot image, the XynOS login came up, logging in
  reached Plasma in Xyn Dark with the wallpaper and splash, and the shell window showed a track made with `xyn`. It
  now also places pattern clips with `xyn`, screenshots the playlist, and presses Space twice to play and stop.
  The screenshots are printed in the job's log as small JPEGs too, between `look-vm-shot NAME` and `look-vm-end`.
- The founder rebuilt his VirtualBox VM from main the same day: it boots, and showed the mixer alone, with every
  change refused after the engine stopped. That is what the playlist, the wired controls and Restart engine answer.
- Not tried on the RTX 5070.

## Still open

1. **The founder's look at the playlist in his VM**, after the next rebuild.
2. The pictures' licence is undecided like the logo's ([07](07-brand.md#still-open)); the theme files say so.
3. The row of steps in the boot splash fills by the clip's clock, not by the boot's real progress. Drawing it from
   Plymouth's progress needs the steps as separate pictures.
4. The lock screen is still Breeze's, with the XynOS wallpaper.
