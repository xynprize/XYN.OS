Effort: medium (block M, prompts 41 and 42)

# 41: input contract and handoff to the shell and the Control API

Branch: `codex/c1-input-contract`, from 40's branch.

Write `contracts/input.md`:

- The four modes, the transitions and who triggers each (user toggle, shell focus report, device loss).
- Events: `input.modeChanged { from, to, cause }`, `input.notesReleased { count, cause }`, `input.gaps` after a keymap load. Payload shapes as JSON with examples.
- Proposed Control API routes for Codex 2 to add, marked **proposal**: `input.mode.get`, `input.mode.set`, `input.focus.report { textField: bool, windowFocused: bool }`, `input.keymap.load { preset, userFile }`, `input.keymap.describe`, `macro.record.start { name }`, `macro.record.stop { save, overwrite }`. Scopes: all need the `edit` capability except `get` and `describe` (`read`); agents can never call `input.focus.report` (only the shell knows focus).
- The proposed `view:` action ids from 39, with a one-line meaning each, as a list the UI session can adopt or rename.
- The gap table from 39.
- What is not done: the evdev device permission (a NixOS module choice), MIDI keyboards over ALSA (same ring later), DJ mode (after v1), any drawing of the mode indicator.

Add a `xyn-input` example binary that replays a fixture event file through the resolver and the piano path and prints mode changes and framed notes. No live device access in the example.

Notes file and checks.
