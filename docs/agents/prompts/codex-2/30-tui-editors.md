Effort: medium (block F, prompts 28, 29 and 30)

# 30: TUI step grid, note list and live transport

Branch: `codex/c2-tui-editors`, from 29's branch.

## Review fix first (Devin on #37, branch `codex/c2-tui`)

Do this before 30's own work, unless `docs/agents/codex-2.md` already logs it. It came in after block E started, so it lives here.

Narrow panes hide which track is selected. In `crates/xyn-tui/src/main.rs` `track_row` (about line 295, after 24's fix 5), when the pane is narrower than the state width plus 4, the fallback returns `clip_cells(&state, width)`, which drops the selection marker and the whole name. `+0.0 dB  live  disarmed` is 20 cells, so two live, disarmed tracks at 0 dB render as identical rows while the gain and mute keys still edit the selected one. Keep the marker and at least one name cell first, and clip the state instead. Test at a narrow width that two such rows stay distinguishable and the selected row shows its marker. Fix it on `codex/c2-tui`, push, then merge forward through the stack (`c2-events` to `c2-markers`) before cutting 30's branch.

## 30's own work

Extend `xyn-tui` (docs/13-rust-tui.md) on the same socket client:

- A step grid panel for the selected pattern: move with the keyboard, toggle steps, set velocity, change length.
- A note list panel using 25's routes: select, move, resize, transpose, quantize.
- A transport bar driven by 22's event stream: mode, position, tempo, loop and the next marker, all from acknowledged events. Never show playing or recording before the engine acknowledges it.
- Reconnect after `resync` by re-reading the paged snapshot.

Done when: socket integration tests match TUI edits against direct API state, the pseudo-terminal smoke test still restores the terminal on quit, Ctrl-C, resize and connection loss, and a test shows the transport bar unchanged until the mock acknowledges.
