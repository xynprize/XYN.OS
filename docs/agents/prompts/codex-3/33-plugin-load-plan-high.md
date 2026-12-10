Effort: high (block Y, prompts 32 and 33)

# 33: from a registry entry to a plug-in the engine may load

Branch: `codex/c3-load-plan`, from 32's branch.

Codex 2's prompt 40 hands the engine a `PluginLocation` (plug-in ID, format, path, SHA-256, quarantined). Before Claude's Maolan adapter loads anything, one function in `xyn-plugin-scan` must say yes or no:

- `load_plan(registry, plugin_id) -> Result<LoadPlan, LoadRefusal>`: re-hash the file or bundle (bounded, same limits as the scanner), refuse a hash that no longer matches the registry, a quarantined entry, a format the host can't load (CLAP first; Maolan 0.4.29's host loads CLAP; check its docs before adding LV2), and a path outside the scanned roots after resolving links. `LoadPlan` carries the exact path, format, class ID within the module, and the scanner's declared ports.
- Plug-in state blobs: `validate_state(plan, bytes) -> Result<(), StateRefusal>` with a size cap and the plug-in's ID recorded in the blob header, so a project can't feed one plug-in's state to another.
- Typed refusals the Control API can show the user.

No engine code and no `unsafe`. Tests with fixture registries and files: changed hash, quarantined entry, symlink escaping the roots, oversize state, state for another plug-in.

Done when: tests pass, `contracts/plugin-scan.md` documents both functions, and the notes file says what the adapter calls and when.
