# Codex 2 notes

Prompt 14 (Codex 1 chain) was finished by Codex 2; see `docs/agents/codex-1.md`.

Chain: `docs/agents/prompts/codex-2/` (start at `00-README.md`). Add a done entry here after each prompt.

### Chain 15 done

- Branch `codex/c2-mixer-buses`, implementation `a788a14`. T07 and the T10 model work add typed tracks, one master, reversible bus/send edits, cycle paths across all mixer edges, and control-plane plugin path and compensation estimates.
- Checkpoint schema 3 migrates schema 1 and 2, preserves track IDs and adds a master and an empty sends map. An unconnected main output feeds master. The latency adapter reports applied instance samples on the control thread. No dependencies or licence changes.
- Rust 1.99.1 passed `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, `cargo test --workspace --locked --offline` (52 passed, zero failed), and `cargo build --workspace --locked --offline`.
- Pending: Claude runs `scripts/check` and opens the stacked draft PR for architect review. Native audio compensation remains unverified. Revert the implementation commit to roll back and use a schema 1 or 2 checkpoint backup with the older service.

### Chain 16 done

- Branch `codex/c2-journal`, stacked on mixer handoff `cced0c0`. Implementation `dea39e5`. T13 adds per-edit journal fsync, validated prefix recovery, atomic checkpoint replacement, read-only open, and explicit takeover of a stale writer lock. The kernel lock prevents takeover while a writer is active.
- Schema 4 adds the checkpoint revision. Schema 3 migration is covered, and earlier projects retain their mixer and timeline migrations. The journal records normalized edits and undo/redo model replacements as data. No dependencies or licence changes.
- Rust 1.99.1 passed `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, `cargo test --workspace --locked --offline` (62 passed, zero failed or ignored), and `cargo build --workspace --locked --offline`. Tests cover abrupt subprocess exit, torn tails, corrupt middle records, interruption after checkpoint rename, live and stale locks, read-only recovery, and journal write failure.
- Pending: Claude runs `scripts/check` and opens the stacked draft PR for architect review. Verification used a local Linux filesystem and a mock engine. To roll back, revert the implementation and restore a schema 3 checkpoint backup. Retain schema 4 checkpoints and their sidecars for recovery with the current service.
- Block A complete. Paused before prompt 17.

### Chain 16a done

- Branch `codex/c2-journal`, implementation `96f43e6` after merge `79343a9`. Added a dedicated mixer latency query and revision-checked snapshot paging. The bare XynScript `master` selector is separate from user track labels.
- Restoring the old snapshot sizing and name lookup made the corresponding regressions fail. With both fixes, Rust 1.99.1 fmt, Clippy and 63 locked tests passed. No dependencies or licence changes. Pending: Claude runs `scripts/check`. Revert the implementation commit to roll back.

### Chain 16b done

- Branch `codex/c2-journal`, implementation `603db1e`. Explicit flock release now covers both writer drop and failed initialization after lock acquisition. Checkpoints store coverage of the old journal by checkpoint identity, last revision, byte length and CRC-32. A foreign, higher-revision checkpoint cannot erase a journal on the strength of revision numbers.
- Pre-fix runs reproduced the inherited descriptor race and both unsafe coverage cases. The fixed journal suite passed 100 consecutive runs with four test threads. Rust 1.99.1 fmt, Clippy and 66 locked tests passed. No dependencies or licence changes. Pending: Claude runs `scripts/check`. Revert the implementation to roll back and retain checkpoint and journal backups together.

### Chain 16c done

- Branch `codex/c2-journal`, implementation `b19322b`. Checkpoint storage now has a separate 2 MiB limit. Live and recovered undo/redo share the canonical model size check. Raw checkpoints reject duplicate keys at any depth and require an object project. XynScript rejects aliases that shadow built-in selectors.
- Before the fixes, regressions failed for paged undo, save of a migrated model, malformed current checkpoint input, and the reserved CLI alias. Rust 1.99.1 fmt, Clippy with warnings denied, locked build and all 70 locked workspace tests passed with the fixes. No dependencies or licence changes. Pending: Claude runs `scripts/check`.
- Revert the implementation to roll back and retain the checkpoint and journal together. Older builds cannot open checkpoints above their former 1 MiB limit.

### Chain 17 done

- Reverified on the integrated stack after merging prompts 16a and 16b. Fmt, Clippy, build and all 69 locked tests passed.
- After merging 16c, fmt, Clippy, build and all 73 locked tests passed.
- Prompt 16d adds schema 4 near-limit journal coverage and protects existing audio assets and unrelated files from save. Fmt, Clippy, build and all 76 locked tests passed.

- Branch `codex/c2-audio-clips`, implementation `6217b59`. Verified asset SHA-256 from the configured root, non-destructive clip edits, overlap validation with patterns, and exact tempo conversion in the T09 model. Asset metadata is host-supplied. Placement is elapsed time expressed at the source sample rate.
- Schema 5 migrates schema 4 and preserves old journal undo/redo replay. Rust 1.99.1 formatting, Clippy with warnings denied, locked build and 65 locked tests passed. The new tests checked source bytes, file escapes, split/trim/fade, undo, migration, reopen, and round trips at 44.1, 48 and 96 kHz.
- Added SHA-2 0.10.9 and checked all eight newly locked package manifests. Each offers MIT, with some also offering Apache-2.0. Pending: Claude runs `scripts/check` and opens the stacked draft PR. Playback is unverified. Roll back by reverting the implementation and restoring a schema 4 checkpoint backup with its sidecars.

### Chain 18 done

- Reverified on the integrated stack after merging prompts 16a and 16b. Fmt, Clippy, build and all 72 locked tests passed.
- After merging 16c, fmt, Clippy, build and all 76 locked tests passed.
- Prompt 16d copies automation lanes on clone and verifies replay across schema 5 to 6. Fmt, Clippy, build and all 81 locked tests passed.

- Branch `codex/c2-automation`, implementation `eeee039`. Added reversible track and plugin automation, manifest display conversion, normalized journal data and allocation-free evaluation into a caller-provided block buffer. Schema 6 migrates schema 5 with empty lanes.
- Rust 1.99.1 formatting, Clippy with warnings denied, locked build and 68 locked tests passed. Tests cover endpoints and step/linear interpolation, zero allocation, normalized manifest values, plugin removal, undo and checkpoint reopen. No dependencies or licence changes.
- Pending: Claude runs `scripts/check` and opens the stacked draft PR. Engine playback is unverified. Revert the implementation and use a schema 5 backup with its sidecars to roll back.

### Chain 19 done

- Branch `codex/c2-hardening`, implementation `15cacde`. Added pre-deserialization JSON limits, journal record bounds, a bounded lexer, fixed-seed properties, boundary tests and a regression corpus. Full direct tempo and automation point arrays use a separate 16 KiB mutation limit. Other mutations and transactions retain their 8192-byte cap.
- Four input properties run 96 cases each. Rust 1.99.1 fmt, Clippy with warnings denied, locked build and all 83 locked workspace tests passed with zero ignored. The eight control robustness tests also passed from an isolated copy containing only the Rust inputs selected by `rust.nix`. Reused the already locked MIT-licensed proptest as an XynScript dev dependency. No new package or licence changes.
- Pending: Claude runs `scripts/check` and opens the stacked draft PRs. Roll back by reverting the implementation. Block B complete. Paused before prompt 20.

- Prompt 16c is merged through this branch. Fmt, Clippy, build and all 87 locked tests passed. Boundary tests use the 2 MiB checkpoint limit and the 2 MiB plus 1024 byte journal record limit. Pending: Claude runs `scripts/check`.

### Chain 16d done

- The journal fix is `e8d60b2`, the asset save fix is `844a943`, the automation clone fix is `966469a`, and the native response fix is `ba1a0c1`. Replay uses the compact checkpoint model budget and preserves size or format-incompatible tails. Save protects registered assets and unrelated files. Clones remap independent automation lanes. Native responses can carry all 4,128 latency entries.
- The old replay limit failed schema 4 and 5 migration regressions. Before their fixes, save replaced the asset, clone omitted both retained lanes, and the MCP tool rejected the full latency map. The fixes passed Rust 1.99.1 fmt, Clippy with warnings denied, locked build and the locked workspace suites on journal (71), audio clips (76), automation (81) and hardening (94).
- No dependency or licence changes. Pending: Claude runs `scripts/check`. To roll back, revert each relevant implementation on its branch while preserving checkpoint and journal backups. Stopped at the end of B2.

### Chain 16e done

- Merged Codex 1's 15b fixes on mixer at `f23693a`. Both implementations' checkpoint requirements are covered by the recursive duplicate-key decoder and the object check. The merge retains exact quoted track names, case-insensitive aliases, lexer/parser changes, whole-tick seek and decimal ratio validation. Mixer fmt, Clippy, build and 64 locked tests passed.
- Journal implementation `19e3767` bounds checksum work before JSON parsing and treats joined records with a bad checksum as corruption. It rejects oversized canonical models after migration, before restoring the engine or modifying checkpoint and journal data. The damaged newline and oversized model regressions failed on the previous code and now pass. Journal fmt, Clippy, build and 86 locked tests passed.
- The journal handoff is `d793ec6`. The merges into `codex/c2-audio-clips` (`e63f070`), `codex/c2-automation` (`cb1c416`), and `codex/c2-hardening` (`2649c03`) passed Rust 1.99.1 fmt, Clippy with warnings denied, locked build and the locked workspace suites (91, 96 and 109 tests respectively).
- Codex 1's locked dependencies are BigDecimal 0.4.11, num-bigint 0.4.8 and num-integer 0.1.47 with MIT options, and libm 0.2.16 under MIT. No Xyn-owned licence changes. Pending: Claude runs `scripts/check`. Roll back by reverting the relevant commit or merge and retaining checkpoint and journal backups together.
- Merged the prompt 16f documentation from `ae19595` through the stack. Stopped after the requested 16e fixes.

### Chain 16f done

- Mixer `ab3e5fe` uses one snapshot budget for open, single edits and transactions, including enough space for derived mixer latency and the native envelope. Journal `8cf0557` uses the 2 MiB canonical model budget for open and staged edits, as it already does for undo, redo and replay.
- The legacy arm and paged edit regressions failed with `RESOURCE_LIMIT` before the fixes. The tests now verify single edits, transactions, undo, redo, paging and mixer latency above one frame. They also verify that a model at exactly 2 MiB can shrink and be restored, and that rejected growth leaves the engine, model and journal unchanged.
- Rust 1.99.1 fmt, Clippy with warnings denied, locked build and locked workspace tests passed on mixer (64), journal (87), audio clips `9e9bdef` (92), automation `6a274f7` (97) and hardening `79687af` (110). No dependency or licence changes.
- Pending: Claude runs `scripts/check`. To roll back, revert the 16f changes on the affected branches and keep checkpoint and journal backups together. Stopped before block C.

### Chain 16g done

- Journal implementation `c2a8bfd` gives checkpoint files a 256-byte envelope allowance above the 2 MiB model limit. A model at the limit saves and reopens both in place and at a new path. Saving clears a full 4,096-record journal so edits can resume.
- Open still checks the migrated model before journal recovery and engine restore. Audio clips `09ad094` covers replacing a valid schema 4 checkpoint whose migration exceeds the open budget. The destination check continues to protect unrelated files. Both save-at-limit regressions and the schema 4 replacement regression failed on the previous code and now pass.
- Rust 1.99.1 fmt, Clippy with warnings denied, locked build and locked workspace tests passed on mixer `8e3779d` (64), journal (89), audio clips (95), automation `34d0741` (100) and hardening `af7e98a` (113). No dependency or licence changes.
- Pending: Claude runs `scripts/check`. Roll back through Git reverts and keep checkpoint and journal backups together. Earlier readers reject checkpoint files larger than 2 MiB. Stopped before block C.

### Chain 20 done

- Branch `codex/c2-cli-parity`, implementation `9636143`. Added bus and send forms, registered sample placement and clip edits, automation statements, targeted REPL completion and `:latency`. The reserved master alias now returns a positioned error.
- Rust 1.99.1 fmt, Clippy with warnings denied, locked build and all 85 locked tests passed. Mock service tests cover the new transaction, undo, completion and the latency report. No dependencies or licence changes. Pending: Claude runs `scripts/check` and opens the stacked draft PR. Revert the implementation to roll back.

- Integrated with hardening through 16g. Rust 1.99.1 formatting, Clippy with warnings denied, locked build and 115 locked workspace tests passed, including the mock arrangement transaction, completion and the latency golden test.

### Chain 21 done

- Branch `codex/c2-tui`, implementation `6141a39`. The keyboard mixer uses the same socket client as `xyn` for track selection, gain, mute, arm, insert and remove, undo and redo. Schema 7 persists mute state and opens schema 6 with tracks unmuted.
- Rust 1.99.1 fmt, Clippy with warnings denied, locked build and 86 locked tests passed. The socket integration test matched direct API state and exercised stale-revision recovery and schema migration. The Linux pseudo-terminal smoke test verified terminal restoration after quit, Ctrl-C, resize followed by exit and connection failure.
- Added Crossterm 0.29.0 (MIT). Checked the 14 newly locked package manifests, including Crossterm. Each has an MIT option. Reused the existing Unicode Width package. No Xyn-owned licence changes.
- Pending: Claude runs `scripts/check` and opens the stacked draft PRs. Native audio was unverified. Roll back by reverting the implementation and retaining a schema 6 checkpoint backup and its sidecars. Block C complete.

- Merged the verified CLI stack into the existing TUI branch at `7de6f02`. The shared socket client keeps the larger paged snapshot budget, and track cloning copies both mute and automation state.
- Rust 1.99.1 formatting, Clippy with warnings denied, locked build and 116 locked workspace tests passed on the integrated branch. The socket test matched TUI edits with direct API state. The Linux pseudo-terminal test restored the terminal after quit, Ctrl-C, a resize followed by quit, and connection failure. Rechecked the locked Crossterm dependencies. Block C complete.

### Chain 22 done

- Branch `codex/c2-events`, implementation `5888e88`. Added the native event stream, retained replay, bounded per-subscriber delivery and MCP notifications. Project open ends existing streams with the project boundary and a resync marker.
- Rust 1.99.1 formatting, Clippy with warnings denied, locked build and 153 locked workspace tests passed. One existing ffmpeg fixture test was ignored by the default suite. Native and MCP tests cover ordering, replay, limits, coalescing, stalled-reader isolation and terminal stream boundaries.
- Reused rtrb and enabled the existing rustix event feature. No new dependency or licence changes from the prompt. Pending: Claude runs `scripts/check` and opens the stacked draft PR. Revert the implementation to roll back.

### Chain 23 done

- Branch `codex/c2-agent-scopes`, implementation `c630d2d`. Added connection capabilities, scoped MCP discovery and dispatch, and reversible transaction preview through the native API, MCP, CLI and REPL. Preview diff entries are bounded to 128 and include the total change count.
- Rust 1.99.1 formatting, Clippy with warnings denied, locked build and 158 locked workspace tests passed. The separately invoked ffmpeg fixture test passed too. Checked all four scope permissions on native and MCP, 24 generated transaction sequences, stale and over-budget preview, and the CLI golden output.
- The optional TUI pseudo-terminal smoke test timed out waiting for resize redraw. The same timeout also occurred at the starting TUI head. Block D leaves terminal handling for the later TUI work.
- No dependency or licence changes. Pending: Claude runs `scripts/check` and opens the stacked draft PR. Revert the implementation to roll back. Stopped at the end of block D.

### Chain 24 done

- Fixed indexed mixer automation and bus-only name resolution on `codex/c2-cli-parity` at `6583714`. Fixed insert paging, clamped no-op gains, status clipping and resize event initialization on `codex/c2-tui` at `6836f95`. Merged forward through events at `36efcf0` and scopes at `157e6a7`.
- All five review tests reproduced before their fixes and pass afterward. Formatting, Clippy with warnings denied and locked build/tests passed on CLI parity (117), TUI (120), events (157) and scopes (162). The Linux pseudo-terminal test passed. One ffmpeg codec test is opt-in on the two branches containing the full workspace.
- No dependency or licence changes. Pending: Claude runs `scripts/check`. Roll back with Git reverts on the feature branches.

### Chain 25 done

- Branch `codex/c2-note-edits`, implementation `933063b`. Added stable note UUIDs, reversible batch edits, linked and independent copies, revision-checked range pages, and XynScript note commands. Schema 8 migrates schema 7 notes deterministically.
- Formatting, Clippy with warnings denied, locked build and 167 locked workspace tests passed. One ffmpeg fixture test is opt-in. No dependency or licence changes. Pending: Claude runs `scripts/check`. Revert the implementation and keep a schema 7 checkpoint with its sidecars to roll back.

### Chain 26 done

- Branch `codex/c2-scenes`, implementation `005b7f8`. Added durable ordered scenes and slots, acknowledged launch intent, stop and arrangement overrides, and arrangement capture. Schema 9 opens schema 8 with empty session collections. Launch plans use the mock engine.
- Formatting, Clippy with warnings denied, locked build and 170 locked workspace tests passed, including 200 generated launch sequences. One ffmpeg fixture test is opt-in. No dependency or licence changes. Pending: Claude runs `scripts/check`. Revert the implementation and keep a schema 8 checkpoint with its sidecars to roll back.

### Chain 27 done

- Branch `codex/c2-bundle`, implementation `6e395d2`. Added portable bundle save-as, revision-tagged environment metadata, private journal and writer lock, named snapshots, missing-plugin placeholders and paged asset audit. Schema 10 preserves opaque plugin state references and opens older bare checkpoints. Save-as leaves the working project open. Audit locates moved assets among regular siblings.
- Formatting, Clippy with warnings denied, locked build and 173 locked workspace tests passed. The separate ffmpeg fixture test passed. The Linux pseudo-terminal smoke test passed three times. No dependency or licence changes. Pending: Claude runs `scripts/check`. Roll back by reverting the implementation and retaining a schema 9 checkpoint with its sidecars. Stopped at the end of block E.

### Chain 27a done

All 22 numbered findings reproduced and are covered by mock-engine or MCP
regressions. The checkpoint and journal fixtures hit the exact 2 MiB limits
of schemas 7 and 8 before migration. An incomplete journal stays intact when
an in-place save is refused.

| Item | Branch | Commit | Fix |
| --- | --- | --- | --- |
| 1 | `codex/c2-events` | `794a404` | Report a native event read failure to the MCP client |
| 2 | `codex/c2-events` | `d97f00e` | Replace the MCP filter when all native subscription slots are occupied |
| 3 | `codex/c2-events` | `672e3a3` | Put a deadline on MCP stdout writes so EOF can end the bridge |
| 4 | `codex/c2-events` | `51c352f` | Keep overflow resync ordered with the project-open boundary |
| 5 | `codex/c2-agent-scopes` | `2ddb2a5` | Check journal capacity during transaction preview |
| 6 | `codex/c2-agent-scopes` | `704085e` | Return a typed forecast for a missing commands array |
| 7 | `codex/c2-agent-scopes` | `bd11478` | Limit scope negotiation to eight frames and one connection deadline |
| 8 | `codex/c2-agent-scopes` | `d82168d` | Cap aggregate preview asset hashing at 16 MiB |
| 9 | `codex/c2-note-edits` | `a4aa437` | Allow fixed-width note IDs and guard a partially recovered journal |
| 10 | `codex/c2-note-edits` | `69cfbd9` | Use unique default names for independent pattern copies |
| 11 | `codex/c2-note-edits` | `2225a8a` | Declare the conditional note query and duplication fields in MCP |
| 12 | `codex/c2-note-edits` | `84c0366` | Parse member calls on a track named notes |
| 13 | `codex/c2-scenes` | `0900dad` | Reserve space for the fixed scene fields in the checkpoint budget |
| 14 | `codex/c2-scenes` | `c2386b2` | Discard launch state for removed tracks through edits and undo/redo |
| 15 | `codex/c2-scenes` | `0d5f0df` | Capture the audio source and trim bounds acknowledged at launch |
| 16 | `codex/c2-scenes` | `d7e2e8c` | Round audio capture inward where patterns meet at fractional samples |
| 17 | `codex/c2-scenes` | `867615f` | Preserve source fade anchors through capture and journal replay |
| 18 | `codex/c2-bundle` | `7c2c6e1` | Require the active bundle writer before an in-place save |
| 19 | `codex/c2-bundle` | `385a71b` | Open regular .xyn files as bare checkpoints and refuse symlink aliases |
| 20 | `codex/c2-bundle` | `7795f55` | Register root-relative assets inside an open bundle and replay their scope |
| 21 | `codex/c2-bundle` | `4cd644d` | Preserve original XynScript sample selectors across bundle exports |
| 22 | `codex/c2-bundle` | `290987a` | Cap audit hashing at 16 MiB per page and report unverified assets |

Rust 1.99.1 passed `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked --offline -- -D warnings`,
`cargo test --workspace --locked --offline` and
`cargo build --workspace --locked --offline` on events (161 tests),
agent scopes (170), note edits (178), scenes (186) and bundle (194).
Each run skipped the opt-in ffmpeg fixture, which passed separately on
bundle. The Linux pseudo-terminal check passed for quit, Ctrl-C, resize and
connection failure. No dependency or licence changes.

Schema 11 preserves legacy bundle asset scope. A legacy bundle whose
original selector was already discarded can still be addressed by the stored
path or SHA-256. Roll back with Git reverts on the affected branches and
retain pre-migration checkpoints with their journals and asset directories.
Older builds require a schema 10 or earlier backup for the bundle changes.
Pending: Claude runs `scripts/check` and reviews the stack. Native playback
and VM behavior remain unverified. Stopped at the end of block E2.

### Chain 27b done

- Item 0, `codex/c2-note-edits` at `31953fb`. Moved the legacy budget fixture
  into `crates/xyn-control/tests/fixtures/` and updated the scene include in
  the forward merge `3055e83`. The original journal test failed to compile
  from an export of the exact `rust.nix` source fileset. The schema 7 journal
  test passed in that fileset on note edits, scenes and bundle. The schema 8
  checkpoint test passed on both branches that use it. The fixture audit
  found no remaining Rust reads of repository fixtures outside `crates/`
  across the 25 local and remote-tracking Codex 2 refs.
- Item 1, `codex/c2-events` at `814b627`. A failed notification write wakes
  the stdio reader and closes request admission. The subprocess regression
  reproduced a later undo reaching the mock native listener before the fix.
  It now verifies idle stdin wakes and no late edit reaches the listener.
- Item 2, `codex/c2-events` at `2d4dfaf`. A rejected replacement keeps the
  original subscription. A replacement at capacity releases the old slot
  and retries. If the retry fails, the tool returns the native error code
  or `IO_ERROR` with a message that the old feed was closed. Both the
  rejection regression and the 16-subscriber replacement test pass.
- Item 3, `codex/c2-scenes` at `0e079cb`. Capture computes its source offset
  from the time elapsed since launch. The 44.1 kHz fixture reproduced an
  offset of 151 where 150 was expected. The fixed test covers full clips,
  one-sample clips and a later capture start. Arrangement rounding remains
  inward at both ends.

Rust 1.99.1 passed `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked --offline -- -D warnings`,
`cargo test --workspace --locked --offline` and
`cargo build --workspace --locked --offline` on events (162 tests),
agent scopes (171), note edits (179), scenes (188) and bundle (196).
Each workspace run skipped one opt-in ffmpeg fixture. The ffmpeg fixture
and Linux pseudo-terminal restoration check passed separately on bundle.
No dependency, licence or schema changes.

Nix is unavailable here. Claude's `scripts/check` and VM verification
remain pending. Roll back the behavior fixes with Git reverts and keep
the fixture under `crates/` for the Nix source fileset.
Stopped at the end of block E3, before block F.

### Chain 28 done

- `codex/c2-actions` centralizes route and keyboard metadata in `xyn-protocol`.
  CLI and REPL help share route descriptions. The REPL completes `:call`
  routes, MCP publishes the same schemas, and the mixer uses registry keys
  and user overrides. Tests cover every route, help and completion output,
  and conflicting key bindings.
- Rust 1.99.1 formatting, Clippy with warnings denied, locked build and 199
  locked workspace tests passed. One codec fixture is opt-in. No dependency
  or licence changes. Claude runs `scripts/check`. Roll back with a Git revert.

### Chain 29 done

- `codex/c2-markers` adds reversible loop and marker edits, marker seek,
  meter edits and meter-aware placement. Schema 12 opens schema 11 and
  earlier without timeline annotations. The transport stream reports
  committed loop and next-marker metadata with acknowledged transport state.
- Rust 1.99.1 formatting, Clippy with warnings denied, locked build and 203
  locked workspace tests passed, including schema migration, marker order,
  seek, undo and redo, transport events, CLI and XynScript forms, and
  placement across 7/8 and 4/4. One codec fixture is opt-in.
- No dependency or licence changes. Claude runs `scripts/check`.
  Roll back with a Git revert and keep a schema 11 checkpoint with its sidecars.

### Chain 30 done

- `codex/c2-tui` fix `d004f1c` keeps the selection marker and track name
  visible in narrow mixer panes. The regression failed on the old renderer.
  Merged the fix through events, scopes, note edits, scenes, bundle, actions
  and markers before cutting `codex/c2-tui-editors`.
- The step grid and note list edit the project through revision-checked
  commands. Selection follows stable pattern and note IDs. The transport
  bar follows engine acknowledgments and committed loop and marker events.
  A resync reopens the event feed and reads the paged snapshot again.
- The socket test covers step toggling, velocity and length edits, selecting
  and editing notes, a paused mock acknowledgment, and resync after project
  replacement. The Linux pseudo-terminal test exercised the panels, resize,
  quit, Ctrl-C, startup failure and active connection loss.
- Rust 1.99.1 formatting, Clippy with warnings denied, locked builds and
  workspace tests passed on TUI (151), events (163), scopes (172), note
  edits (180), scenes (189), bundle (197), actions (200), markers (204)
  and TUI editors (205). The workspace suite skipped one opt-in codec test.
- No dependency or licence changes. Nix and VM checks remain pending with
  Claude's `scripts/check`. Roll back through Git reverts. Preserve schema 12
  backups and use a schema 11 checkpoint with its sidecars on the older build.
- Block F and the Codex 2 chain are complete.

### Chain 31 done

- Branch `codex/c2-daemon`, implementation `48bfb92`. Added the engine-neutral
  `xyn-daemon::run` library and silent `xynd` binary. A dedicated acceptor
  and bounded client readers share the native framing and capability
  handshake. One control thread owns the session, uses a 16-entry request
  queue and returns `BUSY` on overload.
- Rust 1.99.1 formatting, Clippy with warnings denied, locked build and
  469 locked workspace tests passed, with six opt-in codec tests ignored.
  Tested two editing clients with an event subscriber, a stalled frame,
  overload while an engine edit waits, and the built CLI and TUI against
  the same real `xynd` socket.
- The new crate uses existing workspace packages. No external dependency
  or licence changes. Claude runs `scripts/check` and switches the systemd
  unit. Revert the implementation to roll back.

### Chain 32 done

- Branch `codex/c2-daemon-lifecycle`, implementation `dcda1eb`, stacked on
  `codex/c2-daemon`. `xynd` takes the daemon writer and listener locks,
  replays the attached project's journal before binding, and reclaims a
  stale socket after a nonblocking liveness probe. The daemon keeps the
  existing project journals and records the restart selection in its
  private state directory.
- SIGTERM and SIGINT stop acceptance while the current request finishes.
  The daemon checkpoints an attached writable project at the same revision
  and closes event feeds with `shutdown`. `NOTIFY_SOCKET` supports READY,
  control-thread WATCHDOG, and STOPPING. The Control API contract documents
  the startup checks, recovery behavior and exit codes.
- Rust 1.99.1 formatting, Clippy with warnings denied, locked build and
  474 locked workspace tests passed. Six opt-in codec tests and one
  subprocess fixture are ignored by the top-level suite. Lifecycle tests
  exercised the subprocess fixture for SIGKILL during an unacknowledged
  transaction and SIGTERM with an edit in flight. They also verified
  same-revision reopen, terminal events, ordered service notifications,
  SIGINT, writer exclusion and live and stale socket handling. The built
  CLI and TUI both connected to `xynd`.
- Added direct uses of already-locked `signal-hook` 0.3.18 (Apache-2.0 or
  MIT), `rustix` 1.1.6 (Apache-2.0 with LLVM exception, Apache-2.0 or MIT),
  and workspace `serde` (Apache-2.0 or MIT). No new package versions or
  project schema changes.
- Nix and VM verification and the unit switch are pending with Claude.
  Revert `dcda1eb` to roll back and preserve the project checkpoints and
  journals. Block N is complete. Stopped before Block O.

### Chain 33 done

- Branch `codex/c2-engine-health`, implementation `054831d`.
- Added engine status and restart, a 10 Hz control-thread poll, immediate
  error refresh and typed edit refusal. Restart restores the committed
  snapshot and leaves a failed restore blocked.
- Formatting, Clippy with warnings denied, locked build and 475 locked
  workspace tests passed. Six opt-in codec tests and one subprocess entry
  point are ignored by the top-level suite. The socket test checked idle
  health events, apply failure, reads and save, restart and restore failure.
- No package, licence or schema changes. Nix and VM checks are pending
  with Claude. Revert the implementation to roll back.

### Chain 34 done

- Branch `codex/c2-render-routes`, implementation `a747d7f`.
- Maps the project snapshot to a render plan and runs the existing
  `xyn-render` binary off the control thread. Mix and stems publish in a
  new relative directory. Job events report progress and completion.
  Cancellation through staging leaves the final path untouched.
- The current model has no sampler-zone configuration. Callers supply
  one registered asset per instrument track in `samplerAssets`. The
  adapter reports unsupported audio behavior by track and requires an
  explicit plug-in bypass flag.
- Formatting, Clippy with warnings denied, locked build and 476 locked
  workspace tests passed, with the same seven ignored entries as prompt
  33. The live socket smoke test verified deterministic mix bytes, sampler
  stems, control requests during rendering, typed refusal and cancellation.
- Added direct uses of the existing `xyn-render`, `xyn-sampler` and
  `tempfile` 3.27.0 (MIT or Apache-2.0). No new locked versions or
  schema changes. Nix packaging and VM checks are pending with Claude.
  Revert the implementation to roll back and retain published exports.

### Chain 35 done

- Branch `codex/c2-mixer-fields`, implementation `bf7073c`.
- Added the track and bus fields from the track design, including all four
  strip extras. Main outputs participate in routing cycle validation.
  Per-insert mix and track-wide FX-off preserve individual bypass flags.
  The reference mixer shows soloed and solo-safe paths and effective
  insert latency. Unsupported offline strip features report the track ID.
- Formatting, Clippy with warnings denied, locked build and 478 locked
  workspace tests passed, with seven ignored entries. The daemon socket
  tests cover transactions, model events, undo, redo, save and reopen,
  schema 12 migration, a routing cycle and soloed and solo-safe buses.
  The live renderer smoke test also passed on this branch.
- Project schema 13. No dependency or licence changes. Nix and VM checks
  are pending with Claude. Revert the implementation and use a schema 12
  checkpoint with its sidecars to roll back to the previous build.

### Chain 36 done

- Branch `codex/c2-meter-stream`, implementation `9723c20`.
- Imported Codex 1's MeterBus commit `8fb7720` from
  `codex/c1-meter-bus`. The daemon drains one consumer on the control
  thread and shares one replaceable snapshot with opt-in subscribers.
  Per-client rate and socket readiness limit delivery, outside event
  replay and the reliable queues. Track and bus taps persist in schema 14.
- Formatting, Clippy with warnings denied, locked build and 486 locked
  workspace tests passed, with seven ignored entries. The tests verify
  10 Hz and 60 Hz clients, bounded latest-value delivery, concurrent
  project queries, meter-slot contention, schema 13 migration and tap
  persistence. The built CLI, TUI and render smoke tests passed.
- Added direct uses of the workspace `xyn-meter` crate (AGPL-3.0-or-later).
  No external versions or licences changed. Nix packaging, VM and live
  adapter validation are pending with Claude. Revert the implementation
  and keep a schema 13 checkpoint and matching sidecars for rollback.
  Block O is complete. Stopped before Block P.

### Block P review fixes (32b–36a)

Implementation `abba366` on `codex/c2-meter-stream` after merging main.
Startup can serve a recovered checkpoint with its graph offline. Engine
restart emits a transport reset and preview observes the health gate.
Render scratch is private and project-local. MIDI lanes, range limits and
render request sizes have regression coverage. Mixer tool schemas, bus
latency and muted-solo stem traversal use the corrected rules. Formatting,
workspace Clippy and the changed crates' library tests passed.

### Chain 37 done

Implementation `1a97a32` on `codex/c2-library-routes`.
Added the eight scoped library routes and restore-time plugin inventory.
The route fixtures verified Recall export and sampler registration, Trace
and Patch reads, scan queuing, the agent profile and missing descriptors.
Workspace Clippy with warnings denied passed. Registry discovery and live
PipeWire adapters remain host work. Existing workspace library packages
are AGPL-3.0-or-later. No schema or external package changes. Revert the
implementation to roll back.

### Chain 38 done

Implementation `1b9a514` on `codex/c2-daemon-parity`. Merged main through
`8867895` and carried the final recovery and schema regressions from
`codex/c2-meter-stream` through `codex/c2-library-routes`.

The CLI lists and dispatches each native route. XynScript can call one
route with typed JSON, including a streaming subscription. The terminal
reads acknowledged mixer values and shows the current engine status and
meter peaks. The pseudo-terminal fixture held a solo acknowledgment and
verified that the display updated only after it arrived.

Rust 1.99.1 formatting, workspace Clippy with warnings denied, and locked
workspace build passed. The final locked workspace suite passed 505 tests
with zero failures and seven ignored entries. CLI, XynScript, TUI and
offline-render socket smoke tests passed. No project schema change.
Revert the parity implementation to remove the new client views and forms.

Maolan's standalone Nix package requires a source-set and lockfile
refresh. Cargo metadata on a source mirror of the package's file set
fails at the absent `xyn-meter` manifest. The Maolan lockfile also
predates the daemon's new workspace dependencies. Claude owns that
package and live-engine, PipeWire, Nix and VM verification.

Block P and the Codex 2 chain are complete.

## Prompt 39, Block W review fixes

Branch `codex/c2-review-fixes-8` starts at `9b5d34e` from `origin/codex/c2-daemon-parity`, including Claude's Maolan adapter and packaging changes. Implementation and fixtures ran from `D:\XYN.OS\codex-2`.

- A missing remembered checkpoint warns while a healthy engine remains available. `renamed_checkpoint_can_be_opened_after_a_missing_startup_warning` and `a_refused_switch_keeps_a_missing_checkpoint_remembered` cover both attachment outcomes.
- `socket_client_keeps_startup_warning_when_reassembling_project_pages` guards the warning forwarding already present in the base. `latency_output_matches_golden_report` covers nonzero bus compensation.
- `waiting_scan_enters_a_fresh_budget_after_exhaustion` checks that a later submission starts when the daemon renews the budget. The test models a spent budget without needing scanner namespaces in CI. `lab_only_builds_are_individually_pageable_and_unavailable_for_restore` covers the separate archive entries and restore inventory.
- `existing_mute_override_displaces_the_new_output_default` and `explicit_collision_names_both_actions` cover TUI key precedence.
- `periodic_checkpoint_keeps_long_gain_sessions_writable_and_recovers_the_last_edit` and `failed_automatic_checkpoint_emits_a_project_warning_and_preserves_edits` cover durable autosave, failed checkpoint events and the attached path.
- Windows `cargo test --locked -p xyn-model -p xyn-protocol` passed 14 tests. The native Windows control build stops in Linux-only `seccompiler`. In the initial Linux run, `engine-maolan` passed and `check` failed. The rerun is pending. No dependency or licence changes. Revert the implementation to roll back, keeping checkpoint and journal backups together.

## Prompt 40, engine context and audio clip removal

Branch codex/c2-engine-context stacks on prompt 39 and preserves Claude's Maolan adapter changes.

- opening_bundle_resolves_audio_against_the_engine_asset_base checks the context in a mock with bundled audio. Claude can resolve restored asset paths against asset_root.
- installed_registry_lookups_precede_engine_edits_and_restore_missing_placeholders checks known, unknown and quarantined descriptors and placeholder recovery. Claude can recheck the registered hash in resolve_plugin.
- removing_audio_is_acknowledged_undoable_and_replayed_with_exact_clip_metadata covers removal, model history and the journal. audio_clip_remove_schema_and_wire_require_only_the_clip_id checks schema and decode.
- Windows model and protocol tests passed all 15. Linux CI is pending. No dependency or licence changes. Revert the implementation to roll back, retaining checkpoint and journal backups together.

## Prompt 41, recording take wiring

Branch codex/c2-take-wiring is based on prompt 40 and merges the two
published Codex 1 take-import commits from PR #95. The standalone
Maolan packaging for the new dependency is pending under the Block W
engine ownership rule.

- stopped_recording_imports_and_undoes_one_asset_and_clip_transaction checks the actual WAV import, event and atomic undo.
- truncated_recording_warns_and_keeps_the_original_without_placing_a_clip checks the typed warning and unchanged source.
- two_recorded_tracks_are_placed_with_distinct_clip_ids checks independent take commits and identical asset reuse.
- startup_salvages_a_torn_take_without_changing_the_original checks daemon startup recovery.
- Prompt 39 commit 6c887cf passed the GitHub check and engine-maolan jobs in run 46735106012. Prompt 40 commit 488c98a passed all 15 native Windows model and protocol tests and all ten Linux bundle tests. Prompt 41 verification is pending.
- The shared UUID helper uses the getrandom version already in the workspace. No third-party package or licence changes. Revert the implementation to roll back and keep recording sources and journals.

## Prompt 42c: clip edits on main

Replayed the prompt 43 clip edits from the retired stack onto main at #130.
Main owns instrument.set and instrument.setSample through #128 and #130.
The earlier Codex 2 prompt 41a is superseded. Block W results below are historical.

## Block W verification

GitHub check and engine-maolan passed on all five code revisions.

| Prompt | Branch | Verified revision | CI |
|---|---|---|---|
| 39 | codex/c2-review-fixes-8 | 6c887cf | [46735106012](https://github.com/ethanrxla/XYN.OS/actions/runs/46735106012) |
| 40 | codex/c2-engine-context | a4b8800 | [46784963236](https://github.com/ethanrxla/XYN.OS/actions/runs/46784963236) |
| 41 | codex/c2-take-wiring | cf1960f | [46784980929](https://github.com/ethanrxla/XYN.OS/actions/runs/46784980929) |
| 41a | codex/c2-instrument-sound | d6dbf15 | [46784998385](https://github.com/ethanrxla/XYN.OS/actions/runs/46784998385) |
| 43 | codex/c2-clip-edits | d7ddd55 | [46785473985](https://github.com/ethanrxla/XYN.OS/actions/runs/46785473985) |

The verified Windows checkout passed Rust formatting and 17 locked
model and protocol tests. On Linux, workspace formatting, Clippy with
warnings denied, the locked workspace test suite (534 passed, 7 ignored),
and the daemon render fixture passed. The standalone Maolan check
against ALSA null also passed all 28 tests.

The stack includes Codex 1's take importer from PR #95 and Claude's
Maolan commits cc36469 and 6f05456. The engine context carries the bundle
asset base and host project root while preserving the legacy snapshot
paths. Block W ends at prompt 43.

## Prompt 42b: review fixes on main

- Retry journal cleanup against the published checkpoint, with edits blocked until it succeeds.
- Reject Tab overrides that would leave the TUI panel action unbound.
- Include missing instrument descriptors in project audit without an effect instance ID.
- Block project replacement during pending capture and drain finished takes on every successful Stop.
  Main already preserves Maolan capture on Play. The daemon test also covers an adapter that acknowledges Playing during pending capture.
- Match the event filter to the nine kinds in the shared action registry.
- Fix the fact-boundary recovery in Codex 1's xyn-take crate because it affects import.
- Maolan audioClip.remove remains part of prompt 44.

## Prompt 43a: window fields

- Project reads materialize neutral mixer fields and resolve effect names from
  manifests, registry descriptors, and descriptor IDs.
- Track creation accepts colour and order. Reorder validates a complete
  non-master permutation. Audio input assignments are stored in schema 16.
- CLI and MCP use the native action registry. XynScript and the TUI use the
  same edit routes. The adapter continues to use its current capture input.
- Schema 13 and 15 projects read neutral defaults and save under schema 16.
  No new dependencies. Revert the window-fields commit to roll back code.
  Use a pre-schema-16 checkpoint when reverting to an older build.

## Block W4 verification

- Main through d8b7585 (#129) is merged into the clip branch and carried forward.
- 42c is done on codex/c2-clip-edits-main at a7a613e. Draft PR #132 targets main.
  The clip replay retains main's instrument routes from #128 and #130.
  Linux targeted tests passed 201 tests.
  Workspace, Maolan and shell checks passed in https://github.com/ethanrxla/XYN.OS/actions/runs/46799897033.
  To roll back the replay, revert the four clip replay commits in reverse order.
- 42b is done on codex/c2-review-fixes-9 at 07d0fd3. Linux targeted tests passed
  216 tests, with one ignored subprocess entry point.
  Workspace, Maolan and shell checks passed in https://github.com/ethanrxla/XYN.OS/actions/runs/46799896858.
  Revert 847ebdd and 99c1e01 in that order to roll back the code.
- 43a is done on codex/c2-window-fields at tested code head 8a8269c. Linux
  workspace formatting and Clippy passed. The local workspace test run passed
  510 tests with 7 ignored, excluding the plug-in scanner and lab packages.
  Standalone Maolan passed 62 tests, including the three ALSA null-device tests.
  Windows model and protocol passed 20 tests using the existing toolchain and cache.
  Workspace, Maolan and shell checks passed in https://github.com/ethanrxla/XYN.OS/actions/runs/46799896795/attempts/2. The workspace job passed on rerun.
  The optimized local test run also passed 510 tests with 7 ignored.
  Revert 39a29b1 and be00e08 in that order to roll back the window fields.

No new dependencies or licences. The live use of per-track input assignments
and Maolan clip edits are assigned to prompt 44. VM runs were disabled.
The two later branches were pushed for stacking. Windows GitHub authentication
was unavailable for opening their drafts. Stopped at the end of block W4.

## Prompt 44 live strip

- Pan now matches the export, including the approximately 3.01 dB centre attenuation.
  Phase, swap, width and solo replay through history, open and engine recovery.
  FX off is held for live insert support. Master gain and mute use the hardware output.
- Main already implements audio clip removal, input monitoring and basic bundle context.
  Kept those paths. Added clip moves and verified WAV aliases for portable bundles.
- A failed Stop can leave completed takes queued. A restart keeps them tagged to the
  recording project, which stays attached until a successful Stop collects them.
- Upstream meter gap: Maolan's Client::meter_snapshot returns output peaks only.
  It exposes neither both taps nor RMS, true peak and clip counts off the audio thread.
  MeterBus remains unavailable on this adapter. The existing control-side meter protocol stays usable.
- The Maolan Cargo workspace now directly uses the already-locked xyn-render and
  tempfile 3.27.0 dependencies. tempfile is MIT OR Apache-2.0. The Maolan Nix
  source list already includes xyn-render. No change to the Maolan vendor pin.
- PR #138 review fixes keep the Maolan recording tap active when solo mutes an
  armed track and reuse stable private WAV aliases when Maolan caches a stream.
  The small recording-tap patch is listed in the vendored Maolan patch notes.

### Block X verification

- Prompt 44 is on codex/c2-live-strip at tested commit 392e11a. Draft PR #138
  is stacked into codex/c2-window-fields. The branch includes main f5a962d and
  the pattern thread through ce5df72.
- On Linux, the engine workspace passed cargo fmt --check, cargo clippy
  --locked --offline --all-targets -- -D warnings and cargo test --locked
  --offline. 72 tests passed, including three sessions on ALSA null.
- The vendored maolan-engine track suite passed 81 tests, including a muted
  recording with nonzero raw input, monitor enabled, and overlapping clips.
  The recording tap retained its preallocated buffer and the output was silent.
- Workspace fmt and Clippy passed. The xyn-control and xyn-daemon test run
  passed 177 tests, with one ignored subprocess entry point.
- Workspace, Maolan and shell CI passed at https://github.com/ethanrxla/XYN.OS/actions/runs/46840726335.
- Audio and control-preview VM tests passed on 7e92e1f. The DAOS smoke step exited 1 at https://github.com/ethanrxla/XYN.OS/actions/runs/46838989147/job/143318848269. The engine, control and VM test sources match the tested PR head. The Cloud network blocks the detailed GitHub job log, so the failing assertion is unverified.

The audio tap fix is recorded in the Maolan vendor patch ledger with upstream
submission pending. MIDI take handling belongs to the pattern thread.

Roll back the prompt 44 code commits in reverse order. The project schema is
16. Bundle WAV aliases are temporary. Recorded WAVs remain project data.
Block X code merged in PR #138. The DAOS job log shows that the test
driver's Python type check rejected `re.search(...).group(1)` before it
could start the guest. Prompt 47 fixes the match handling.

## Prompt 47 wiring proof

Block X2 (high) ran prompt 47 on `codex/c2-wiring-proof` in
[draft PR #142](https://github.com/xynprize/XYN.OS/pull/142). The branch
starts at `e09f35b`, which contains both prompt 44 and pattern playback. The route
registry exposes `service.paths` to the CLI, XynScript, TUI and MCP. The
read-only route keeps the browser's existing local WAV staging and returns
the configured store and its `Samples` directory. With a configured scanner,
the scan queue reports whether the current budget is spent. The CLI prints
recovery warnings and the TUI reports take imports.

Review follow-up `eae9f7e` keeps startup warnings visible to later readers,
adds transaction and preview support to the TUI's mixer route prompt, and
gives track-specific recording warnings priority over successful takes. It
also restricts the route prompt to the mixer and updates the Maolan support
table. Tests cover a background snapshot followed by `xyn get`, a
socket-backed preview, commit and undo, a mixed batch of recording events,
and scan responses with an exhausted budget.

The December 10 review check confirmed those fixes on #142. The remaining
finding is shipped scanner startup. Both daemon entry points load the
installed plug-in registry, and `plugin.scan` returns `UNSUPPORTED` with
`Plugin scanner is not configured`. Live submission, candidate progress and
socket verification of budget renewal are pending the host-approved inventory
and sandboxed supervisor from the scanner and OS owners.

### What the window can use now

| Window control | Route and live result |
| --- | --- |
| Mixer fader, reset and peak display | `track.set {gainDb, gestureId}` for fader moves and `track.set {gainDb}` for reset. `events.subscribe` with `kinds: ["meters"]` is ready for a meter source. Maolan supplies no frames. |
| Strip and playlist mute light, arm and solo | `track.set {muted}`, `{arm}` and `{solo}`. A right-click solo can use the server's solo state instead of changing each track's mute. Master supports its own mute and gain. |
| Pan, stereo separation, polarity, L/R swap, FX switch | `track.set {pan}`, `{stereoSeparation}`, `{phaseInvert}`, `{swapLR}` and `{fxOff}`. Ordinary strips play the first four. `fxOff` is stored for future inserts. The hardware master refuses these active controls with the master-field `UNSUPPORTED` message. |
| Track name, tint, order, height and fold, audio input, monitor and output | `track.create`, `track.set`, `track.reorder` and `track.setInput` for stored strip and lane fields. `track.set {inputMonitor}` uses the active capture device. A custom main output or unsupported bus kind returns the corresponding track-field `UNSUPPORTED` message. |
| Insert slots, bypass and wet mix, routing and sends | `project.get` supplies effect names and bypass state. `fx.*`, `route.*` and `send.*` are in the contract. Maolan refuses live inserts, sends and custom routing. |
| Playlist create/remove track, empty grid and selection | `track.create`, `track.remove`, and `project.get`. Selection, zoom, grid snap and scrolling are client state. Markers use `marker.add`, `marker.move`, `marker.rename` and `marker.remove`. |
| Playlist audio placement, move, trim, split and delete | `asset.register`, `audioClip.place`, `audioClip.move`, `audioClip.trim`, `audioClip.split`, `audioClip.remove`. The adapter plays verified device-rate WAVs. `audioClip.fade` returns `an audio clip fade is not supported by the Maolan engine adapter yet`. |
| Playlist pattern placement, movement, resize and delete | `clip.place` plays with the supported sampler. Maolan currently returns `this command is not supported by the Maolan engine adapter yet` for `clip.move`, `clip.resize` and `clip.remove`. Pattern playback ownership stays with the pattern thread. |
| Play, Stop, Record, song/pattern switch, playhead, tempo, loop | `transport.play`, `transport.stop`, `transport.record`, `transport.setPlayMode`, `transport.seek`, `transport.setTempo`, `loop.set`, `loop.clear`. Read acknowledged `transport` events. Record without a capture source returns `UNSUPPORTED` with `no audio input is open` in the message. Takes and import failures use `record.take` and `record.warning`. |
| Undo and Redo | `project.undo` and `project.redo`, with `history` and `model` events for refresh. |
| Sample browser | `service.paths` returns the resolved project root and local import directory. Stage the WAV there and use `asset.register` with its root-relative path. |

[Control API live strip and refusal strings](../../contracts/control-api.md#maolan-live-strip)

### Block X2 verification

- Code head `8a46d6e` updates the daemon regression to check that a second
  socket client sees the same startup warning. The previous workspace run
  failed on the old one-read assertion.
- GitHub Actions passed `scripts/check` on `8a46d6e` and `d2a2564`, including
  Nix evaluation and lint, Rust formatting and Clippy, fixtures, and 594
  locked workspace tests with 7 ignored. The Maolan job passed 72 adapter
  tests, 31 plug-in host tests and 5 Xyn Sampler CLAP tests. The shell job
  passed 129 tests. [Code CI](https://github.com/xynprize/XYN.OS/actions/runs/48574298075),
  [updated branch CI](https://github.com/xynprize/XYN.OS/actions/runs/48576577780)
- Windows Rust 1.99.1 passed `cargo fmt --all --check` and
  `cargo test -p xyn-model -p xyn-protocol --locked --offline` with 20 tests
  passing. Locked offline Clippy passed with warnings denied for all model
  and protocol targets and the XynScript library. The XynScript library also
  passed `cargo check -p xyn-script --locked --offline`. Its Windows test
  build stops in the Linux-only `seccompiler` dependency. Windows formatting,
  the 20 model and protocol tests, and those Clippy checks also passed on
  `d2a2564`.
- WSL `cargo fmt --all --check` passed on `d2a2564`. The local `scripts/check`
  retry stopped at `nix flake check --no-build` because the Nix daemon socket
  refused the connection.
- The DAOS preflight parsed the embedded Python and passed three SoX
  statistic checks for zero, nonzero and missing values.
- The manual GitHub VM workflow on `54c9378` passed `audio-smoke`,
  `control-preview` and `daos-smoke`. The DAOS log confirms the hard-left
  channel check, silence after removing a stopped clip, and playback after
  undo. The DAOS test file is identical at `d2a2564`.
  [VM job](https://github.com/xynprize/XYN.OS/actions/runs/48518781159/job/149064059872)

No dependencies, licences or project schema changes. Revert `8a46d6e`,
`eae9f7e` and `54c9378` in that order to roll back prompt 47.
Blocks X and X2 are complete. The table on PR #104 predates those runs.
Ethan's manual window testing is next. Claude writes the follow-up prompts
from those results.
