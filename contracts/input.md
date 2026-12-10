# Keyboard input contract

`xyn-input` resolves physical Linux key codes and exact modifier sets inside the
Music environment. The shell supplies focus and key events. The daemon and shell
dispatch resolved routes and view actions off the audio thread. Only the timed
Piano source produces notes for the audio callback.

## Modes and transitions

| Effective mode | What happens to keys | Who changes it |
| --- | --- | --- |
| Off | Plain keys pass through. With window focus, an explicitly mapped Off chord can act. With the window blurred, every key passes through. | The user toggles Off or the shell reports window blur. The Off toggle resumes the last selected playing layer. Refocusing restores the effective layer from the current selection and text focus. |
| Studio | Resolves studio shortcuts and shared chords. Starts in Studio. | The user toggles from Piano or resumes Studio from Off. A Piano device disconnect or reader error falls back to Studio. |
| Piano | The raw reader owns notes and piano adjustments while the shell window has focus. Shared modifier chords can still resolve on the shell side. | The user requests Piano from Studio or resumes a previous Piano selection. Text focus and window blur suspend Piano. A failed device open falls back to Studio. |
| Typing | Text keys and widget-owned chords pass through. Other mapped chords can still resolve. | The shell reports text-field focus in a focused window. Text blur restores the user's selection. Window blur takes precedence and makes the effective mode Off. |

The default user toggles are Ctrl+T for Studio/Piano and Ctrl+Shift+T for Off/resume.
An input normally resolves once per press. Held bindings suppress repeat actions and
retire on release. Desktop-reserved keys, including Super chords, pass through.

On leaving Piano, queue one note-off for each held MIDI pitch with an admitted
onset before reporting the mode change. A keymap swap queues the same releases
before installing the new map and keeps held raw keys from sounding again until
released. Read shell focus changes before polling the device. The reader closes
when effective mode leaves Piano. It opens only for focused Piano and returns
typed errors on permission or device failure. Keep physical input out of logs,
persisted state and event payloads.

## Proposed event payloads

Use the existing Control API event envelope. The following examples show only the
payloads. Publish `input.notesReleased` before `input.modeChanged` whenever a
transition queues releases. These are control-side events. The audio callback
drains the queued notes using its own block timestamps.

`input.modeChanged` reports effective `from` and `to` modes (`off`, `studio`,
`piano`, `typing`). `cause` is `togglePiano`, `toggleOff`, `textFocus`,
`windowFocus`, `deviceDisconnected`, `readerError`, or `userSet` for the proposed
explicit mode setter.

```json
{"from":"piano","to":"typing","cause":"textFocus"}
```

`input.notesReleased` reports a positive integer `count` of distinct pitches
whose note-offs were queued. `cause` follows the mode-change values or is
`keymapChanged` on map replacement.

```json
{"count":2,"cause":"textFocus"}
```

`input.gaps` follows each successful keymap load, including an empty `gaps` array
when every binding resolves. Each gap identifies the configured binding by mode,
chord, target, source filename and one-based line number. The chord comes from
keymap data.

```json
{"preset":"fl-studio","gaps":[{"mode":"studio","chord":"P","target":"view:tool.draw","file":"fl-studio.toml","line":8}]}
```

## Control API routes (proposal)

| Proposed route | Arguments | Capability and behavior |
| --- | --- | --- |
| `input.mode.get` | `{}` | `read`. Return the effective mode and the user-selected layer. |
| `input.mode.set` | `{ "mode": "off" \| "studio" \| "piano" }` | `edit`. Select the user layer. Focus still determines the effective mode. |
| `input.focus.report` | `{ "textField": bool, "windowFocused": bool }` | `edit` and authenticated shell identity. Apply both focus values together. Agents can never call this route, even with `edit`. |
| `input.keymap.load` | `{ "preset": "xynos" \| "fl-studio" \| "pro-tools", "userFile"?: string }` | `edit`. Resolve the optional user override through host configuration, validate the entire map, release held notes, install the map and publish gaps. |
| `input.keymap.describe` | `{}` | `read`. Return effective bindings with mode, chord, target, label and source. |
| `macro.record.start` | `{ "name": string }` | `edit`. Start recording dispatched registry actions against the current project snapshot. |
| `macro.record.stop` | `{ "save": bool, "overwrite": bool }` | `edit`. End recording. Verify and save the XynScript when requested. Require explicit overwrite for an existing script. |

The shell is the source of focus. On attach or reconnect, it reports the current
window and text-field focus before enabling the raw reader. The daemon should
clear trusted focus when the shell session disconnects. Codex 2 owns route and
event registration, capability enforcement, and the registry adapter.

## Shell action IDs (proposal)

| Action ID | Meaning |
| --- | --- |
| `view:transport.toggle` | Toggle playback using the current transport state. |
| `view:project.save` | Save to the current project path or open Save As. |
| `view:arrange` | Open the playlist. |
| `view:channel-rack` | Open the channel rack. |
| `view:piano-roll` | Open the piano roll for the selected pattern or channel. |
| `view:plugin-picker` | Open the plug-in picker. |
| `view:mixer` | Open the mixer. |
| `view:tool.draw` | Select the tool for drawing individual items. |
| `view:tool.paint` | Select the tool for placing repeated items. |
| `view:tool.delete` | Select the delete tool. |
| `view:tool.mute` | Select the mute tool. |
| `view:tool.slice` | Select the slice tool. |
| `view:tool.select` | Select the item or range selection tool. |
| `view:tool.zoom` | Select the zoom tool. |
| `view:tool.playback` | Select the tool for auditioning from an edit position. |
| `view:tool.trim` | Select the clip edge trim tool. |
| `view:tool.grab` | Select the tool for moving items. |
| `view:tool.scrub` | Select the timeline scrub tool. |
| `view:tool.pencil` | Select the tool for drawing editable data. |
| `view:edit.trim-start` | Trim the selected clip's start to the cursor. |
| `view:edit.trim-end` | Trim the selected clip's end to the cursor. |
| `view:edit.fade` | Create a fade from the active selection. |
| `view:edit.fade-in` | Fade in at the leading edge of the selection. |
| `view:edit.fade-out` | Fade out at the trailing edge of the selection. |
| `view:edit.separate` | Split the selected clip at the cursor or selection edges. |
| `view:edit.duplicate` | Duplicate the active selection. |
| `view:edit.copy` | Copy the active selection. |
| `view:edit.cut` | Cut the active selection. |
| `view:edit.paste` | Paste into the active view at the edit position. |
| `view:edit.zoom-in` | Zoom in on the edit view. |
| `view:edit.zoom-out` | Zoom out of the edit view. |
| `view:edit.zoom-toggle` | Toggle between the current and saved edit zoom. |
| `view:edit-mode.shuffle` | Use ripple-style edits that move neighboring clips. |
| `view:edit-mode.slip` | Allow freely positioned edits. |
| `view:edit-mode.spot` | Choose edits by explicit timeline position. |
| `view:edit-mode.grid` | Snap edits to the timeline grid. |
| `view:edit-mix.toggle` | Switch focus between edit and mixer views. |

### Preset gaps against the fixture catalog

| Presets | Missing targets |
| --- | --- |
| XynOS, FL Studio | `view:tool.` draw, paint, delete, slice, select, zoom, playback |
| Pro Tools | `view:edit.` trim-start, trim-end, fade, fade-in, fade-out, separate, duplicate, copy, cut, paste, zoom-in, zoom-out, zoom-toggle |
| Pro Tools | `view:edit-mode.` shuffle, slip, spot, grid |
| Pro Tools | `view:tool.` zoom, trim, select, grab, scrub, pencil, plus `view:edit-mix.toggle` |

Actual gaps depend on the shell's action catalog. The Pro Tools preset's
Ctrl+Space record mapping is marked unverified in the preset file.

## Fixture replay

```sh
cargo run --locked -p xyn-input --example replay -- crates/xyn-input/tests/fixtures/replay.events
```

The example takes a synthetic text fixture and prints mode changes and framed
MIDI notes. It uses a fake `InputSource` with the production resolver, Piano path
and audio drain. Each record has a kind and a nanosecond timestamp. `shell`
records add a `KEY_*` name, a value (`0` up, `1` down, `2` repeat) and `none`,
`ctrl` or `ctrl+shift`. `raw` records add a `KEY_*` name and the same value.
`text` and `window` take a focus boolean. `disconnect` simulates loss of the source.
`block` drains a 64-frame window at 48 kHz starting at the given timestamp, after
the preceding records have been submitted. Blank lines and `#` comments are allowed.

## Integration remaining

- The OS owner and Ethan choose the NixOS device permission for the selected
  evdev keyboard.
- The shell owns the mode indicator, focus reporter and view actions. The daemon
  owns route and event wiring, action dispatch and the script worker.
- The engine adapter maps `FramedNote` to the sampler's timed note format. ALSA
  MIDI keyboard input can use the same ring in a later integration.
- DJ mode is deferred until after v1.
