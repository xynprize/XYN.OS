# XynOS keyboard input

`xyn-input` maps physical keys to actions and queues timestamped Piano notes
for the audio callback. Off, Studio, Piano and Typing are keyboard layers
inside the XynOS Music environment. The shell supplies window and text-widget
focus and renders each `ModeChanged` event. Only the focused window can
consume keys.

`Keymap::defaults()` uses Ctrl+T to switch Studio and Piano, and
Ctrl+Shift+T to switch Off or resume the last layer. Supply different
bindings to change the defaults. Off passes plain keys to the app.
Only explicitly mapped Off chords can act. Typing temporarily overrides
the selected layer and leaves text entry and widget-owned shortcuts alone.
Desktop shortcuts including all Super chords stay with the desktop.

Bindings identify Linux evdev physical keys and exact logical modifier
sets. A consumed key's release and repeats are suppressed without
repeating its action. Consumers should dispatch only `Target::Action`
to the action registry. The resolver performs no I/O and allocates its
fixed lookup table during keymap construction.

## Raw keyboard opt-in (NixOS)

By default `xyn.piano.keyboard = null;` and `EvdevSource::default()` is
disabled. Ctrl+T and loading a keymap cannot grant access. To opt in,
identify the chosen keyboard with `udevadm info --query=property --name
/dev/input/by-path/<chosen>-event-kbd` and copy its exact ID_PATH and
ID_SERIAL into the host configuration. Example only:

```nix
xyn.piano.keyboard = {
  path = "pci-0000:00:14.0-usb-0:3:1.0";
  serial = "Example_Keyboard_123";
};
```

After activation and a reboot, logind grants the active local seat access
to that device. **Other processes in that user's session can also read it.**
Choose a dedicated keyboard. A missing ID or moved USB port needs a new
selection. Devices without unique serials can be indistinguishable on the
same port. Remove the option and reboot to revoke the grant and close old
descriptors. No host here opts in.

Pass `EvdevSource::selected_keyboard()` to `PianoInput::new` to use this
selection. Only the udev link `/dev/input/xyn-piano` is tried. A missing
link or denied open returns to Studio. In a guest check the default, then
attach two keyboards, verify only the chosen device gets the ACL and makes
notes, test Typing, focus loss and unplug with held keys, then revoke.

## Piano input and timing

The bottom row starts at MIDI C4 (note 60), and the top row starts one
octave higher. The physical-key mapping is in the default bindings.
`-` and `=` step the octave down and up. `[` and `]` step velocity
by ten. The velocity starts at 100 and stays between 1 and 127.
Rebinding uses the same keymap as Studio. A key keeps the pitch it
started, even after an octave change. Out-of-range pitches are silent
and counted.

Feed shell focus and key events to `PianoInput::handle` on the
control/input side. Handle its layer changes and dispatch ordinary
actions through the shell registry. Piano keys and adjustments come
from the raw source, so delivering the same shell key cannot play it
twice. On 64-bit Linux, `EvdevSource` opens a selected keyboard
read-only and nonblocking. Use `readiness_fd` to wait for readiness
on the input side. Apply focus changes before polling the source.
The descriptor closes outside focused Piano, including when a text
field takes focus. While closed, the input layer reads no raw events.
Keep raw key codes out of logs, persisted data and IPC, and send only
timed notes from the reader path to audio. Leaving Piano releases held
pitches before the mode-change result is returned. A permission failure
leaves Studio available.

Timestamps originate in the kernel's event record. The pinned
`rustix` version has no safe wrapper for `EVIOCSCLOCKID`, so the reader
converts the realtime timestamp to monotonic nanoseconds using a
bracketed clock sample. The estimate incurs clock sampling error
and can be wrong if the wall clock steps between the event and its
conversion. The audio adapter supplies block timestamps from the
same monotonic epoch. Any regressing input timestamps are normalized
to keep note order.

Move the prepared `LiveNotes` consumer to the audio callback.
`drain_block` fills caller-provided storage at rounded sample frames.
Late events land at frame zero, and future events or events that
do not fit in the output stay pending. The producer overwrites
the oldest pending note-ons first. An independent preallocated
`rtrb` queue reserves release capacity for every admitted onset.
If a stalled consumer exhausts that reserve, new onsets are refused
until space is available. Admitted note-offs are preserved.
Prepare and destroy the endpoints off the audio thread.

Fixture tests cover focus, clock-to-frame placement, queue overflow,
and allocation counts. Shell/audio integration remains pending.

## Keymap presets

Call `load_keymap(Preset::default().file(), user, catalog)` to load
the XynOS preset, or select `Preset::FlStudio` or `Preset::ProTools`.
The shell supplies the action catalog and dispatches returned IDs. Targets
missing from the catalog appear in `gaps`. Routes that need arguments
cannot be bound directly. The save shortcut uses a shell action so the
shell can supply the current project path or offer Save As.

The XynOS and FL Studio presets map Space to playback toggle, Ctrl+S
to save, and F5 through F9 to Arrange, Channel Rack, Piano Roll, Plugin
Picker, and Mixer. The plain shortcuts apply in Studio. Typing keeps
letters and space available to the focused widget.

Pass the user's TOML as the optional `user` file to `load_keymap`.
`[studio]` applies in Studio, `[piano]` selects notes and piano adjustments,
`[chords]` applies modifier chords across layers, and `[toggles]` binds
the mode controls. This override removes the default T binding and adds
F11 as a transport shortcut in Studio.

```toml
[studio]
T = "none"
F11 = "view:transport.toggle" # source: my keymap

[chords]
"Ctrl+S" = "view:project.save" # source: my keymap
```

`describe()` exposes the resolved targets, labels and source comments.
`PianoInput::replace_keymap` queues note-offs before installing the new
bindings. A held physical key must be released before it can play again.

Preset sources: [Image-Line shortcut manual](https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/basics_shortcuts.htm)
and [Avid Pro Tools Shortcuts Guide](https://resources.avid.com/SupportFiles/PT/Pro_Tools_Shortcuts_2025.10.pdf).

## Script bindings and recorded macros

A binding such as `F12 = "script:edit"` or `Ctrl+F12 = "macro:edit"`
under `[studio]` resolves to a name in the active keymap. Quote chord
keys such as `"Ctrl+F12"` in TOML. Resolve that name before
handing it to a worker, especially if the map can change. The worker
passes it to `ScriptDirectory::run` with a `ScriptHost` that supplies
an applied project snapshot, scripting bindings, and fresh request
and object IDs.

The host selects the scripts directory, normally
`$XDG_CONFIG_HOME/xynos/scripts/`. A name is 1–64 ASCII letters,
digits, underscores or hyphens. It selects one regular `.xyn` file of
at most 64 KiB. File symlinks are rejected. The runner does not reread
unchanged files. It reuses plans that generate no IDs when the snapshot
and bindings match, and lowers again when a fresh plan is needed.
The language is XynScript. Bindings cannot run shell commands or
arbitrary programs.

The host feeds the recorder dispatched actions and their arguments.
The recorder ignores actions in Typing and accepts up to 32 steps
over two minutes. It verifies the whole sequence against the
pre-recording snapshot. Actions that cannot be expressed faithfully
are reported by name. Channel gain uses the script's channel slot
bindings. Tempo and seek-to-marker must be standalone macros.

Save the verified `.xyn` file, then bind it in the user's TOML.
Each file is published atomically on its own. A failed TOML bind
leaves a verified script that can still be bound later. Saving over
an existing script requires an explicit overwrite flag.

## Replay and benchmarks

```sh
cargo run --locked -p xyn-input --example replay -- crates/xyn-input/tests/fixtures/replay.events
cargo bench --locked -p xyn-input --bench keyboard
```

The replay prints mode changes and framed notes from synthetic input. The
Criterion harness times a resolved Studio press/release pair, the audio drain
at 64 and 1,024 frames with 0, 8 and 128 queued note events, and parsing and
building each preset against the same fixture catalog as the keymap tests.
The drain benchmark uses synthetic note-on/off pairs at 48 kHz and refills
the queues outside the timed interval. These measurements cover crate
operations. Device input, scheduling and audio output require separate
latency measurements.

## Integration remaining

- The shell reports focus, renders the mode indicator and supplies the view
  action catalog.
- The daemon wires the proposed routes and events, dispatches registry actions
  and supplies the script host and macro recorder lifecycle.
- The OS owner selects permissions for the authorized evdev keyboard.
- The audio adapter translates `FramedNote` into timed sampler events and
  supplies audio block timestamps on the input clock's monotonic epoch.

See the [input contract](../../contracts/input.md).
