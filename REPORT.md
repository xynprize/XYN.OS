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

