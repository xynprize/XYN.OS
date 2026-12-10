# 13 The XynOS look in the OS

**Status:** first draft (2026-12-01). The founder asked for "the boot splash, login theme and Iced window" in the OS
itself, so that the VM, rebuilt from main, boots and looks like XynOS. This is how each part is made and switched on.
Each part was seen on a screen in the cloud (below). **Whether it all comes up on a booted guest is pending**: the VM
test is written and runs on GitHub's checks; nothing has run in the founder's VM yet.

## What happens from power on

| When | What shows | Made by |
|------|------------|---------|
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
project instead. Today it is the mixer only; the playlist, rack and the rest of the mockups are still to come.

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
- **Not** run: the VM test (`tests/nixos/look.nix`), which boots a guest, screenshots the boot, the login screen
  and the desktop, logs in and checks the colours, the splash and the shell window. It needs KVM and runs on
  GitHub's checks (the `look-vm` job, started by hand with "look_test"). Not tried on VirtualBox, on the founder's
  VM, on Wayland with a real compositor, or on the RTX 5070.

## Still open

1. **The founder's look at it in his VM.** He rebuilds from main once this is merged.
2. The pictures' licence is undecided like the logo's ([07](07-brand.md#still-open)); the theme files say so.
3. The row of steps in the boot splash fills by the clip's clock, not by the boot's real progress. Drawing it from
   Plymouth's progress needs the steps as separate pictures.
4. The lock screen is still Breeze's, with the XynOS wallpaper.
