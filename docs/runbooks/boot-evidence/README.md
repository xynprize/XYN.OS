# XynOS startup in VirtualBox

On a normal boot the BIOS shows the XynOS mark, GRUB stays hidden and
Plymouth plays the hand animation. Tap **Esc** as the BIOS finishes for
**XynOS - All configurations**. The [runbook](../windows-wsl-virtualbox.md#startup-and-recovery)
explains how to install the optional firmware image and recover an older system.

## Screens

| Surface | Before | After | Observation |
|---|---|---|---|
| VirtualBox BIOS | [Oracle](before-firmware.png) | [XynOS](after-firmware.png) | VirtualBox reads a BMP on the host. New OVA settings suppress the stock logo without embedding a host path. |
| GRUB | [NixOS](before-menu.png) | [XynOS](after-menu.png) | The five-second visible menu becomes a three-second hidden timeout. The after image shows the result of pressing Esc. |
| Rollback | [History](before-history.png) | [History](after-history.png) | The theme and titles include older generations. The number and date still identify each one. |
| Kernel | [Text](before-kernel.png) | [Graphics](after-kernel.png) | The dark frame is intentional. A [manual history boot](manual-kernel.png) showed early decompressor text before Plymouth. |
| Initrd | [Print](before-splash.png) | [Hand](after-splash.png) | Existing Plymouth frames. Startup messages remain available in the journal. |
| Failed root check | [Locked prompt](before-recovery.png) | [Recovery steps](after-recovery.png) | The installed system gives instructions without granting a shell. These two frames use a separate QEMU fixture. |
| Console | [tty3](before-tty.png) | [tty3](after-tty.png) | The issue banner identifies the system and tty. The hostname was already `xyn-vbox`. |
| Session | [Plasma](before-plasma.png) | [Plasma](after-plasma.png) | Automatic login skips the greeter. The existing Plasma splash resolves to the XynOS mark. |
| Music workspace | [Desktop](before-desktop.png) | [Desktop](after-desktop.png) | The shell and xynd both reported active. An existing terminal window was restored in some sessions. |
| KDE Info Center | [NixOS](before-info.png) | [XynOS](after-info.png) | The name and icon come from OS metadata. `ID_LIKE=nixos` and `/etc/NIXOS` preserve compatibility. |
| Restart | [Before](before-restart.png) | [After](after-restart.png) | The existing Plymouth theme also plays when leaving the session. |
| Shutdown | [Before](before-shutdown.png) | [After](after-shutdown.png) | The before frame uses the light guest with the same Plymouth theme. |

## Method and limits

VirtualBox 7.2, BIOS, VMSVGA and 5120 MiB. The baseline was main
`fea2c30a` (system prefix `lym3fckv`). The first branded image
(`5nq66wpc`) supplied the console and normal boot captures. Opening the
menu exposed a GRUB theme error. After removing the empty terminal border
setting, `ylpk3mji` booted through the generation menu and restarted
normally. The guest was shut down cleanly and the earlier 3072 MiB light
configuration restored. The tested image is in snapshot `X3-verified`.

The six-vCPU baseline cold boot worked, but a restart stalled. A six-vCPU
branded boot reported an RCU stall on CPU 5. The final desktop and restart
checks used two vCPUs. The cause is unresolved. The shipped CPU count is unchanged.

These are diagnostic system builds. The WSL build of unmodified main failed
the Maolan test for replacing and restoring a WAV at the same path. Both
comparison builds used X1's distinct modification time for the restored
fixture only. No test assertions, production audio code or audio settings
changed in the comparison. The fixture adjustment is outside this branch.

For the recovery comparison, boot each system's kernel and a copy of its
initrd in QEMU with KVM, q35, two CPUs, 1536 MiB, standard VGA and a disposable
32 MiB ext4 image labelled `nixos` in snapshot mode. Append a compressed newc
archive containing the following drop-in under the initrd's resolved
`/etc/systemd/system/systemd-fsck-root.service.d/` directory. Use the
absolute path of `false` from the image's coreutils package.

```ini
[Service]
ExecStart=
ExecStart=/path/to/coreutils/bin/false
```

Keep the normal kernel arguments and add `init=<system>/init`. This triggers
the generated root check's failure path. Capture the display before sending
Ctrl+Alt+Del once with QEMU's `-no-reboot`. The test never attaches the studio
disk. A system rollback cannot repair damaged project files.
