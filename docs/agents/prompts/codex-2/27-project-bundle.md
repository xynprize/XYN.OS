Effort: high (block E, prompts 24, 25, 26 and 27)

# 27: Project bundle, named snapshots and missing plugins (docs/07-runtime.md "Proposed project bundle" and P0 snapshots)

Branch: `codex/c2-bundle`, from 26's branch.

- A `.xyn` project directory: `project.json` (the checkpoint), `environment.lock.json` (schema version, sample rate, every plugin descriptor ID with its build hash and manifest version, and every asset's SHA-256), `assets/`, and `history/` holding named snapshots and the existing journal, with the lock sidecar inside the bundle too. Follow the layout in docs/07-runtime.md where it gives one. `project.open` still opens a bare schema 7 checkpoint and offers `project.saveAs` into a bundle.
- `project.snapshot.create` with a name writes a read-only copy of the current checkpoint into `history/`, with its time and revision. `project.snapshot.list`. `project.snapshot.restore` never overwrites: it opens the snapshot as a new unsaved project the user saves elsewhere. Up to 256 snapshots; refuse past that.
- Missing plugins: when open finds an FX descriptor the host hasn't registered, keep the instance as a placeholder that holds its parameters and opaque state reference untouched, reports `missing: true` with the descriptor ID, passes audio through as bypassed in the mock, refuses parameter edits with a clear error, and saves back byte-for-byte. Removing or replacing it is an ordinary edit.
- Asset audit: `project.audit` lists missing, moved or changed assets and missing plugins without changing anything.
- All file work uses the existing descriptor-relative, no-symlink rules, atomic rename and directory sync.

Done when tests cover: save-as into a bundle and reopen, environment lock contents, snapshot create, list and restore-as-copy, the snapshot limit, a project with a missing plugin opening, editing other things, saving and keeping the placeholder byte-identical, audit results for each case, and symlink and traversal attempts refused. Update `contracts/control-api.md`.
