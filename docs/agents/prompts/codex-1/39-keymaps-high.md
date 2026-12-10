Effort: high (block L, prompts 39 and 40)

# 39: keymaps as data, FL Studio and Pro Tools presets

Branch: `codex/c1-input-keymaps`, from 38's branch. Code in `crates/xyn-input`.

## Format

- One TOML file per keymap (add the `toml` crate after checking its licence; record it in the notes file). Sections per mode: `[studio]`, `[piano]`, `[chords]` (any mode except Off for plain keys), `[toggles]`.
- A binding maps a key or chord, written like `"T"`, `"Ctrl+Shift+T"`, `"F7"`, `"Num3"`, to a target:
  - `route:<name>`: a Control API route (for example `route:transport.play`).
  - `view:<id>`: an action the shell's views handle (tools, opening a view, zoom). Define the ids this chain needs in `contracts/input.md` as a proposal (prompt 41). The UI session adopts or renames them; don't edit `docs/design/` or `crates/xyn-tui`.
  - `script:<name>` and `macro:<name>`: prompt 40.
- Validation goes through an injected `ActionCatalog` trait (is this route or view id known, does it take arguments). Ship a test catalog from fixture data. Don't depend on Codex 2's crates for the catalog; `xyn-protocol`'s route list will be wired in later.
- Load errors carry the file, line and key text. Unknown targets don't fail the load: they go in a `gaps` list so a preset can name actions XynOS doesn't have yet. Duplicate bindings in one mode, reserved chords (37) and any plain key bound in `[chords]` fail the load.

## Presets

Ship three files under `crates/xyn-input/keymaps/`: `xynos.toml` (the default), `fl-studio.toml`, `pro-tools.toml`. Each binding carries a `source` comment. The tables below are a starting point; add more only where you can name where the binding comes from, and mark anything you can't confirm `# unverified`. Never copy text, icons or layouts from either product; key-to-function bindings only.

FL Studio (Studio mode, single keys in the playlist and piano roll): P draw, B paint, D delete, T mute, C slice, E select, Z zoom, Y playback. Chords and globals: Space play/stop, Ctrl+Z undo, Ctrl+S save, F5 playlist, F6 channel rack, F7 piano roll, F9 mixer, Ctrl+T typing keyboard to piano.

Pro Tools (Studio mode corresponds to its commands keyboard focus): A trim start to cursor, S trim end to cursor, D fade in, G fade out, F fade, B separate clip, C copy, X cut, V paste, Z undo, R zoom out, T zoom in, E zoom toggle. Chords: Space play/stop, Ctrl+Space record, Ctrl+E separate clip, Ctrl+D duplicate, Ctrl+Z undo, Ctrl+S save, F1 to F4 edit modes (shuffle, slip, spot, grid), F5 to F10 tools (zoomer, trimmer, selector, grabber, scrubber, pencil), Ctrl+= switch edit and mix windows.

Map each to the nearest XynOS route or view id. Where XynOS has no such action, leave the binding in place with its target and let it land in `gaps`. Write the gap table into the notes file so Codex 2 and the UI session can pick it up. Don't add routes yourself; routes are Codex 2's.

## Switching and user overrides

- The active keymap is a preset plus an optional user file that overrides single bindings or unbinds them (`"T" = "none"`). Merge is O(bindings).
- Swapping keymaps while keys are held releases them first, as in 38.
- A `describe()` call returns every binding in the active map with its mode, key, target, label and source, for the shell's help and the command palette.

## Tests

Every preset loads with zero errors against the test catalog and its gaps list matches a snapshot. Round-trip parse, override and unbind, every load error class with line numbers, reserved chords, and a resolver test that the FL preset's T in Studio mode resolves to its mute target while T in Typing passes through.

Notes file and checks.
