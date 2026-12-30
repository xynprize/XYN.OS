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
| Windows VmmemWSL working set | 1357 | 1466 |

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
