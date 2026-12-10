Effort: high (block W, prompts 39 to 43)

# 39: review fixes on the daemon chain (36b, 37a, 38a)

Branch: `codex/c2-review-fixes-8`, cut from `origin/codex/c2-daemon-parity` after `git fetch`. Claude pushed three commits there (engine/maolan only: its Cargo.lock, its Nix source list, and an adapter that now refuses strip fields it cannot play and implements `EngineControl::restart`). Keep them; don't edit `engine/`.

Each fix gets a regression test that fails before the fix.

36b (Devin on #100):
- Red: a missing remembered checkpoint calls `warn_startup`, which also sets a sticky engine failure, so `xynd` with `NullEngine` (no restart) refuses `project.open` and `project.create` for the rest of the session. A missing checkpoint is a startup warning only: start with the default project, keep the remembered path until an explicit attachment change succeeds, and keep the engine-failed gate for real engine or graph restore failures. Test: save, stop, rename the checkpoint, start, then open the renamed project.
- Yellow: on a paged `project.get`, the startup warning sits beside `projectChunks` and `SocketClient::query` drops it when it reassembles the pages. Keep the warning through reassembly (serialize it into the snapshot before paging, or carry the first page's warning). Test through the CLI client.
- Yellow: the REPL's `:latency` prints only `masterDelaySamples`, so a track routed to a bus shows no main-output compensation. Show the bus-edge field too. Test a bus edge with nonzero compensation.

37a (Devin on #109):
- Red: `LibraryServices::poll` never calls `ScanQueue::begin_batch`, so after the first batch's start budget is spent every later `plugin.scan` answers `queued` and waits forever. Give the daemon a bounded batch lifecycle: open a new batch at a safe boundary, or answer an explicit exhausted state with a supported way to resume. Test a submission after the first budget is spent.
- Yellow: `plugin.list` shows Lab builds only when their class UID matches an installed descriptor, and only the newest eight. Give Lab builds their own pageable entries; keep the installed catalog separate for restore.

38a (Devin on #110):
- Yellow: the TUI's new default mixer keys make an existing `keys.json` override (for example `{"mute":"o"}`) a conflict, and the mixer exits at start. Explicit user bindings win over newly added defaults; only conflicts between explicit overrides are errors; a displaced default shows in help without a binding. Startup test with a previously valid override.

Window ask (Devin on #117, confirmed by the design thread):
- Red: `xynd` saves an attached project only at shutdown, and the XynOS window can't checkpoint through the socket (`project.get` doesn't report the open file's path). Each fader movement is a journalled edit, so after 4096 records (a few minutes of dragging) the journal is full and the service refuses edits and undo. Add a bounded periodic checkpoint for attached writable projects in `xyn-daemon`: after N journalled edits or T seconds of edits (pick and document both, well under the limit), save on the control thread at a safe point between requests, then truncate the journal. A failed checkpoint is a typed warning on the event stream, never a lost edit. Also report the open path in `project.get` (the window may save after each gesture too). Test: more than 4096 gain edits through a linked session never hit the limit, and crash recovery still restores the last edit.

Done when: every item above has its test, `scripts/check` passes, and the notes file lists each fix with its test name.
