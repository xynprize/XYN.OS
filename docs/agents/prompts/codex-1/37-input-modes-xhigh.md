Effort: xhigh (block K, prompts 37 and 38)

# 37: input modes and the key model (new crate `xyn-input`)

Branch: `codex/c1-input-modes`, cut from `origin/main` (not from the chain 4 stack: this crate needs nothing from it). New crate `crates/xyn-input`. Read docs/03-daw.md (shortcut mapping, one action registry, no conflicts with ordinary OS controls), docs/13-rust-tui.md (never bind typed space while editing text) and docs/01-product.md before you start.

## What Ethan asked for

DAW keyboard shortcuts native to the OS, close to FL Studio and Pro Tools, as an input mode, because single-key commands (FL's T and C) would take over keys that normally type. Plus keyboard-to-piano. Later he added: "maximize our keyboard", keys run scripts and macros (prompts 39 and 40).

These are **input modes**, a keymap layer inside the one Music environment. They are not OS operating modes, which docs/12-roadmap.md rules out. Say so in the crate docs.

## The modes

| Mode | Plain letter keys do | Chords (Ctrl/Alt/Shift + key) |
|---|---|---|
| `Off` | type into the focused app as normal; xyn-input consumes nothing | XynOS chord bindings only |
| `Studio` | single-key commands from the active keymap (FL's T, C and so on) | chord bindings |
| `Piano` | play notes (prompt 38) | chord bindings, so Ctrl+S still saves |
| `Typing` | type text; no commands, no notes | only the chords a text field doesn't own |

- `Typing` is never picked by the user. It is forced while the shell reports that a text field has focus, and the previous mode comes back when focus leaves. A focus report while already typing is idempotent.
- One toggle binding moves between `Studio` and `Piano`. A second binding turns studio keys off and back on (`Off` ⇄ last of Studio/Piano). Both are data in the keymap (prompt 39); the built-in default is Ctrl+T for Studio ⇄ Piano (FL Studio's typing-keyboard toggle) and Ctrl+Shift+T for Off. Document both as defaults Ethan can change.
- Losing window focus (the shell reports it) behaves like `Off` for consumption: nothing is consumed and nothing plays, so keys never act on a window the user isn't looking at.
- Every mode change emits a `ModeChanged { from, to, cause }` event. The on-screen indicator is drawn by the UI session's shell from this event; this crate draws nothing.

## Key model

- Keys are Linux evdev key codes (`KEY_*` values from `linux/input-event-codes.h`), not characters, so a binding means the same physical key on every layout. Keep a static table of the codes used, with the header's names, and a test that checks a sample of values against the header's numbers written in the test.
- A `Chord` is a key plus a modifier set (Ctrl, Alt, Shift, Super; left and right count as the same). Super chords are never resolvable by xyn-input: the desktop owns them (docs/03-daw.md proposes Super+R/M/P/T for the shell, which is the UI session's job).
- Reserved, never bindable, rejected at load: any Super chord, Ctrl+Alt+F1 to F12, Ctrl+Alt+Delete, Alt+Tab, Alt+F4, Print, power and media keys. Put the list in one const with a doc comment saying why.
- Key repeat (evdev value 2) never re-triggers a command or a note. Track held keys so a key released after a mode change is handled against the mode it was pressed in.

## The resolver

`Resolver::handle(event) -> Resolution` where `Resolution` is one of `PassThrough` (the app gets the key), `Consumed(Target)`, `Note(...)` (Piano; filled in by 38) or `ModeChanged(...)`. A target is an opaque action reference that 39 defines; here use a placeholder enum the next prompt extends.

- Lookup is O(1): a fixed array indexed by key code (codes fit in 0..=0x2ff) per modifier set per mode, built once at keymap load. No hashing, no allocation in `handle`.
- The resolver is a plain state machine with no I/O and no clock. It is the single authority on whether a key is consumed, so the shell asks it rather than keeping its own copy of the mode.

## Tests

Table-driven tests over event sequences: every mode transition including Typing override and restore, focus loss, held key across a mode change, repeat suppression, reserved chords rejected, Off consuming nothing, Piano letting Ctrl chords through. A proptest that random event sequences never leave a key marked held after its release and never consume a key in `Typing` that a text field needs (letters, digits, space, Backspace, arrows, Enter).

Notes file entry and the usual checks. Big-O in doc comments.
