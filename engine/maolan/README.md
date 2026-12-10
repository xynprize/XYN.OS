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

A timeout or a lost engine leaves the engine state unknown. The adapter then refuses edits and
transport until a project restore restarts the engine and rebuilds it (ADR 004, crash boundary).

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
