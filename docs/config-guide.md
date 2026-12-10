# Learning the XynOS configuration

A beginner's walk through the Nix files that define XynOS, in the order the system reads them. Read it
with the files open beside it. Line numbers refer to `main` as of 29 Nov 2026; if a file has moved on,
search for the quoted text instead.

You don't need to know Nix before starting. You need three ideas, then everything else is detail.

## Part 1. Three ideas

**1. The whole OS is one description.** On Windows or Pop!_OS you change the system by running
installers and editing settings, and the result lives only on that disk. On NixOS you write down what
the system should be (packages, services, users, audio settings), and `nixos-rebuild` builds exactly
that. Same files in, same OS out. The Git repo is the real XynOS; a VM is just one copy of it.

**2. Every change is a new "generation" you can roll back.** A rebuild never edits the running system
in place. It builds a new one next to the old one and switches over. If it breaks, pick the previous
generation from the boot menu (or `sudo nixos-rebuild switch --rollback`). This covers the OS only, not
your project files: rolling back never restores a deleted song.

**3. Modules set options; options merge.** The config is split into small files called modules. Each
module sets *options* such as `services.pipewire.enable = true;`. NixOS merges every module's options
into one big tree, then builds the system from that tree. XynOS also *declares* a few options of its
own under `xyn.*` (for example `xyn.audio.quantum`) so the important knobs have one obvious home.

### Nix syntax in two minutes

```nix
{ config, lib, pkgs, ... }:      # a function: "give me these inputs"
let
  cfg = config.xyn.audio;        # a local nickname
in
{                                # the function returns an attribute set (a "record")
  services.pipewire.enable = true;           # name = value;   every line ends in ;
  environment.systemPackages = [ pkgs.sox ]; # [ list items separated by spaces ]
  # a comment
}
```

| You see | It means |
|---|---|
| `a.b.c = 1;` | shorthand for `a = { b = { c = 1; }; };` |
| `with pkgs; [ sox jq ]` | inside the list, `sox` means `pkgs.sox` |
| `inherit (x) user;` | shorthand for `user = x.user;` |
| `lib.mkIf cond { ... }` | only apply this block when `cond` is true |
| `lib.mkDefault v` | a weak value: any other module can override it without a fight |
| `lib.mkForce v` | a strong value: wins over everyone else |
| `${ expr }` | put a value inside a string |
| `./modules` | a path, relative to the current file |

That is enough to read every file in this repo.

## Part 2. How the files fit together

```
flake.nix                       entry point: inputs (pinned sources) and outputs (systems, checks, dev shell)
├── modules/default.nix         the shared XynOS module set, imported by every host
│   ├── base/default.nix        Nix settings, locale, the developer account
│   ├── audio/default.nix       musnix + PipeWire + buffer/sample-rate knobs
│   ├── desktop/default.nix     KDE Plasma 6 on Wayland, patchbay tools
│   └── security/default.nix    key-only SSH, firewall, sudo
└── hosts/                      one folder per machine type; only hardware/boot differences
    ├── vbox/                   the VirtualBox appliance you are running now
    ├── vm/                     generic QEMU/VMware/VirtualBox guest
    ├── iso/                    live USB image
    ├── desktop/                your real PC (Ryzen 9700X + RTX 5070), not deployable yet
    └── test-guest-keys.nix     SSH keys trusted on test guests
```

Each host = musnix module + all of `modules/` + its own `hosts/<name>/default.nix`. So if you change
`modules/audio`, every machine changes. If you change `hosts/vbox`, only the VirtualBox appliance does.

## Part 3. `flake.nix` line by line

| Lines | What it does |
|---|---|
| 1–2 | `description`: a label shown by `nix flake show`. |
| 4 | `inputs = {`: every outside source XynOS depends on. Nothing else is downloaded at build time. |
| 8 | `nixpkgs.url`: the NixOS 26.11 package set (about 100,000 packages and all the NixOS modules). The exact version and hash are frozen in `flake.lock`, so every build uses the same packages until someone runs `nix flake update` on purpose (ADR 016). |
| 11–14 | `musnix`: a community module that applies standard Linux realtime-audio tuning. `inputs.nixpkgs.follows = "nixpkgs"` tells musnix to use our nixpkgs instead of bringing its own, so there is one copy of everything. |
| 17–23 | `outputs = { self, nixpkgs, musnix, ... }:`: a function that receives the fetched inputs and returns everything this repo provides. `self` is this repo. |
| 24–28 | `let` block: local names. `system = "x86_64-linux"` (64-bit Intel/AMD PCs). `pkgs` is the package set for that system. `lib` is the Nix helper library. |
| 30–33 | `sharedModules`: the list every host gets: musnix's module and our `./modules`. |
| 35–40 | `mkHost`: a tiny helper. Give it a host file, it calls `lib.nixosSystem` with the shared modules plus that host. This is why each host file can stay short. |
| 41 | `rust = pkgs.callPackage ./rust.nix { }`: how the Rust workspace (the future XynOS engine, control API and tools) gets built by Nix. |
| 44–50 | `nixosModules`: publishes our modules so another flake could import them. |
| 52–61 | `nixosConfigurations`: the four machines. The name on the left (`xyn-vbox`) is what you type after `#` in commands like `.#nixosConfigurations.xyn-vbox...`. |
| 63–67 | `packages`: things you can `nix build`: generated test audio (`fixtures`), the Rust workspace, and a default (the VM system). |
| 69–97 | `checks`: what `scripts/check` and CI run. `lint` formats and lints every Nix file and shell script. `rust-fmt`, `rust-clippy`, `rust-test` check the Rust code. `audio-smoke` boots a headless XynOS and proves PipeWire can play and record. |
| 99–134 | `devShells.default`: the toolbox you get from `nix develop` (Rust, Nix linters, sox, PipeWire headers, cmake). It changes nothing on your PC outside the shell. |
| 136 | `formatter`: what `nix fmt` uses to tidy files. |

## Part 4. The modules line by line

### `modules/default.nix`

Lines 3–8 import the four modules. Adding a fifth module (say `./branding`) means adding a line here.

### `modules/base/default.nix`: Nix, locale, the user

| Lines | What it does |
|---|---|
| 2 | The module is a function of `config` (the merged option tree) and `lib`. |
| 4 | `cfg = config.xyn.base;` nickname for our own options. |
| 7–18 | `options.xyn.base`: declares two XynOS options. `user` (default `developer`) is the account that owns the studio. `authorizedKeys` is the list of SSH public keys allowed to log in. Declaring them here means a host can just write `xyn.base.user = "ethan";`. |
| 20 | `config = {`: from here on the module *sets* options rather than declaring them. |
| 21–29 | Nix itself: turn on flakes, require signed downloads, only root may change Nix's trust settings. |
| 31 | `time.timeZone = lib.mkDefault "UTC";` this is why your VM clock shows UTC. See the proposed changes below. |
| 32 | Language and number format. |
| 34 | `users.mutableUsers = lib.mkDefault false;` users and passwords come only from the config. Test guests override this to `true` so `passwd` sticks. |
| 35–45 | Creates the `developer` account. Groups: `audio` (realtime priority and memory locking, see musnix below), `wheel` (may use `sudo`, with a password), `video` (GPU). |
| 47 | `system.stateVersion = "26.11";` records which NixOS release first created this machine's data. Leave it alone even after upgrading NixOS; it is not "the current version". |

### `modules/audio/default.nix`: the heart of a DAOS

| Lines | What it does |
|---|---|
| 1–4 | The design in one sentence: PipeWire is the only sound server. Apps that speak ALSA, PulseAudio or JACK all go through it. JACK apps are launched with `pw-jack <app>`. |
| 15–59 | Declares the knobs under `xyn.audio`: |
| 16–18 | `enable` (default on). |
| 19–23 | `sampleRate = 48000`, the rate the audio graph runs at. |
| 24–32 | `allowedRates`: 44.1, 48, 96 kHz. PipeWire may switch the device to one of these when an app asks, instead of resampling. |
| 33–40 | `quantum = 128`: the buffer size in samples. 128 / 48000 = 2.67 ms per buffer. Smaller is lower latency but more chance of clicks (xruns). |
| 41–50 | `minQuantum = 32` and `maxQuantum = 1024`: the range an app may request. A DAW tracking vocals asks for small buffers; a mastering session can ask for large ones. |
| 51–58 | `realtimeKernel = false`: whether to build a fully realtime (PREEMPT_RT) kernel. Off because it compiles from source for an hour or more and only matters on real hardware. |
| 61 | `config = lib.mkIf cfg.enable {`: everything below applies only while audio is enabled. |
| 62–71 | `assertions`: build-time safety checks. If someone sets `quantum = 2048` with `maxQuantum = 1024`, the build stops with a clear message instead of producing a broken system. |
| 74–78 | `musnix.enable = true;` applies the realtime tuning. Checked by evaluating the current config, it gives your system: the `threadirqs` kernel option (hardware interrupts run as threads that can be prioritised), the `performance` CPU governor (no clock dips mid-take), `vm.swappiness = 10`, realtime priority up to 99 and unlimited locked memory for the `audio` group, and access to `/dev/cpu_dma_latency`. `rtcqs.enable` installs `rtcqs`, a checker that tells you what is still not tuned. |
| 81–88 | Diagnostic tools on every machine: `alsa-utils` (`aplay -l` lists sound cards), `pipewire` (`pw-top` shows live load and xruns, `pw-dump`), `pw-jack`, `wireplumber` (`wpctl status`), `jack-example-tools` (`jack_lsp`, `jack_iodelay` to measure round-trip latency), `sox` (play/record/generate test tones). |
| 90 | `rtkit`: grants realtime priority to audio threads safely, on request. |
| 91 | Turns off the old PulseAudio daemon so there is exactly one sound server. |
| 93–98 | Turns on PipeWire with its ALSA, 32-bit ALSA (older plugins/Wine) and PulseAudio front doors, managed by WirePlumber (which decides what connects to what). |
| 100–108 | Writes a PipeWire config file `90-xyn-clock.conf` that passes our five knobs to PipeWire. This is where `xyn.audio.quantum` actually turns into a buffer size. |

**Why the VM still feels laggy:** inside any VM PipeWire detects virtual hardware and raises its
minimum buffer to 1024 (about 21 ms), whatever we configure. That's expected. Real latency work happens
on the desktop profile with your audio interface.

### `modules/desktop/default.nix`: what you see

| Lines | What it does |
|---|---|
| 13–22 | Declares `xyn.desktop.enable` and `xyn.desktop.autoLogin` (skip the login screen; test guests only). |
| 25–28 | SDDM, the login screen, running on Wayland. |
| 29 | KDE Plasma 6, the desktop in your screenshot. It's the foundation the Music shell will sit on (ADR 006), not the final look. |
| 31–34 | Auto-login, using whatever `xyn.base.user` is. |
| 37–41 | Three music tools: `qpwgraph` and `helvum` (patchbays: see and drag audio cables between apps), `pavucontrol` (per-app volume and device choice). |

The visual design system (FL Studio / Pro Tools direction) is being worked on separately under
`docs/design/`. When it turns into Plasma themes, wallpaper or a boot splash, they'll live in a new
module here (see Part 6).

### `modules/security/default.nix`: who can get in

| Lines | What it does |
|---|---|
| 4–12 | SSH server on, firewall port open for it, but passwords disabled and root login forbidden. Only keys listed in `xyn.base.authorizedKeys` work. |
| 14 | Firewall on; nothing else is reachable from the network. |
| 17 | `sudo` always asks for your password. |

## Part 5. The hosts

### `hosts/vbox/default.nix`: the machine you have running

| Lines | What it does |
|---|---|
| 4–7 | Imports NixOS's VirtualBox image builder (which also installs Guest Additions for mouse integration and resizing) and the trusted SSH keys. |
| 9 | Hostname `xyn-vbox`. |
| 11 | The `.ova` file is called `xynos...ova`. |
| 15–24 | The virtual hardware baked into the appliance: VM name "XynOS" (what your VirtualBox title bar shows), 8 GB RAM, 6 CPUs, audio input on, 128 MB video memory. |
| 26 | Auto-login, which is why you landed straight on the desktop. |
| 28 | `mutableUsers = true` so `passwd` changes survive. |
| 30–34 | Test password `xyn` (change it with `passwd`) and the `vboxsf` group so you can read VirtualBox shared folders. |

### `hosts/vm/default.nix`

The same idea for a guest you install onto a virtual disk (QEMU, VMware or VirtualBox). Lines 14–23 say
where the disks are by label. Lines 37–50 configure `scripts/build-vm --run`, a quick QEMU window
that sends sound to your host speakers.

### `hosts/iso/default.nix`

A live USB image built on NixOS's graphical installer. Line 14 turns off our desktop module because
the installer brings its own. Important: its installer currently installs plain NixOS, not XynOS, so
don't install from it yet.

### `hosts/desktop/default.nix`: your real PC, later

| Lines | What it does |
|---|---|
| 6 | Imports `hardware-configuration.nix`, which today is a placeholder. On the real machine this file is generated by `nixos-generate-config` and lists your actual disks and drivers. |
| 13–14 | systemd-boot, and it won't touch your PC's existing UEFI boot entries. |
| 17–22 | NVIDIA driver for the RTX 5070. Blackwell cards need `open = true` (NVIDIA's open kernel module). Evaluating the current config gives driver 620.73.04 on kernel 6.18.65. |
| 23–28 | Allows exactly these two unfree NVIDIA packages and nothing else unfree. |
| 31 | Starts native audio at 128 samples; go lower only after measuring. |

## Part 6. Changing something, safely

The loop is always: edit in Git, check, build, try it in the VM, commit.

1. In WSL: `cd ~/projects/xynos && nix develop`.
2. Make a branch: `git switch -c try/my-change`.
3. Edit a `.nix` file.
4. `scripts/check`. This catches typos, failed assertions and formatting before you wait for a build.
5. Try it:
   - Rebuild the appliance (`scripts/build-vbox`) and re-import it, or
   - Push to the running VM over SSH, after following the runbook's SSH steps:
     `XYN_DEPLOY_ALLOW="localhost" scripts/deploy-vm developer@localhost xyn-vbox` (dry run), then
     add `--apply` to switch. (Port 2222 forwarding needs `NIX_SSHOPTS="-p 2222"`.)
6. If it misbehaves, reboot and choose the previous generation, or `sudo nixos-rebuild switch --rollback`
   in the guest.
7. Commit and open a PR.

Don't edit `/etc/nixos` inside the VM. Changes there aren't in Git and the next deploy erases them.
To try a program without installing it, run `nix shell nixpkgs#ardour` in the guest; it disappears
when you close the terminal.

### Exercises (easy to hard)

1. Find where the 128-sample buffer is set and work out its latency at 96 kHz. (Answer: 1.33 ms.)
2. Delete one `;` in `modules/audio/default.nix`, run `scripts/check`, and read the error. Notice it
   names the file and line. Put the `;` back.
3. In the guest, run `pw-top` while playing a sound with `speaker-test -c 2 -t sine`. Find the
   quantum PipeWire actually chose. Why isn't it 128?
4. Run `rtcqs` in the guest and read what it flags. Which items are VM-only?
5. Set `xyn.audio.quantum = 2048;` in `hosts/vbox/default.nix` and run `scripts/check`. Read the
   assertion message, then undo it.

## Part 7. Proposed config changes (not applied)

None of these are in this PR; each wants its own small PR so it can be reviewed and rolled back alone.

| # | Change | Where | Why |
|---|---|---|---|
| 1 | Set your real time zone, e.g. `time.timeZone = "America/Los_Angeles";` | `hosts/vbox`, `hosts/desktop` | Session timestamps, file dates and the clock match your day. Kept per host because `base` uses `mkDefault "UTC"` on purpose. |
| 2 | Name the OS: `system.nixos.distroName = "XynOS";` (and `distroId = "xynos"`) | new `modules/branding` | Boot menu, `/etc/os-release` and "About this system" say XynOS instead of NixOS. |
| 3 | Boot splash: `boot.plymouth.enable = true;` with a XynOS theme | `modules/branding` | Branded boot instead of scrolling text. Theme art comes from the design system thread. |
| 4 | SDDM login theme, Plasma colour scheme, wallpaper, cursor and fonts as Nix packages | `modules/branding` | The look becomes reproducible and versioned like everything else. Wait for the design tokens first. |
| 5 | Plugin search paths: `environment.variables` for `VST3_PATH`, `LV2_PATH`, `CLAP_PATH` pointing at the system profile and `~/.vst3` etc. | `modules/audio` | NixOS doesn't use `/usr/lib/vst3`, and the Maolan spike found its scanner sees nothing on NixOS without help. |
| 6 | Generate the real `hardware-configuration.nix` on the dedicated XynOS SSD | `hosts/desktop` | Only after a backup and your explicit go-ahead (AGENTS rule 1). |
| 7 | `xyn.audio.realtimeKernel = true;` on the desktop host, then compare `jack_iodelay` and xrun counts against the stock kernel | `hosts/desktop` | Decide by measurement. Musnix's `threadirqs` and limits may already be enough at 64–128 samples. |
| 8 | A native-audio module for your interface: e.g. pin the device's sample rate and disable its power-saving | new option under `xyn.audio` | USB interfaces sometimes drop out when the kernel autosuspends them. Needs the interface's USB ID. |
