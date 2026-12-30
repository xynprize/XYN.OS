# Runbook: build in WSL2, test in VirtualBox (Windows 11)

This is for you to run on your PC. Nothing here touches your partitions, Windows settings beyond
what each step says, or Pop!_OS. Steps marked **(installs)** change your machine; skip any you
don't want.

WSL2 is the build host. VirtualBox runs the actual XynOS guest. WSL is never the test OS (it uses
Microsoft's kernel and no real audio path).

## 1. WSL2 build host (once)

1. **(installs)** In PowerShell: `wsl --install -d Ubuntu-24.04`, then reboot if asked.
2. **(installs)** In the Ubuntu shell, install Nix (multi-user):
   ```
   sh <(curl -L https://nixos.org/nix/install) --daemon
   ```
3. Enable flakes:
   ```
   mkdir -p ~/.config/nix && echo 'experimental-features = nix-command flakes' >> ~/.config/nix/nix.conf
   ```
4. Clone onto the Linux filesystem (not `/mnt/c`, which is slow):
   ```
   mkdir -p ~/projects && cd ~/projects && git clone https://github.com/ethanrxla/XYN.OS xynos && cd xynos
   ```
5. Enter the dev shell and run the fast gate:
   ```
   nix develop
   scripts/check
   ```
   Expect `all checks passed!` then `check: ok`.

### Optional: VM audio test inside WSL

Windows 11 exposes KVM to WSL2 by default. If `ls -l /dev/kvm` shows the device:
```
scripts/test-vm
```
This boots a headless XynOS VM, plays a generated 1 kHz sine through PipeWire, captures it and
checks it isn't silent, and checks `pw-jack` sees the graph. Without `/dev/kvm` Nix refuses to run it.

## 2. Build the VirtualBox appliance

In WSL, from the repo:
```
scripts/build-vbox
mkdir -p /mnt/d/XynOS && cp -L result-vbox/*.ova /mnt/d/XynOS/
```
The appliance and the VM disk need tens of GB. Use an SSD with space for snapshots. Replace
the example `D:` (and `/mnt/d`) throughout. Avoid building on the same busy disk as the VM.
The first build downloads several GB from cache.nixos.org and takes a while.

## 3. Import and configure in VirtualBox

1. **(installs)** VirtualBox 7.1 or newer.
2. File → Import Appliance → `D:\XynOS\xynos*.ova`. Keep the defaults (3 GiB RAM, 6 vCPU), and set
   **Machine Base Folder** to a folder on the SSD. An existing VM can be
   moved later with Machine → Move.
3. Settings → Audio: Host Audio Driver **Windows Audio Session (WASAPI)**, Controller **Intel HD Audio**,
   tick **Enable Audio Output** and **Enable Audio Input**.
4. Optional shared folder for your own test audio: Settings → Shared Folders → add
   `D:\XynOS\audio`, name `audio`, tick **Auto-mount**. It appears in the guest at `/media/sf_audio`.
5. Optional SSH from Windows: Settings → Network → Adapter 1 (NAT) → Port Forwarding → host
   `127.0.0.1:2222` → guest `22`. SSH is key-only. Keys trusted on the test guests live in
   `hosts/test-guest-keys.nix`; add yours there (public key only) and rebuild the OVA, or deploy to the
   running guest with `scripts/deploy-vm`.

If the VirtualBox status bar shows a green turtle, VirtualBox is running on top of Hyper-V (needed by
WSL2). That is expected and slower; it's fine for functional tests, not for timing.

## 4. First boot checks (T01 / D02)

The VirtualBox guest logs in automatically as `developer` (console password `xyn`, change it with
`passwd`). Sway starts the Music shell. Press Super+Enter for a terminal, Super+Shift+Space to
float a window, Super+F for fullscreen and Super+Shift+E to log out. After logout, enter your
credentials at the text prompt. To reopen a closed shell, run `systemctl --user start xyn-shell`.
Use `swaymsg output '*' scale 1.25` to try a larger UI and `swaymsg output '*' scale 1` to restore it.
Plasma remains the default for the native desktop and generic VM. To compare it on VirtualBox,
set `xyn.desktop.session = "plasma"` in the host configuration, rebuild and reboot. Rebuilding
an imported guest cannot change the VM's RAM allocation. Adjust that while it is powered off.

In the terminal, check the following.

| Check | Command | Pass if |
|---|---|---|
| Services up | `systemctl --user status pipewire wireplumber pipewire-pulse` | all `active (running)` |
| One audio daemon | `pgrep -a pulseaudio` | prints nothing |
| Graph | `wpctl status` | an output device under Sinks |
| Clock | `pw-metadata -n settings` | `clock.rate` 48000. Quantum shows 1024: PipeWire raises it on purpose inside any VM. Native hardware uses 128. |
| Sound | `speaker-test -c 2 -t sine -l 1` | you hear a tone on both sides |
| JACK view | `pw-jack jack_lsp` | lists system playback ports |
| Your audio | `pw-play /media/sf_audio/<file>.wav` | plays cleanly |
| Patchbay | open **qpwgraph** | the graph shows the playing stream |

### Xyn programs and the engine

Test guests install the Xyn programs and start `xynd`, the control service with the Maolan audio
engine (ADR 004), as a user service. It plays projects through PipeWire, keeps the project
journal, and reopens the last saved project when it starts. Projects are saved in
`~/XynOS/Projects`. Recording, instruments and plug-ins are refused until they are wired
(`engine/maolan/README.md`); audio sources must be 48 kHz WAV files.

| Check | Command | Pass if |
|---|---|---|
| Service up | `systemctl --user status xynd` | `active (running)` |
| Engine log | `journalctl --user -u xynd -b` | `maolan-engine 0.4.29 ready`, no `realtime priority not enabled` |
| CLI | `xyn call project.get` | prints a project at revision 0 or later |
| Mixer and editors | `xyn-tui` | opens; `?` shows the keys, `q` quits |
| REPL | `xyn` | opens a prompt; `:help` lists the routes |

To hear the engine, make a 3 second tone in the projects folder, put it on a new track and play:

```sh
cd ~/XynOS/Projects && sox -n -r 48000 -b 16 tone.wav synth 3 sine 440 vol 0.3
T=$(cat /proc/sys/kernel/random/uuid) C=$(cat /proc/sys/kernel/random/uuid)
S=$(sha256sum tone.wav | cut -d' ' -f1) N=$(soxi -s tone.wav)
xyn call track.create "{\"trackId\":\"$T\",\"name\":\"Tone\"}"
xyn call asset.register "{\"sha256\":\"$S\",\"path\":\"tone.wav\",\"sampleRate\":48000,\"frames\":$N}"
xyn call audioClip.place "{\"clipId\":\"$C\",\"trackId\":\"$T\",\"assetSha256\":\"$S\",\"startSample\":0,\"offsetSamples\":0,\"lengthSamples\":$N}"
xyn call transport.play '{}'
```

You should hear the tone for 3 seconds. `xyn call transport.stop '{}'` stops, and
`xyn call track.set "{\"trackId\":\"$T\",\"gainDb\":-12}"` makes the next play quieter.
If the service will not start after you moved or deleted a file a saved project uses, move it
back, or run `rm ~/XynOS/Projects/.xyn-daemon/active.json` and `systemctl --user restart xynd`
to start with an empty project.

### Updating an imported VM in place

The 3 GiB setting targets runtime. Build the system closure in WSL and transfer it via the
approved deployment path for a small guest. A rebuild inside the guest can need more memory.

An imported `XynOS` VM can update itself from the repository without a new OVA. Take a
VirtualBox snapshot first, then in the guest:

```sh
sudo nixos-rebuild boot --flake github:ethanrxla/XYN.OS/<commit>#xyn-vbox
```

and restart. The previous build stays in the boot menu. Images built before git was added to the
base system lack `git`, which the flake's musnix input needs; on those, run the same command
inside `nix shell nixpkgs#git --command ...` once. From the same build on, the `vbox` PAM service
lets `VBoxManage guestcontrol XynOS run --username developer ...` run commands in the guest.

## 5. Report back

### Repeating the session measurement

See the [recovered guest measurements](virtualbox-session-results.md) for the disk
diagnosis and the first Plasma sample.

Use the same resolution, CPU count, audio device and source revision for both sessions. After
three minutes with the shell open, run `sudo bash scripts/measure-session 20` inside the guest
from the checked-out source. It reports boot time, longest units, memory used (total minus
available), swap and per-process proportional memory in KiB. CPU is measured over the sample
interval for processes alive at its end. Boot units run in parallel, so their times overlap.
Record the VM process working set and private bytes on Windows separately from guest memory.

For the visual playback sample, stop only `xyn-shell.service` with `systemctl --user stop xyn-shell`.
Run `systemd-run --user --unit=xyn-demo "$(command -v xyn-shell)" --demo`, press Space and
confirm the counter advances. Repeat the sample. The built-in demo is silent. Check the real
sound service independently using the steps above. Stop the demo with
`systemctl --user stop xyn-demo`, then run `systemctl --user start xyn-shell`.

### Checking embedded editors on Sway

Build the stand-in on the build host inside the pinned development shell with
`cargo build --manifest-path shell/Cargo.toml --locked --release -p xyn-editor-probe`.
Transfer the test binary and its runtime dependencies to the test guest. The probe
sends clicks and keys, so use a dedicated workspace, a scratch project and one
1280 × 800 output at scale 1. Keep the normal studio on its original workspace.

From the guest terminal in the Sway session, with the probe on PATH, run the
following in Bash. The test passes the X11 parent ID to a separate connection.
It samples the parent's pixels because rootless Xwayland cannot read a screen
image from the root window. The normal Xvfb test still uses the root window.

```bash
(
  set -eu
  work=$(mktemp -d)
  swaymsg -q 'workspace x1-editor-test'
  env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET XDG_CONFIG_HOME="$work" \
    XYN_SHELL_EDITOR=1 xyn-shell >"$work/out" 2>"$work/log" &
  pid=$!
  trap 'kill "$pid" 2>/dev/null || true; swaymsg -q "workspace back_and_forth"' EXIT
  for i in {1..80}; do
    grep -q '^x11 window ' "$work/out" && break
    sleep 0.2
  done
  id=$(sed -n 's/^x11 window //p' "$work/out" | head -1)
  test -n "$id"
  swaymsg -q "[id=$id] focus"
  sleep 1
  xyn-editor-probe "$id" "$work/log" --sway
)
```

Expect six checks and `all checks passed`. This exercises the embedded child
window protocol. Test real plug-ins separately in isolated guest profiles.

### Evidence

Paste into the thread, or into `docs/status.md` on a branch:

- commit hash (`git rev-parse --short HEAD`), VirtualBox version, Windows build
- each check above: pass / fail, with the command output for any fail
- anything audible: clicks, dropouts, distortion

Only results you actually observed go in `docs/status.md`.

## Rolling back

The guest is disposable: delete the VM in VirtualBox and re-import the `.ova`. In WSL,
`git checkout <old-commit> && scripts/build-vbox` rebuilds any earlier version.
