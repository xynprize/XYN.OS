Effort: high (block Y, prompts 32 and 33)

# 32: review fixes on chain 4 (25c, 29a, 30a)

Branch: `codex/c3-review-fixes-4`, cut from `origin/codex/c3-chain4-contracts`.

Each fix gets a regression test that fails before the fix.

25c (CI red on #103 and every PR above it):
- `preauthorization_failure_reports_typed_stage_after_control_eof` writes a `#!/bin/sh` launcher that runs `sleep`. The supervisor clears the launcher's environment, and the Nix build sandbox has no `sleep` on sh's default PATH, so "sleep: not found" reaches stderr before the report line, the header never parses, and the result is `SandboxSetup`. Claude reproduced it by renaming the command. Launcher fixtures must not depend on PATH: resolve `sleep` to an absolute path from the test process's PATH when writing the script, or use only shell builtins. Check every other launcher fixture for the same pattern. Never skip or ignore the test.

29a (Devin on #111):
- Red: one LV2 directory with a symlink inside or no regular `manifest.ttl` makes `discover_installation` fail, and the scan returns no candidates at all. Record it as a per-bundle exclusion and keep walking; don't follow an internal link to make a bundle pass.
- Yellow: LV2 inspection starts its own entry count and depth, so bundle contents escape the scan-wide limits. Share the walker's budget and pass the bundle's depth; keep separate accounting for standalone inspection and staging.

30a (Devin on #112):
- Red: `xyn-plugin-scan` refuses the whole registry when discovery hits one broken artifact (an LV2 bundle without its manifest, malformed VST3 metadata, an over-limit CLAP file). Record per-artifact rejections, publish the healthy plug-ins, mark the scan partial (exit 1), and keep whole-run refusal for failures that stop traversal or publication. Test a healthy CLAP beside a broken LV2.
- Yellow: `xyn-trace --follow | head -n 1` on an idle graph never exits: a closed stdout is noticed only on the next write. Watch the pipe for peer closure while waiting, without writing extra lines; test that the helper exits and reaps its monitor.
- Yellow: the helper's graph JSON drops ambiguous node observations, their ports and link member indices, so two different routings print the same JSON. Include them in canonical order; add a fixture that rewires a link between members sharing a key.

Done when: every item has its test, `scripts/check` passes, and the notes file lists each fix with its test name.
