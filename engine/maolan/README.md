# Maolan engine adapter (`xyn-engine-maolan`)

Drives `maolan-engine` 0.4.29 behind `xyn_control::EngineControl` ([ADR 004](../../docs/adr/004-audio-engine.md)),
so the session, and every client on the control socket, can make sound. Lifted from the D04 spike
(`spikes/maolan/src/maolan.rs`). Wiring plan task C2.

The engine is patched: `vendor/maolan-engine` is 0.4.29 from crates.io plus the XynOS patches listed
in its `XYN-PATCHES.md` (stereo width, channel swap, muted recording taps, stopped monitoring and capture stall recovery). The patch ledger tracks upstream submission.

It is its own Cargo workspace with its own `Cargo.lock`: Maolan needs ALSA and JACK headers, which
Codex Cloud does not have, so it stays out of the main workspace.

```sh
nix build .#xyn-engine-maolan -L                     # build, unit tests, real engine on ALSA null
nix build .#checks.x86_64-linux.engine-maolan-clippy .#checks.x86_64-linux.engine-maolan-fmt
nix build .#checks.x86_64-linux.daos-smoke -L        # VM: a tone end to end (needs KVM)
cd engine/maolan && nix develop ../.. -c cargo test  # iterate locally
```

## What it does

| Area | First slice |
|---|---|
| Tracks | `track.create` (audio and instrument), `track.remove`. Stereo tracks use the device's first two outputs. Instrument tracks play through Xyn Sampler configured with `instrument.set` or `instrument.setSample`. |
| Mixer | `track.set` gain, mute, pan, phase, swap, stereo separation, solo, arm and input monitor. The master track's gain and mute act on Maolan's hardware output. |
| Recording | `transport.record` records every armed track from the device's input; the stop hands each take to the session, which places it as a clip with undo (below) |
| Audio | `asset.register`, `audioClip.place`, `audioClip.move`, `audioClip.remove`, `audioClip.trim`, `audioClip.split`, for WAV sources |
| Transport | Play, stop (reports the stopped position), seek (ticks to samples through the tempo map), tempo, Song/Pattern switching, and loop regions. |
| Patterns | `clip.place` schedules notes on a supported instrument track. Pattern mode previews a selected pattern and instrument track. |
| Project | `restore_project` for open, new, undo, redo and snapshots; transactions are validated whole, then applied, and rolled back if the engine refuses part-way |
| Stored controls | Markers, scene names and order, meter edits and empty slots. |

Maolan returns `UNSUPPORTED` for unsupported instruments, buses, sends, custom routing,
plug-in inserts, automation, session slots with content, clip fades, MIDI recording, and live
`clip.move`, `clip.resize` and `clip.remove`. A track field the adapter does not know is refused too,
unless it is empty, so a new mixer control is mapped on purpose rather than silently dropped.

What instrument tracks need is installed already: `xyn.apps.engineService` ships Maolan's plug-in
host (`engine/maolan-plugin-host`, which `xynd` names in `MAOLAN_PLUGIN_HOST`) and Codex 1's Xyn
Sampler as `/run/current-system/sw/lib/clap/XynSampler.clap` (ID `org.xynos.sampler`, on `xynd`'s
`CLAP_PATH`). daos-smoke checks that the host's scan, which Maolan runs to find a CLAP by ID, loads
it.

Before a clip reaches the engine (placement, undo, redo, open), its source must be a mono or
stereo `.wav`, integer PCM (8 to 32 bits) or 32-bit float, at the device rate, whose bytes still
hash to the registered SHA-256 and whose header matches the registered rate and length
(`source.rs`). That is what Maolan 0.4.29 streams with exact seeks; its other decoder (FLAC, MP3,
Ogg, resampled WAV) starts at the top of the file whatever the clip's offset, and it accepts a file
it cannot decode and then plays silence. Only regular files are read (a FIFO at a source path is
refused, not waited on). Hashes are cached per file identity, so undo and redo cost one `stat`
per source.

Maolan's ALSA backend always opens a capture device, so unless `--input-device` names one,
`xynd-maolan` starts on ALSA's silent `null` PCM: no microphone is open (AGENTS.md: no implicit
capture). The first track that is armed or set to hear its input asks for the input: a fresh
engine takes over capturing from the output device's own capture side (PipeWire's default source
on XynOS), holding the project and still playing if it was. If that refuses to open (an HDMI
output, a machine without a microphone), the engine stays on the silent input, playback works,
and `transport.record` is refused with the reason. Once asked, the input stays open (or refused)
until `engine.restart`, so later arms do not restart the engine. `--input-device NAME` is opened
at start; `--input-device null` never opens a capture device. Maolan takes its clock from the
capture PCM, so the backend first asks the playback device for the requested rate and refuses to
start if it would play at another one.

### Stopped monitoring and stalled capture (DAW-03)

On Linux the ALSA worker pool continues rendering while any track monitors
input (`on`, or `auto` with arm). The playhead stays fixed, clips stay silent
and the record taps remain off. Stop flushes the recording and resumes this
monitoring if requested. Disabling the last monitor ends the stopped cycles.

Capture uses nonblocking ALSA reads. An incomplete period after a 200 ms
budget (20 ms poll steps) counts as an xrun and returns control to the
dispatcher. It can now drain Stop and flush existing samples, or retry capture.
No partial period or previous tap is appended. The playhead waits for input.
A zero-frame recording has no clip. A gap is not filled with invented audio.

If the separate one-second stall probe still fires during a recording Stop,
the adapter waits once more for the same request and retains late take replies.
A second live stall returns `RT_BUSY`. Retry Stop to collect the takes. Other
requests must not drain that reply queue. A crash or explicit engine restart
can still lose unflushed samples. The capture budget does not bound disk writes.

#### VM checks before merge

Use isolated synthetic sources first, with no microphone routed. Test a
stereo ALSA file source and a PipeWire source routed to the capture PCM.
Check signal at the source independently. For a synthetic PipeWire
`audiotestsrc`, set `node.driver = true` and `priority.driver = 20000` in the
isolated graph. Active links alone do not prove delivery.

1. At 48 kHz and 1024 frames, check silence, enable monitoring while stopped,
   measure nonzero sink RMS with a fixed playhead, then disable and check silence.
2. Record, Stop, verify one non-silent WAV and clip per armed track, play back,
   undo and reopen. Confirm monitoring still works after Stop.
3. Withhold frames from the start and mid-take. Check bounded Stop, no phantom
   clip, preservation of the known prefix without repetition, and a new recording
   after restoring the source. Repeat with an authorized interface before release.

### Recording

Every audio track's two inputs are connected to the device's first two inputs (a mono input feeds
both). Maolan keeps those inputs silent on the strip unless input monitoring is on, but an armed
track's record tap reads them. `transport.record` turns Maolan's record-enable on and plays (or,
while playing, punches in at the current cycle). The stop makes Maolan write each armed track's
take as a stereo 32-bit float WAV in its session directory, already moved back by the device's
input and output latency, and append it to the track's clip list. The adapter takes that clip out
again, moves the file to `takes/` under the project store root (never over another file), and hands
it to the session through `EngineControl::recording_finished`. The session checks the file with
`xyn-take`, builds its waveform, and commits `asset.register` and `audioClip.place` as one
transaction, so one undo removes the take; the file stays. Record-enable goes off at the stop, so
the next play only plays. A take Maolan fails to write is logged and lost, and so is one whose
stop the engine never answers (the reply says so). While recording, an edit or a project change
that would remove or disarm a recording track is refused (`BUSY`, stop first), and takes are
handed over under the canonical store path, as the session compares them with it.

## How it works

`state.rs` turns an edit, or a whole project snapshot, into the state the engine should hold.
`adapter.rs` sends the engine only the difference, one confirmed request at a time, and records
each as it is confirmed, so a refusal part-way rolls back exactly. `maolan.rs` is the only file
that names Maolan types; `backend.rs` is the seam between them, which the unit tests fill with an
in-memory engine (`fake.rs`) and check, after every step, that the engine holds what the model says.

Maolan's quirks the adapter handles (SPIKE.md findings): echoes are not proof, so track creation
and removal are confirmed by a track-list query (F3); mute and arm are toggles, so the adapter holds
their state; clips are removed by index, so it tracks each track's clip order; and Maolan awaits
every send to a client, so a pump task reads its channel all the time.

Outside a pending recording Stop, the adapter replaces an unresponsive engine (ADR 004,
crash boundary). Maolan answers Play, queries and Quit at once, but holds Stop and edits until the
audio cycle in flight ends, and if the output device stops taking audio (its PipeWire sink went
away, or the VM's sound card stalled) that cycle never ends. So a request still unanswered after
1 s is followed by a transport query: an answer means the engine is idle and its cycle is stuck
(`Stalled`, with the position). That, a timeout or a lost engine leaves the old engine's state
unknown, so the adapter quits it (Quit reaches a stuck cycle), starts a fresh engine and rebuilds
what the old one was last confirmed to hold: tracks, clips, levels, tempo, stopped where it was.
A stuck stop then succeeds; any other request fails with `RT_BUSY` saying a fresh engine took
over. Only if the rebuild fails too does the adapter refuse work until a project restore
(open, undo, redo) restarts the engine. The control socket's clients wait 3 s for an answer, so a
stuck request is noticed after 1 s, not after the 10 s general timeout.

Opening the device is patient: at login WirePlumber adds the sound card a moment after the user
services start, and until then the `pipewire` PCM refuses its parameters (`snd_pcm_hw_params`,
ENOENT). Start and restart retry a refused open on a fresh engine every half second for up to
20 s before reporting it.

## `xynd-maolan`

The control service with this engine, on `$XDG_RUNTIME_DIR/xyn/control.sock`, projects in
`~/XynOS/Projects`, Maolan's own files in `$XDG_STATE_HOME/xyn/maolan`:

```sh
xynd-maolan --device pipewire          # default; also --input-device (default: none until armed), --rate,
                                       # --period, --periods, --projects, --engine-dir
```

It is Codex 2's daemon (`xyn_daemon::run`, the same one `xynd` runs with no engine) given this
engine: many clients at once, the project journal, the last attached project recovered at start
and saved on SIGTERM, and systemd readiness. A bad flag exits 2, a second copy exits 3.

Clients can query `service.paths` for the resolved project root and the
`Samples` import directory, including with `--projects`. See the
[Control API](../../contracts/control-api.md#maolan-live-strip) for live strip
and playlist support, held fields, and the adapter's refusal messages.

On XynOS it runs as the user service `xynd` (`xyn.apps.engineService` in `modules/apps`, on by
default in the test guests): `systemctl --user status xynd`, logs with `journalctl --user -u xynd`.
The unit asks for the real-time limits musnix gives the `audio` group, so Maolan's audio thread
runs at `SCHED_FIFO` with its memory locked; `daos-smoke` checks both.

## Known gaps

- **Bundles.** `project.saveAs` writes a portable `.xyn` bundle with assets copied by hash.
  The adapter uses the engine's session directory for temporary `.wav` links to verified bundled
  sources. It removes links when the graph releases them and restores the same engine filenames
  on undo, so Maolan can reuse its cached streams. Live edits and history use the same
  project context and verify the source as needed.
- **Meters.** The Maolan client exposes output peaks. Full Xyn meter frames need pre- and post-fader
  sample peak, RMS, true peak and clip count. Upstream must expose these values or a control-thread
  audio view before the adapter can provide that stream.
- **Strip controls.** Pan matches offline export, with centre about 3.01 dB below the previous live
  level. FX off is held for future live inserts. Maolan applies width and swap after its inserts,
  whereas export applies the image stage before them.
- **Sources.** WAV only, at the device rate (48 kHz in XynOS). Maolan resamples, but the model's
  clip offsets are source samples while Maolan's are timeline samples, and its compressed decoder
  ignores a clip's offset on the first read (an upstream fix to offer, task C5).
- **A source changed in place** while the project is open is caught at the next placement, undo,
  redo or open, not mid-playback: Maolan reads the file as it plays. Content-addressed staging
  would close that.
- **Recording.** Maolan holds a take in memory until the stop, so a crash loses it (`xyn-take`'s
  streaming writer would not; it needs a Maolan patch). The stop waits for the write (up to two
  minutes), longer than a socket client's 3 s; the stop still completes. Loop recording and punch
  ranges are not mapped. MIDI takes need instrument tracks with MIDI inputs (prompt 45). Alignment
  is Maolan's own latency compensation; the F1 offset from the spike is still to be measured in
  the VM with a loopback.
- **A project that cannot be restored stops the service.** If the last attached project refers
  to a source that has gone (moved, deleted, replaced), recovery fails and the daemon exits 1, so
  systemd restarts it until it gives up. Until the daemon starts empty with a warning instead
  (Codex 2), move the file back or remove `~/XynOS/Projects/.xyn-daemon/active.json`.
- Maolan keeps its own undo history of every request, which grows beside Xyn's.
- **After a fresh engine takes over** mid-play, the session still thinks the transport plays
  until the next transport call: the session keeps the last state the engine acknowledged, and an
  edit cannot report a transport change. The error message says the engine is stopped.
- **Each refused open leaves one idle thread** in the process (seen with PipeWire: four retries,
  four threads), and a replaced engine one clip-streaming thread, inside Maolan or the PipeWire
  ALSA plug-in. Bounded by the retries, so not fixed here; an upstream issue to write.
- A stuck stop takes about 1.5 s when the device is back at once. If PipeWire is still settling
  (a few seconds after a sink goes, in local tests), the client's 3 s wait can run out first: that
  call reports a timeout, but the engine is not left refusing work.
