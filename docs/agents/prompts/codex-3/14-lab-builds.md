Effort: xhigh (block F, prompts 14, 15 and 16)

# 14: Plugin Lab build registry (docs/06-plugin-lab.md "Essential workflow")

Branch: `codex/c3-lab-builds`, cut from `origin/codex/c3-contracts` (your chain 1 head). Merge `origin/main` in first and push. New crate `crates/xyn-plugin-lab`.

A plugin developer builds a Linux VST3 and XynOS has to know exactly which build it is testing. Build the registry that records each build as an immutable version.

- A build record holds: SHA-256 of the bundle contents (reuse 12's discovery hashing, don't write a second one), source commit if supplied, format (VST3 now; CLAP and LV2 as enum values that are refused as unsupported), architecture (x86_64 only), plugin class UIDs and vendor version from the bundle's moduleinfo (reuse `decode_moduleinfo`), declared dependencies, and registration time from an injected clock.
- Records never change after registration. Registering the same content again returns the existing record. Two builds that claim the same class UID and vendor version but differ in hash are both kept and reported as a duplicate group; a project picks one by build hash, never by name or version alone.
- Publication: a build directory is only registered once it is complete. Accept either an explicit `register(path)` call, or a watched drop directory where a build appears by atomic rename of a finished directory. Anything that changes size or hash between two looks (injected clock, configurable settle time) is not registered yet. Never scan a half-written bundle. Poll with an injected clock rather than adding a filesystem-watcher dependency; note in the README where an inotify adapter would plug in.
- Keep the registry as a small JSON store with the same atomic-write, descriptor-relative, no-symlink rules 06 uses for quarantine state. Corrupt or newer-format stores are kept beside the active file, as 06 does.
- Queries: by hash, by class UID (all builds, newest first), duplicate groups, and "previous build of this plugin" for 15. State the Big-O of each.

Done when tests cover: registering a generated fake bundle, re-registering the same content, a duplicate UID and version with different content, a half-written bundle ignored until it settles, a rename into the drop directory registered once, symlinks and traversal refused, an unsupported format refused, store round-trip, and a corrupt store preserved. Fake bundles are generated in tests; hand-written moduleinfo fixtures are CC0-1.0 under `tests/fixtures/lab/`.
