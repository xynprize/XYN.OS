# XynOS VM verification · 18 December 2026

Integration commit 0886980604fbdc2ffe2038477814a4a94b0e19c2 on hermes/vm-verify-1218 starts at origin/main e09f35b. See evidence/heads.txt and evidence/merge-<PR>.log. Merged #150, #142, #115, #116, #117, #148, #143 and #146 in order. Aborted #149 after a content conflict in docs/agents/codex-1.md. No subsequent merge attempted.

## Integration failures

FAIL here means the test image could not include the change. No runtime verdict can be inferred. All four rows share evidence/merge-149.log.

| PR | Result | Missing observations |
|---|---|---|
| #149 | FAIL | Piano fixes excluded by conflict |
| #152 | FAIL | PipeWire and ALSA file capture, stopped monitor RMS, stalls before and during recording, WAV preservation, playback, undo, reopen, next take, Stop latency |
| #151 | FAIL | VirtualBox package presence, three MIDI compilations, synth playback and RMS. Synth availability unknown |
| #135 | FAIL | Preview RMS and live drops on rack and playlist. No screenshots for either target. Review remains blocked |

## Execution

Windows worktree metadata uses a drive-letter path. WSL source was extracted with git archive of the exact integration commit piped to tar -xC in a temporary directory (evidence/source-dir). WSL ethan already belongs to kvm, /dev/kvm is root:kvm 0660 and Nix lists kvm. No permissions changed.

CI vm-test comprises audio-smoke, control-preview and daos-smoke. Build command for each attribute including look-vm.driver follows.

    nohup nice -n 10 nix --option max-jobs 2 --option cores 2 --extra-experimental-features nix-command --extra-experimental-features flakes build -L --no-link --print-out-paths .#checks.x86_64-linux.<attribute>

## Verified on the integrated subset

* PASS audio-smoke. The first run was interrupted after workspace tests (evidence/audio-smoke.log). The retry exited 0, including 1 kHz playback, sink monitor capture and JACK visibility (evidence/audio-retry.log).
* PASS #150 and #142 lifecycle suite, 11 passed, 0 failed, 1 ignored subprocess fixture. See Running tests/lifecycle.rs in evidence/audio-smoke.log. These ran in the Nix workspace build before guest boot.
* PASS #116 focus loss, text focus, Typing mode, disconnect and reader errors with simulated events. 16/16 in tests/piano.rs plus the Linux source unit test in evidence/audio-smoke.log. No claim of graphical shell interaction.
* PASS #116 guest access checks. In a disposable NixOS VM two uinput keyboards shared one injected serial with distinct paths. Both denied by default. After loading the module-generated rule only A opened, including through xyn-piano. Unplug removed the link without fallback to B. See evidence/seat1.log and evidence/piano-initial.nix. Run from the archived source with the Nix flags above replacing the flake attribute with --impure --file /absolute/path/to/piano-initial.nix.

* PASS #116 inactive seat denied new opens, restored on tty1, then unplug without fallback. See evidence/piano.nix and evidence/seat3.log, using the same --impure --file command. The earlier seat2.log failed fixture setup before the assertions. Retried after adding udev trigger, settle and a bounded wait. This checks new opens only. The uaccess grant covers other processes running as the active user, as demonstrated by head -c0.
* PASS on retry for control-preview (evidence/control-retry.log). First attempt failed at tests/nixos/control-preview.nix:62, see evidence/control-preview.log. Same command and source.

## Stack coverage

The Nix workspace ran 40 xyn-input tests. PASS for #115 modes (7), #117 keymaps (5), #148 macros (7), #116 Piano (16) and 5 unit tests. #143 and #146 were included in this regression run. No standalone replay or benchmark measurements. See evidence/audio-smoke.log. PR comment URLs are in evidence/comments.txt.

## Bugs found

Intermittent guest failure at tests/nixos/control-preview.nix line 62. Reproduce with the control-preview attribute on 0886980. After editing and playing through the preview service, xyn call project.save for demo.json returned exit 1 with /run/user/1000/xyn/control.sock reporting Resource temporarily unavailable (os error 11). One failure in two runs, cause unconfirmed. No product changes.

## Remaining guest checks

FAIL to complete daos-smoke (#150 and #142). Both builds interrupted before guest boot. The second reached the engine suite and printed over-60-second notices for a_refused_bundle_switch_restores_the_previous_live_wav_aliases and an_explicit_sampler_track_saves_and_reopens. No assertion verdict for either. See evidence/daos-smoke.log and evidence/daos-retry.log. The sampler CLAP suite passed 5 tests. This source predates #152.

All thirteen PRs received one comment each. See evidence/comments.txt.

## DECISION NEEDED

Authorize resolving the #149 documentation conflict on the integration branch or specify an alternative stack for #152, #151 and #135. The ordered stop rule prevents testing them in this image.

## Noticed, not changed

* The active user's other processes can open the selected keyboard. No per-application isolation. Existing descriptors after seat change were not tested.
* origin/main advanced after the initial checkout. Tests before the credits addition used 0886980.
* VirtualBox XynOS stayed saved. No snapshot or rebuild needed for WSL guest checks. No host permissions changed.

## Resume checkpoint

CONTINUE NEEDED: finish look-vm.driver (evidence/look.log), run its bin/nixos-test-driver -o with an absolute evidence/look-vm output directory, and retry daos-smoke if usage permits. Check for an existing nix process first. No desktop screenshots yet. Preserve 0886980 as the tested source. The current report and logs are on hermes/vm-verify-1218. Do not duplicate PR comments.

## Credits addition, December 19

Merged #71 (ee53d54) cleanly by explicit follow-up authorization. The follow-up image uses 2a94e7d88acba68c13c89101d3eeb534ec08c056, archived without REPORT.md and evidence/. Earlier checks remain on 0886980. The desktop retry uses 2a94e7d. Build audio-smoke.driver with the flags above, then use its bin/nixos-test-driver --test-script /absolute/path/to/evidence/credits.py -o /absolute/path/to/evidence/credits-out. This boots the shared XynOS NixOS configuration headless.

PASS on integration 2a94e7d including ee53d54. Built nix build -L --no-link --print-out-paths .#checks.x86_64-linux.audio-smoke.driver and ran its bin/nixos-test-driver --test-script "$e/credits.py" -o "$e/credits-out" ($e is the absolute evidence directory). The headless XynOS guest reached multi-user.target. UID 1000 developer listed /etc/xynos/credits/ and read CREDITS.md (3916 bytes), LICENSE (34020), THIRD-PARTY-RUST.md (93357), and system-packages.json (10285). JSON parsed with 86 package entries. Exit 0.

Local evidence on RXLA_PC_1 at D:/agent-wt/xynos-vm-verify/evidence/credits-build.log, credits.py and credits.log. Headless filesystem test, no screenshot.

## #152 Maolan monitor/stall recovery

Fetched origin/main at 5bf5f9071a92487e3ce05dc5dbb37c5c4d3ec900. Retained integration tip 79b6c73 and merged e07ba78 cleanly as c8febfb. This supersedes the earlier #152 integration failure. Archived HEAD excluding evidence and REPORT.md to /tmp/xyn152-c8 in WSL and started the throttled engine-maolan check. No build verdict at checkpoint.

| Check | Result | Evidence |
|---|---|---|
| PipeWire capture | FAIL to run | evidence/vbox152.log |
| Stereo ALSA file capture | FAIL to run | evidence/vbox152.log |
| Stopped monitor RMS and playhead | FAIL to run | evidence/vbox152.log |
| Stall before recording and phantom clips | FAIL to run | evidence/vbox152.log |
| Mid-take stall | FAIL to run | evidence/vbox152.log |
| WAV prefix preservation | FAIL to run | evidence/vbox152.log |
| Recorded playback | FAIL to run | evidence/vbox152.log |
| Undo | FAIL to run | evidence/vbox152.log |
| Reopen | FAIL to run | evidence/vbox152.log |
| Next take | FAIL to run | evidence/vbox152.log |
| Stop latency | FAIL to run | evidence/vbox152.log |
| Native capture and latency | NEEDS-HARDWARE | Requires authorized physical interface |

### Bugs found

No Maolan defect established. No guest assertions ran.

### DECISION NEEDED

XynOS saved-state restore appears frozen. SSH timed out before banner and the VirtualBox log stopped advancing. No reset. Decide how to recover the saved guest before resuming engine/maolan/README.md DAW-03 checks.

### Resume checkpoint, Dec 19

The first engine-maolan build was interrupted (evidence/build152.log). Retried from the same WSL archive with the same limits. VirtualBox still reported restoring at 08:18 EST. Despite the static VM log, VBoxHeadless PID 400 read counters increased from 1,544,648,833 bytes around 08:10 to 3,412,424,833 at 08:17:57. Waiting for restore without VM controls.

## #151 xyn-score

Job f148f2ea-228e-4b17-bece-7ad5e11df3c7. Fetched origin/main at 5bf5f90 (#153), advanced from e09f35b and unchanged since the #152 checkpoint. Merged #151 c615240 into 2b120ba as 557e431 on hermes/vm-verify-1218. Kept both credits and score path filters and checks in .github/workflows/ci.yml and scripts/check (evidence/merge-151.log). No product fixes. This run supersedes the earlier #151 integration failure.

Archived 557e431 excluding REPORT.md and evidence into WSL. From the extracted root, with e pointing to the absolute evidence directory, ran the throttled command in Execution with .#xyn-score and separately with --impure --file "$e/score151.nix" replacing the checks attribute. The disposable NixOS guest uses the compiler selected from xyn-vbox and test-only FluidSynth and FluidR3. Playback measures signed 16-bit stereo WAV samples normalized to full scale. No VirtualBox state changes or physical audio tests.

### Bugs found

No product defect established. Windows archive conversion reproduced three golden comparison failures in packages/xyn-score/test/golden/*.events.golden with git archive under core.autocrlf=true (evidence/score151-build.log and evidence/score151-vm.log). The index had LF and the first export had CRLF. Re-exported with git -c core.autocrlf=false archive 557e431 -- . ':!evidence' ':!REPORT.md' and extracted to a fresh directory. All 30 package tests passed in the VM build (evidence/score151-lf.log). No golden files edited.

First LF guest run failed at fixture setup because the harness referenced a WSL-only path. The corrected evidence/score151.nix references the flake store path. The VirtualBox profile assertion passed before boot.

### Final results

PASS VirtualBox profile. xyn.apps.score enabled and exactly one xyn-score in environment.systemPackages. Guest resolved the same compiler. PASS package suite 30/30 (evidence/score151-lf.log). Final VM run exited 0. See evidence/score151-retry.log for the package path, MIDI SHA-256 hashes and offline FluidSynth playback measurements.

| Example | MIDI build | Synth playback | RMS |
|---|---|---|---|
| 01-arpeggio | PASS | PASS | 0.027052 |
| 02-chords-and-layers | PASS | PASS | 0.032141 |
| 03-polyrhythm | PASS | PASS | 0.010473 |

No decision needed for #151.

## #135 sample browser

Job f1583ca9-b1a0-41b7-ab4d-bbcbf3cca6ae. Fetched origin/main at 5bf5f90, advanced from e09f35b and unchanged since #151. Integrated #135 head 27e73f6 into 078d3ca as f722fce without conflicts (evidence/merge-135.log). This rerun supersedes the original #135 exclusion. No product edits.

Exported with git -c core.autocrlf=false archive f722fce -- . ':!evidence' ':!REPORT.md' to /tmp/x135f722 in WSL. Used the throttled Execution command above with look-vm.driver. Test harness evidence/live135.py uses the stock guest with a generated 12-second 1 kHz mono WAV, a live shell.json update, tablet input through QMP and PipeWire sink-monitor capture. The silent control service handles project edits. Browser audition uses the shell's external player.

### Live results

PASS look-vm.driver build and 139 shell tests (evidence/build135.log). First session interrupted after folders135.png (interrupted135.log). Fresh session exited 0 after collecting observations (run135.log). The driver exit status covers collection only. Paths below are relative to evidence/.

| Check | Result | Evidence |
|---|---|---|
| Live folder refresh | PASS | open135.png shows Test Kit and Tone.wav |
| Stock preview | FAIL | silent135.log, silent135.wav, silent135.png and run135.log. Monitor RMS 0.000000 despite the visible waveform |
| Rack drag | PASS | rack135.png and first project.get in run135.log. Tone instrument created |
| Playlist drag | PASS | clip135.png and last project.get. New Tone audio track, clip starts at bar 3 (sample 192000), length 576000 samples |
| Diagnostic preview with temporary guest PATH | PASS | preview135.png, preview135.wav, rms135.log and pw-play PID 2080 in run135.log. Left channel RMS 0.000000 before click, 0.176775 at 1 kHz from 4 to 10 seconds, 0.142048 overall |

Run the driver from the last line of build135.log with bin/nixos-test-driver --test-script "$e/live135.py" -o /tmp/out135 where e is the absolute evidence directory. actions135.txt records the inputs. The rack import added a browser row, so the first playlist attempt toggled the folder (playlist135.png). Reopened and dragged from y=188 for clip135.png. Preserve the first preview135.wav and PNG as silent135.* before the second capture overwrites them. Run python3 evidence/rms135.py on each WAV. The stock recording fails the tone assertion.

### Bugs found

Stock audition fails in modules/look/default.nix:128 and shell/app/src/browser.rs:204. In look-vm, add a folder containing a WAV, expand it and click the file. The waveform appears but the monitor stays silent. The running xyn-shell.service PATH lacks pw-play, paplay and aplay. The interactive user has pw-play. A runtime-only systemd user drop-in adding the system and user binary paths, followed by a shell restart and another click, produced the expected tone. No product changes. Follow up on the service PATH before approval. Separately, the known custom --projects root mismatch in shell/app/src/browser.rs remains untested. This run used the default projects root.

## daos-smoke for #150 #142

Job 3bb5ce12-b693-4bff-b6c9-a1416a4682be. Fetched origin/main at 5bf5f90, advanced from e09f35b and unchanged since #135. Tested integration HEAD 2d362560f1e7c18070d0c0fba5a06062489ff96a without merging main. Exported with git -c core.autocrlf=false archive HEAD -- . ':!evidence' ':!REPORT.md' into /tmp/daos3bb5 in WSL. Ran the throttled Execution command above with attribute daos-smoke.

| Check | Result | Evidence |
|---|---|---|
| a_refused_bundle_switch_restores_the_previous_live_wav_aliases | PASS | evidence/daos3bb5.log |
| an_explicit_sampler_track_saves_and_reopens | PASS | evidence/daos3bb5.log |
| First daos-smoke attempt | FAIL before guest boot, Maolan library tests 66 passed and 1 failed | evidence/daos3bb5.log |

### Bugs found

In engine/maolan/src/tests.rs:1085-1113, a_source_replaced_at_its_path_is_not_played_as_the_original failed at the success assertion in line 103. To reproduce, run the above attribute. Undo a clip placement, replace take.wav with different audio of equal length, then redo. The first refusal is expected. Write back the original bytes and redo again. The second redo returned LoadFailed with a SHA-256 mismatch instead of restoring the clip. Cause unconfirmed. No product edits.

### Retry and guest isolation

FAIL unmodified CI retry for both PRs. Same assertion, 66 passed and 1 failed, both previously interrupted tests passed again (evidence/daos3bb5-retry.log). Neither stock build booted.

For a separate guest verdict, ran bash evidence/daos3bb5.sh from the worktree in WSL. It copies the archive and adds a test filter only in the temporary copy (evidence/daos3bb5.diff). The library reported 66 passed and one filtered. The first diagnostic guest run was interrupted during CLAP discovery after socket and real-time checks (evidence/daos3bb5-guest.log). Retried the Execution command unchanged from /tmp/daos3bb5-guest. No guest assertions modified.

### Final verdict

Both #150 and #142 share this integration result. FAIL stock daos-smoke twice before boot. PASS diagnostic guest, exit 0, 15/15 subtests in evidence/daos3bb5-final.log. Guest recordings and diagnostics are in evidence/daos3bb5.tgz. This supersedes the interrupted Dec 18 result for these checks.

| Guest check | Result |
|---|---|
| Tone fixture, daemon socket, real-time scheduling and locked memory, CLAP discovery | PASS |
| Control API project creation and tone playback | PASS |
| Gain, pan, clip removal, mute and trim | PASS |
| Input arming and recording or explicit refusal | PASS |
| Project recovery after service restart | PASS |
| Mid-play device loss and recovery | PASS |
| Late device availability | PASS |

No hardware or VM recovery decision needed for these PRs. The WAV redo failure remains open.

## #135 stock sample preview fix

Job 32eae2f7-b9d7-4c05-8adc-279c09783c71. PASS on PR head 86dfc2dd1e49c66f27c22c973bdb4a3e74feb0d4. This supersedes the stock preview failure above. The original integrated guest measured 0.000000 RMS because the shell user service could not resolve any player. The fix places pkgs.pipewire on that unit's PATH. No global change or guest override.

Built the PR head alone from an LF git archive in WSL Ubuntu with nix build -L --no-link --print-out-paths .#checks.x86_64-linux.look-vm.driver. The first build passed 139 shell tests before interruption. The retry completed. The default nixos-test-driver exited 0 including the new check resolving pw-play with the running shell's PATH. GitHub check, engine-maolan and shell-look passed.

Replayed live135stock.py (the original live135.py with actions135stock.txt stopping before the override) via the driver's --test-script option. Evidence under evidence/stock135 includes build, retry, look and stock logs, screenshots and preview135.wav. The shell resolved PipeWire 1.6.11's pw-play and PID 1822 played Tone.wav. Running evidence/rms135.py on the sink capture measured left-channel RMS 0.000000 during the first second, 0.176775 at 1 kHz over seconds 2-7 and 0.158007 overall. This is VM playback evidence only.

The rack drop created the Tone instrument. The original playlist coordinates missed because the imported sample shifted down and the recorded folder click collapsed Test Kit.

PASS on a fresh stock guest with live135drag.py and actions135drag.txt. Dragging the shifted row from (49,188) to (636,205) created the Tone audio track alongside the Tone instrument. The final project.get confirms a clip starting at sample 192000 (bar 3) with length 576000 samples. See evidence/stock135/drag/clip135.png and fix135drag3.log in that directory. Driver exit 0.
