# Maolan engine adapter (`xyn-engine-maolan`)

Drives `maolan-engine` 0.4.29 behind `xyn_control::EngineControl` ([ADR 004](../../docs/adr/004-audio-engine.md)),
so the session, and every client on the control socket, can make sound. Lifted from the D04 spike
(`spikes/maolan/src/maolan.rs`). Wiring plan task C2.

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
| Tracks | `track.create` (audio), `track.remove`; stereo tracks routed to the device's first two outputs |
| Mixer | `track.set` gain, mute, arm; the master track's gain and mute act on Maolan's hardware output |
| Audio | `asset.register`, `audioClip.place`, `audioClip.trim`, `audioClip.split`, for WAV sources (below) |
| Transport | play, stop (reports the stopped position), seek (ticks to samples through the tempo map), tempo |
| Project | `restore_project` for open, new, undo, redo and snapshots; transactions are validated whole, then applied, and rolled back if the engine refuses part-way |
| No sound to make | markers, scene names and order, tempo and meter edits, pattern contents, clearing loop, automation or slots |

Everything else is refused with `Unsupported` (the message names the Maolan adapter), before the
engine is touched: instrument tracks, buses, sends, custom routing, plug-in inserts, automation,
loop playback, pattern clips on the timeline, session slots with content, clip fades, recording,
and a project that contains any of these. A track field the adapter does not know is refused too,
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

Maolan's ALSA backend always opens a capture device. Recording is not wired, so `xynd-maolan`
captures from ALSA's silent `null` PCM unless `--input-device` names one: starting the service
never opens a microphone, and playback-only outputs work. Maolan takes its clock from the capture
PCM, so the backend first asks the playback device for the requested rate and refuses to start
if it would play at another one.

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

When the engine stops answering, the adapter replaces it rather than refusing work (ADR 004,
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
xynd-maolan --device pipewire          # default; also --input-device (default null), --rate,
                                       # --period, --periods, --projects, --engine-dir
```

It is Codex 2's daemon (`xyn_daemon::run`, the same one `xynd` runs with no engine) given this
engine: many clients at once, the project journal, the last attached project recovered at start
and saved on SIGTERM, and systemd readiness. A bad flag exits 2, a second copy exits 3.

On XynOS it runs as the user service `xynd` (`xyn.apps.engineService` in `modules/apps`, on by
default in the test guests): `systemctl --user status xynd`, logs with `journalctl --user -u xynd`.
The unit asks for the real-time limits musnix gives the `audio` group, so Maolan's audio thread
runs at `SCHED_FIFO` with its memory locked; `daos-smoke` checks both.

## Known gaps

- **Bundles.** `project.saveAs` writes a portable `.xyn` bundle with assets copied inside it. The
  engine interface does not carry the bundle's location, so opening a bundle with audio is refused.
  Plain projects (`project.save`, and older ones without scoped asset paths) open fine. Fix: the
  engine payload names its asset base (Codex 2, next block).
- **Sources.** WAV only, at the device rate (48 kHz in XynOS). Maolan resamples, but the model's
  clip offsets are source samples while Maolan's are timeline samples, and its compressed decoder
  ignores a clip's offset on the first read (an upstream fix to offer, task C5).
- **A source changed in place** while the project is open is caught at the next placement, undo,
  redo or open, not mid-playback: Maolan reads the file as it plays. Content-addressed staging
  would close that.
- **Recording** is refused until takes are imported into the project (Codex 1, prompt 45) and the
  capture offset (F1) is measured.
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
