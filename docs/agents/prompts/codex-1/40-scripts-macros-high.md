Effort: high (block L, prompts 39 and 40)

# 40: keys that run XynScript, and a macro recorder

Branch: `codex/c1-input-macros`, from 39's branch. Code in `crates/xyn-input`. Ethan: "maximize our keyboard, you know, we can use our keyboard to run scripts and macros and stuff."

## Script bindings

- `script:<name>` runs a XynScript file from the user's XynOS scripts folder (path given by the host; default documented as `$XDG_CONFIG_HOME/xynos/scripts/`). The name maps to `<name>.xyn` inside that folder only: reject `/`, `..`, absolute paths and symlinks that leave the folder, and cap file size (state the cap).
- The file is planned with `xyn_script::lower` (read `crates/xyn-script/src/lowering.rs`; you may depend on `xyn-script`, but don't edit it, it is Codex 2's crate). The resolver returns `Consumed(Target::Script(...))`; planning and dispatch happen off the input path through a `ScriptHost` trait the daemon will implement. A lowering error becomes a typed error the shell can show, with the script name and byte span.
- XynScript only. No shell commands, no `exec`, no arbitrary programs bound to keys. Say so in the docs; if Ethan wants shell scripts on keys later, that is a separate decision.
- Caching: parse on first use and when the file's modification time changes. Never re-read on every press.

## Macro recorder

- `macro.record.start` / `macro.record.stop` are calls on this crate (Codex 2 adds the routes later; prompt 41 writes the proposal). While recording, the host reports each registry action it dispatches with its arguments. The recorder stores actions, never keystrokes, and records nothing while the mode is `Typing`.
- On stop, emit XynScript source for the sequence and verify it: lower the emitted source against the same snapshot fixture and check the result equals the recorded commands. A step XynScript can't express is listed by name and the macro is not saved; partial macros are never written. Write the emitter here, in `xyn-input`, not in `xyn-script`.
- Save atomically to the scripts folder as `<name>.xyn` (write, fsync, rename), refuse to overwrite an existing file unless the call says so, and bind it with `macro:<name>` in the user keymap file from 39.
- Limits: at most 32 steps (the same limit `lower` enforces) and a stated maximum recording time. Hitting a limit stops recording with a typed reason.

## Tests

Path escapes rejected, cache reload on change, lowering error surfaced with span, recorder round-trip for each supported action kind using a snapshot fixture under `crates/xyn-input/tests/fixtures/`, unsupported step refuses the save, Typing suppresses recording, atomic save leaves no partial file when the write fails (inject the failure), overwrite refused by default.

Notes file and checks.
