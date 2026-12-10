Moved (2026-12-02): the pattern playback thread (Claude, branch `claude/project-thread-0oavtk`) does this prompt. Codex 2: do not run it.

Effort: xhigh (block X, prompt 46)

# 46: pattern clips play live, in time with the export

Branch: `codex/c2-live-patterns`, from 45's branch. Steps 4 and 5 of the pattern playback plan.

1. **One source of note events.** The export turns a pattern clip into note events in `crates/xyn-control/src/project/render.rs` (steps are key 60 on channel 0, a 16th each; piano-roll notes on channel 1; cut to the clip's offset and length; placed at the clip's start tick). Move that into one public function in `xyn-control` (no Maolan types) that both the export and the adapter call, so they can't drift. Export output must stay bit-identical; keep a test that proves it.
2. **MIDI files.** For each placed pattern clip on an instrument track, write a small Standard MIDI File with exactly those events, at 960 ticks per beat, with the project's tempo changes from the clip's start onward, so Maolan's own tick-to-sample conversion lands where the export does. Name it by the hash of its contents in the engine's working directory, so an edited pattern is a new file and Maolan's MIDI cache is never stale. Use Codex 1's `xyn-midi-file` crate to write it if it can; otherwise a few lines of writer with tests.
3. **Placement.** `AddClip` (MIDI kind) at the clip's start sample. `clip.place`, `clip.move`, `clip.resize`, `clip.remove` (43), pattern edits (`pattern.setSteps`, `pattern.setNotes`) and tempo-map edits re-place exactly the clips they touch.
4. **Refusals.** A pattern clip on an instrument track with no sound is refused with "set the instrument's sound first (instrument.set)", never played as silence. A pattern clip on an audio track stays refused.
5. **Undo, redo, open and the crash takeover** rebuild the clips (step 5).

Tests (fake backend): the events in a written file equal the export's for the same clip, including a tempo change inside the clip and a trimmed clip; an edit re-places only the touched clips; the content hash changes with the content; undo of a move puts the clip back; restart rebuilds the files and clips.

Checks as in 44, plus the workspace checks for the `xyn-control` change.

Then stop: this is the end of block X. Block X2 (high, 47) is next.
