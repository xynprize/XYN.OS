# VST3 scan skips symlinked bundles, so NixOS (and stow-style) installs find no plug-ins

## What happens (plugin-host 0.1.3)

`collect_vst3_plugins` (`src/vst3/host.rs`) skips every directory entry whose file type is a symlink. On NixOS a
profile that gets VST3 plug-ins from more than one package holds each bundle as a symlink into `/nix/store` (for
example `/etc/profiles/per-user/$USER/lib/vst3/*.vst3`), so the scan skips them, even when `VST3_PATH` points at that
directory. Setups built with GNU Stow or similar link farms hit the same problem.

## Suggestion

Follow a symlink when it points at a directory (`path.is_dir()` follows links), and keep a set of canonical paths
already visited so a link loop can't recurse forever.

Found while testing on NixOS with 0.1.3: the scan didn't find a store-linked bundle, and we worked around it by
copying the bundle out of the store.

---
Prepared with the help of an AI coding assistant (Claude Code).
