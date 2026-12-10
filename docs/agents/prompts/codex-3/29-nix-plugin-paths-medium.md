Effort: medium (block V, prompts 29 to 31)

# 29: plug-in paths on NixOS and the registry file

Branch: `codex/c3-plugin-paths`, from 28's branch.

On NixOS, plug-ins live under each profile in `NIX_PROFILES` (`lib/vst3`, `lib/lv2`, `lib/clap`) plus `~/.vst3`, `~/.lv2`, `~/.clap` and the standard `VST3_PATH`, `LV2_PATH`, `CLAP_PATH` variables. Build the search path from these, de-duplicate by real path, follow store symlinks safely.

Write the scan results to a registry file at `$XDG_DATA_HOME/xyn/plugins.json` (atomic replace, versioned schema) that Codex 2's daemon loads. Document the schema in `contracts/plugin-scan.md`.

Done when: a fake profile tree with symlinked store paths yields the right ordered search path, and the registry survives an interrupted write.
