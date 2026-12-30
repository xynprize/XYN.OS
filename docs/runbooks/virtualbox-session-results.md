# X1 VirtualBox measurements, 29 December 2026

## Recovery

The old disk log on the hard drive and a fresh boot on the SSD both reported
`VERR_VD_READ_OUT_OF_RANGE`. The base VDI's allocation map referenced 14,966
one-MiB blocks but the file contained only 14,962 after its two-MiB header area.
Virtual blocks 14426–14429 hit EOF. An SSD alone could not fix this.

After verifying both folders matched in size (27,174,595,679 bytes), the SSD copy
was registered and snapshotted. Alpine 3.24.4 booted from ISO. With the ext4 root
unmounted, `e2fsck -pf /dev/sda1` cleared dirty orphan file block 0 (inode 12),
left optional extent optimizations alone and returned 1. A read-only pass returned
0 but the guest still logged I/O errors at sector 29544448.

The partition starts at sector 2048. The missing range maps to ext4 blocks
3692800–3693823. `debugfs` traced them to inode 2621550, entirely inside its
**unwritten** extent 3692752–3694766. Only after this check and clean shutdown,
the missing four MiB were appended as zeros to the SSD copy and read back.
No existing bytes were overwritten. This repair is specific to that unwritten
extent. The original backup remained untouched.

After a cold ISO boot, `e2fsck -fn` completed all five passes on the unmounted
root (835077 files, 6433854 blocks, exit 0). Reading all four MiB returned 0
without another VirtualBox range error. The guest then booted into the Music
shell as developer. Maolan 0.4.29 reported PipeWire at 48000 Hz and 1024 frames,
and `xyn call engine.status '{}'` returned running.

## Recovered Plasma baseline

Six vCPUs, 8192 MiB, VMSVGA without 3D, 1280 × 800. Installed system store prefix
`g8qgbz69` and shell `y1jgy8yb`. Its Git revision is unverified. Each state settled
for three minutes before a 20-second `scripts/measure-session` sample. Sorted by
idle proportional memory. CPU percentages are fractions of one logical CPU.

| Process | Idle MiB | Demo MiB | Idle CPU % | Demo CPU % |
|---|---:|---:|---:|---:|
| Plasma shell | 332.0 | 333.2 | 0.15 | 0.05 |
| Akonadi (16 processes) | 254.0 | 254.6 | 0.10 | 0.00 |
| KWin | 180.9 | 181.0 | 3.05 | 0.30 |
| MariaDB | 74.7 | 74.7 | 0.10 | 0.00 |
| Konsole | 36.2 | 36.3 | 0.00 | 0.00 |
| xynd-maolan | 31.6 | 31.6 | 2.30 | 1.30 |
| Xyn shell | 29.1 | 34.4 | 83.67 | 89.76 |
| WirePlumber + PipeWire + Pulse compatibility | 26.4 | 26.4 | 0.30 | 0.05 |
| Baloo + idle monitor | 14.8 | 15.1 | 0.05 | 0.00 |

| Memory (MiB) | Idle | Demo |
|---|---:|---:|
| Guest total minus available | 1354.3 | 1349.3 |
| Guest swap used | 0 | 0 |
| Windows VBoxHeadless working set | 4210 | 4371 |
| Windows VBoxHeadless private bytes | 8394 | 8393 |
| Windows VmmemWSL working set | 1357 | 1467 |

The largest desktop processes account for most of the guest memory. The Xyn
shell dominates CPU even at rest. This sample cannot separate drawing from
polling. The built-in demo uses a silent engine, with xynd still running. Space
started playback and the visible position advanced from bar 1 to bar 93. The
demo reported a missing Inter font and drew into part of the window. These
figures do not measure audio latency. Windows private bytes include committed
memory outside the working set. WSL and VirtualBox run in separate processes.

`systemd-analyze time` reported 2.179 s kernel + 5.756 s initrd + 8.736 s
userspace = 16.672 s. Blame listed DMI at 7.817 s, serial devices up to 7.654 s
and the root partition at 5.792 s. Those waits overlap.

## Matched session comparison, 30 December

**Light met both memory goals.** Idle use fell from 1,348 MiB to 440 MiB
(67%). The Windows VM working set fell by about 2.73 GiB. Both desktop
services and the allocation changed, so the working set difference includes
both effects. The shell still used most of a core. Only the separate redraw
change in [PR #155](https://github.com/xynprize/XYN.OS/pull/155) brought idle
shell CPU below 1%. Playback remains CPU intensive.

### Method

One guest at a time, six vCPUs, 1280 × 800, VMSVGA without 3D, the same
virtual disk, HDA output and PipeWire. Each condition ran for at least three
minutes before a 20-second sample. Idle uses the linked shell. Demo uses
`xyn-shell --demo` with Space and a visibly advancing counter, with xynd
still running. This is visual playback with the internal silent engine.
The live service separately reported running at 48 kHz and 1024 frames.
No microphone capture, hardware latency test or listening assessment.

| Case | Source | RAM | System prefix | Shell prefix |
|---|---|---:|---|---|
| Plasma | fea2c30a | 8192 MiB | lym3fckv | 5hzadhmf |
| Light | #154 session changes | 3072 MiB | jwd4hsqq | 5hzadhmf |
| Light + #155 | Local test branch with 5fe5069 | 3072 MiB | wzxanvfs | f2k8lrzy |

All three used the same Maolan package (`axjfijc0`). On WSL the unmodified
Maolan test for replacing and restoring a WAV failed twice on redo. These
three diagnostic builds assigned a distinct modification time to the
restored test fixture. All 67 Maolan tests then passed without changing
assertions, production code or audio configuration. That fixture adjustment
and #155 are absent from this branch. The editor probe was rebuilt separately.

### Results

Each process cell shows **PSS in MiB / CPU percent**, with 100% equal to one
logical core, sorted by Plasma idle PSS. A dash means no matching process.
PSS attributes shared pages proportionally. It excludes kernel allocations.
The desktop processes, including the 16 Akonadi processes in the recovered
baseline, explain most of the memory reduction. The engine remained small.

| Process | Plasma idle | Plasma demo | Light idle | Light demo | +155 idle | +155 demo |
|---|---:|---:|---:|---:|---:|---:|
| Plasma shell | 335.1 / 0.05 | 335.4 / 0.05 | — | — | — | — |
| Akonadi | 254.3 / 0.05 | 255.0 / 0.00 | — | — | — | — |
| KWin | 182.7 / 3.90 | 188.8 / 0.20 | — | — | — | — |
| MariaDB | 74.3 / 0.05 | 74.3 / 0.00 | — | — | — | — |
| Konsole | 36.1 / 0.00 | 36.2 / 0.00 | — | — | — | — |
| xynd-maolan | 31.9 / 1.55 | 31.9 / 0.90 | 32.4 / 2.30 | 32.5 / 1.40 | 34.8 / 2.35 | 34.8 / 2.55 |
| Xyn shell | 29.2 / 84.27 | 34.3 / 90.95 | 31.7 / 86.71 | 36.4 / 91.80 | 31.6 / 0.05 | 35.4 / 84.72 |
| PipeWire, Pulse compatibility and WirePlumber | 26.4 / 0.20 | 26.4 / 0.05 | 27.3 / 1.40 | 27.3 / 0.65 | 27.2 / 0.70 | 27.2 / 0.70 |
| Xwayland | 23.6 / 0.00 | 23.6 / 0.00 | 45.3 / 0.00 | 45.3 / 0.00 | 45.3 / 0.00 | 45.3 / 0.05 |
| Baloo | 15.4 / 0.05 | 15.8 / 0.00 | — | — | — | — |
| Sway | — | — | 19.5 / 0.15 | 19.5 / 0.05 | 19.4 / 0.00 | 19.4 / 2.75 |

| Memory in MiB | Plasma idle | Plasma demo | Light idle | Light demo | +155 idle | +155 demo |
|---|---:|---:|---:|---:|---:|---:|
| Guest total minus available | 1348.1 | 1341.8 | 440.0 | 444.0 | 446.0 | 446.9 |
| Windows VM working set | 4400.5 | 4407.0 | 1604.5 | 1614.0 | 1601.1 | 1606.1 |
| Windows VM private bytes | 8395.1 | 8393.6 | 3184.5 | 3183.1 | 3186.6 | 3185.8 |
| VmmemWSL working set | 2982.0 | 2569.5 | 2852.7 | 2368.5 | 2642.8 | 2201.1 |

Swap use was zero throughout. VmmemWSL includes other Linux workloads and
changes independently. The VM runs in VBoxHeadless. Do not add private bytes
to the working set or use either as guest process memory.

| Boot in seconds | Kernel | Initrd | Userspace | Total | DMI | Longest serial wait | Root partition |
|---|---:|---:|---:|---:|---:|---:|---:|
| Plasma | 2.252 | 5.693 | 10.062 | 18.007 | 8.776 | 8.475 | 6.590 |
| Light | 1.151 | 5.431 | 8.311 | 14.894 | 7.293 | 7.071 | 5.141 |
| Light + #155 | 1.184 | 6.555 | 8.037 | 15.777 | 7.018 | 6.897 | 4.696 |

These are single boots. The last three columns come from `systemd-analyze
blame`, overlap and cannot be summed. A separate attempt to boot the older
recovered Plasma generation at 3 GiB stalled. Its state was saved before
returning to a clean snapshot. The cause of that stall is unconfirmed.

### Interaction checks

- The light guest logged in as developer on tty1. Sway and graphical session
  targets, xyn-shell, xynd, PipeWire and WirePlumber were active. No Plasma,
  SDDM, Akonadi, KDE Connect, Discover or Baloo processes appeared.
- F6, F7 and F9 opened the channel rack, piano roll and mixer. Space ran
  the demo. The Wayland clipboard round-tripped text. Sway changed scale
  from 1 to 1.25 (1024 × 640 logical) and back. Some views left unused space
  below the shell at 1280 × 800.
- Opened and cancelled the GTK file chooser through its portal backend and
  qpwgraph's Qt Open Patchbay File dialog through Ctrl+O.
- On a second workspace the linked shell ran under Xwayland with
  `XYN_SHELL_EDITOR=1` and Wayland display variables unset for that process.
  The editor stand-in passed all six checks on light. It stayed visible,
  received pointer and keyboard input, then closed with zero residual
  pixels and the shell accepted both inputs again. The separate #155 guest
  missed an editor key once and passed on retry. An earlier exploratory
  run against the detached demo left stale pixels. Use the linked shell
  for this check. A real hosted plug-in editor remains unverified.

**DECISION NEEDED** — Keep the physical-machine default on Plasma under
ADR 006 unless the owner approves a change after native testing. The 908 MiB
idle reduction here is specific to this VM and its startup services.
