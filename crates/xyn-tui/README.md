# Xyn mixer

Build with `cargo build -p xyn-tui --locked` and run `target/debug/xyn-tui`.
The mixer uses the running Xyn control service at
`$XDG_RUNTIME_DIR/xyn/control.sock`. Select a different socket with
`--socket /absolute/path/to/control.sock`.

| Key | Action |
|---|---|
| Up / Down or k / j | Select a track |
| + / − | Nudge gain by 1 dB |
| m / a | Toggle mute / record arm |
| i | Enter a plugin descriptor ID to insert |
| PgUp / PgDn | Page through inserts with absolute slot numbers |
| x | Enter the displayed effect slot to remove |
| u / r | Undo / redo |
| F5 | Refresh from the service |
| q, Esc, Ctrl-C | Exit when editing is inactive. Esc cancels input, and Ctrl-C always exits. |

The mixer displays acknowledged project state. On a revision conflict, it
refreshes the view and reports the conflict. Select the target and retry the
action if it still applies.

Run the pseudo-terminal smoke test with
`python3 crates/xyn-tui/tests/terminal.py target/debug/xyn-tui`.
