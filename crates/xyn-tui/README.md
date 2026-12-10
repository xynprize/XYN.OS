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
| : | Call a native route and inspect the result |
| q, Esc, Ctrl-C | Exit when editing is inactive. Esc cancels input, and Ctrl-C always exits. |

The mixer displays acknowledged project state. On a revision conflict, it
refreshes the view and reports the conflict. Select the target and retry the
action if it still applies.

The status line reports take imports and gives recording warnings priority. From the
mixer, press `:` and enter `service.paths` or a route with optional JSON,
such as `plugin.scan {"candidateId":"fixture"}`. `plugin.list` shows the
candidate's state and whether the scanner is waiting for a fresh batch
budget when the host has configured a scanner. Transaction and preview
routes take their ordinary JSON `commands` and use the displayed revision.
Use the arrow keys to scroll a result and Esc to return to the mixer.
The [Control API](../../contracts/control-api.md#maolan-live-strip) describes
the routes Maolan plays and the refusal messages shown for unavailable work.

Run the pseudo-terminal smoke test with
`python3 crates/xyn-tui/tests/terminal.py target/debug/xyn-tui`.
