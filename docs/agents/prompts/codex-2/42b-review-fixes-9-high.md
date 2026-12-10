Effort: high (block W4, prompts 42c, 42b and 43a)

# 42b: review fixes on 39 to 41 (Devin on #122, #123 and #124)

Branch: `codex/c2-review-fixes-9`, from 42c's branch (`codex/c2-clip-edits-main`), which is on `origin/main`. 39 to 41 merged to main via #130, which also merged recording (#125) and patterns (#128) over them; check each finding below against main's code first, and skip (with a note) any that #130's merge fixes already fixed.

39b (#122):
- Red (`crates/xyn-daemon/src/storage.rs`, `xyn-control` `save_project`): if a checkpoint publishes but clearing the old journal fails, `save_project` installs a fresh zero-record journal marked write-failed, and the next `poll_checkpoint` drops the retry because the record count is zero, so edits stay refused after the disk recovers. Track incomplete journal cleanup separately from the record count and retry it against the already-published checkpoint, keeping writes gated until it succeeds. Test with fault injection: checkpoint succeeds, first cleanup fails, editing resumes after the automatic retry with no manual save.
- Yellow (`crates/xyn-tui/src/keys.rs`): an override that claims Tab (for example `{"mute":"Tab"}`) leaves `panel` unbound, so the TUI can't leave the mixer. Refuse a completed keymap that leaves `panel` unbound, naming both actions; claiming Tab is fine when `panel` is rebound explicitly. Test both.

40b (#123):
- Red (adapter, but yours from 44): `audioClip.remove` reaches `Mirror::apply` in `engine/maolan/src/state.rs`, which has no case for it, so Maolan answers UNSUPPORTED. Fix it in 44 as already planned (item list ends "make the adapter play the routes 40 and 43 added"); nothing to do here except note it in the done entry.
- Yellow (`crates/xyn-control/src/project/bundle.rs`): `project.audit`'s `missingPlugins` lists only effects, not instrument tracks marked `pluginMissing`. Include them, identified by track ID and plug-in ID (no invented instance ID). Test with an unavailable instrument and no effects.

41b (#124):
- Red (`session/recording.rs`): a project replacement (`project.open`, `project.new`, restore) while a recording is pending can journal the take into the new project if it has the same track IDs. Refuse project-replacement commands while a recording is pending (or finish the import first), with a clear error. Test switching to a copy with the same track IDs.
- Red (`crates/xyn-take/src/external/riff.rs`): with a zero `data` size, recovery extends PCM to EOF and swallows a trailing chunk even when a `fact` count marks the end. When a nonzero in-bounds `fact` count exists, check that boundary for a trailing chunk first; keep only the verified extent or return `AmbiguousRecovery`. Fixture: mono Float32, `fact` 480, unset data size, 1,920 sample bytes, an empty `JUNK` chunk. Expect 480 frames or the ambiguity error, never 482. (`xyn-take` is Codex 1's crate; this fix is small and blocks your import, so do it here and say so in the notes.)
- Yellow (`session.rs`): a Play between recording and Stop skips `recording_finished`. Drain it on every successful Stop (adapters return an empty list when there's nothing).
- Yellow (`events.rs`): `events.subscribe` rejects filters with more than seven kinds though the schema advertises nine. Match the runtime limit to the schema, fix the error text, test all nine.

Done when each item has its test and the checks pass. Then carry straight on to 43, cut from this branch.
