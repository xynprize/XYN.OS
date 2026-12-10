Effort: high (block L, prompt 40a)

# 40a: review fixes on the input crate (Devin on #115 and #116)

Branch: `codex/c1-input-fixes`, cut from 40's branch (or from `origin/codex/c1-input-keymaps` if 40 hasn't pushed). Run it at the end of block L, after 40. If 47a (`codex/c1-click-fixes`) hasn't run yet, run it before this one; its branch stays off the input stack.

- Red (#116, `crates/xyn-input/src/piano.rs`): Piano can open with Ctrl stuck. The evdev reader starts with the modifiers the shell reported when the mode shortcut was pressed, and only a raw release from the selected keyboard clears them. If Ctrl was released before the reader opened, or on another keyboard, the next Z looks up Ctrl+Z and plays nothing. Fix: seed the raw modifier state from the selected device's current key state when the reader opens (evdev can query held keys); if the backend can't, let the shell's release clear a shell-seeded modifier, but never let a late shell event undo a newer raw transition. Test: enter Piano with the shortcut, deliver the Ctrl release only through the shell, then a raw Z press sounds C4. A second test with the release on another keyboard.
- Yellow (#115, `crates/xyn-input/src/key.rs` and `resolver.rs`): three desktop keys can be bound in a custom keymap: `KEY_SELECTIVE_SCREENSHOT` (0x27a), `KEY_MEDIA_REPEAT` (0x1b7) and `KEY_STOP_RECORD` (0x271). Add them to `named_keys!` and the reserved table, and extend the reserved-binding test so plain and modified presses of each stay unavailable to keymaps.

Devin also flagged items on #117 in `shell/` and `modules/look/`; those came in with the merge of main and are the design thread's, not yours. Leave them.

Done when: each item has its test, the checks pass, and the notes file lists each fix with its test name. Then stop: end of block L.
