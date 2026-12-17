# D04 engine spike: Maolan

Spike of [maolan-engine](https://crates.io/crates/maolan-engine) `=0.4.29` (BSD-2-Clause) as the XYN OS audio engine,
against the hard gates in `docs/02-architecture.md` ("Engine selection"). Everything here ran on a cloud host or in a
NixOS test VM under QEMU TCG (no KVM). **No figure in this document is a native latency or performance result.** VM
results are functional evidence only. Audio is generated test signals from the repo's `fixtures` package; no recorded or third-party audio.

## Verdict

**No-go for Maolan 0.4.29 as shipped. Go to keep Maolan as the lead candidate**, on a pinned fork carrying the three
patches in `patches/` while they go upstream, with three items still to prove before ADR 004 can accept it: MIDI (input records in the VM;
playback/render and a real controller are untested), capture alignment on native hardware, and a correct editor acknowledgement from the engine.

Stock 0.4.29 fails two hard gates on its own (deterministic render, native VST3 editor). Both failures are small,
local bugs with working patches here, not design problems, and everything else the gates ask for works or has a
bounded fix.

## Gates

| Gate | Stock 0.4.29 | With patches | Evidence |
| --- | --- | --- | --- |
| Reproducible pinned Linux build | Pass | Pass | `nix build .#maolan-spike` builds offline from the crates.io checksum pin (`Cargo.lock`). Upstream has no git tags. |
| Audio playback | Pass (VM) | Pass (VM) | `vm-run2.jsonl`: tone played to snd-aloop and PipeWire and captured back at exact level. |
| Render (bounce) | **Fail** | Pass | `host-null-stock.jsonl`: under load, stock bounces come out partly or fully silent. `host-null-patched-engine.jsonl`: 24/24 checks pass over 3 runs under the same load (F4, patch A). |
| MIDI input (record) | Pass (VM) | Not run | `vm-midi.jsonl`: notes from a kernel virtual MIDI port (snd-virmidi) record into an armed MIDI track; the take holds the 8 sent pitches, in order, as note-ons and note-offs. A real controller is not tested yet ([HARDWARE-TEST.md](HARDWARE-TEST.md)). |
| MIDI playback/render | Not tested | Not tested | Out of time in this spike. |
| Native VST3 editor and parameter change | **Fail** | Pass, with caveats | Stock plugin host segfaults on Dragonfly Reverb (F6). With patch C: plugin loads, an accepted parameter write moves the 1 kHz level by -9.7 dB (baseline and result each rendered twice and agreeing within 0.2 dB), editor renders (`vst3-editor-dragonfly-room.png`, `host-vst3-patched-host.jsonl`). Caveats F7, F8, F9. |
| State roundtrip | Pass | Pass | Xyn's project model owns state and replays it into a fresh engine (ADR 008). Fails only when the stock render itself drops out (F4). |
| Input capture | Partial | Partial | Level exact, no dropouts at period 1024; the take is placed half a period early and loses 1.5 periods of tone (F1). VM only. |
| Restart/reconnect | Pass (restart) | Pass (restart) | `state.restart_roundtrip`: `project.json` read back from disk decodes to the saved model; a new engine restored from it has the same track IDs and revision and renders within 1e-6 of source x saved gain. Device hot-unplug/reconnect not tested. |
| Licence path | Pass | Pass | 162 crates, all permissive (MIT, Apache-2.0, BSD-2/3, ISC, Zlib, Unlicense, 0BSD, Unicode-3.0). All maolan crates BSD-2-Clause. Compatible with an AGPL XYN OS. |

## Findings

- **F1 Capture alignment (VM).** With an impulse played and recorded through a loopback, the recorded peak lands
  `-period/2` frames from where it was played: -512 frames (-10.7 ms) at period 1024, -128 frames (-2.7 ms) at period
  256, identically on snd-aloop and through PipeWire. Takes also miss 1.5 periods of tone (1536 / 384 frames). The
  engine's MTDM round-trip measurement never resolved in any VM configuration, so compensation runs on nominal values.
  Under TCG this may be the VM; it must be re-measured on native hardware before the capture gate can pass.
- **F2 JACK backend can't create tracks.** `add_track` only checks `hw_driver_info`, which the JACK backend never sets.
  Patch B (3 lines) uses the current cycle size and rate instead; track creation then works on `jackd -d dummy`.
  Audio over JACK and `iodelay` (same check, unpatched) are untested. Through PipeWire's JACK shim it still fails.
- **F3 Echoes aren't confirmation.** The engine echoes requests back whether or not they took effect, with no request
  IDs. The adapter confirms each mutation with a follow-up query. Tracks are keyed by name, so the adapter maps Xyn
  UUIDs to engine names.
- **F4 Offline bounce reads the real-time streaming rings.** Those rings silence-fill on underrun, so bounce output
  depends on disk and CPU timing: on an idle host about 1 in 3 first bounces had gaps of 0.5 to 4.8 s, every repeat
  bounce in a session lost at least 256 frames, and under load whole bounces were silent. Patch A (about 70 changed lines)
  makes offline bounce use random-access clip reads. The version offered upstream (1 Dec 2026, `upstream/maolan/`)
  clears the flag when the render ends and limits it to engine-rate WAV clips, the case measured here: for compressed
  or foreign-rate clips Maolan's random-access read decodes from the file start on every block and skips resampling
  (upstream issue H).
- **F5 Offline bounce touches live track state.** The bounce locks the live tracks and changes their transport position,
  playback state and level. Bouncing while playing is untested and probably unsafe.
- **F6 Plugin host 0.1.3 can't load common Linux VST3s or find them on NixOS.**
  1. It never calls `ModuleEntry()`, which Linux VST3 modules require before `GetPluginFactory`; DPF plugins (Dragonfly)
     segfault in the factory.
  2. The plugin frame doesn't expose `IRunLoop`, which Linux editors query from it; DPF asserts and has no event loop.
  3. The editor's container window isn't synced to the X server before its ID goes to the plugin's own X connection,
     so the plugin's first call fails with `BadWindow` and Xlib kills the host.
  4. The run-loop pump exists but nothing calls it, so editors never paint (black window).
  5. The scanner skips symlinked bundles, so on NixOS it finds nothing. The spike worked around it with a copied
     bundle. (It does read `VST3_PATH` besides the FHS paths.)
  Patch C fixes 1 to 4 and logs host request errors instead of dropping them. 5 needs symlink following (not done;
  upstream issue I).
- **F7 No VST3 parameter list.** `Vst3Processor::new` starts with an empty parameter list and never fills it, so
  `TrackGetVst3Parameters` returns nothing. Setting by raw ID works (ID 2 moved the level -9.7 dB on Dragonfly Room),
  but there are no names, ranges or defaults for an API or UI.
- **F8 Editor and audio share one host thread.** The plugin host answers audio blocks and runs the editor's event loop
  on the same thread. A slow editor redraw can delay audio. Needs a separate UI thread or deadline evidence.
- **F9 Editor show is reported as failed while it worked.** `TrackShowVst3Gui` returns "VST3 GUI show failed in host"
  although the host logs no error and the editor is embedded and sized by the plugin. Likely cause: requests and audio
  blocks share one host-to-engine pipe, so the request waiter can consume a block's wake-up. Not confirmed.

## API fit (Control API)

`src/port.rs` defines an `EngineBackend` port; `src/dispatch.rs` implements the Control API envelope over any backend
(revision checks, contract error codes, a bounded O(1) idempotency cache, Xyn-owned project state); `src/maolan.rs`
is the only Maolan-specific code. `api.envelope_semantics` passes against the real engine. Gaps for a production
adapter: confirm-by-query (F3), arm is a toggle (adapter must hold arm state), no VST3 parameter metadata (F7), and
offline bounce mutating live state (F5). Plugin load, routing and editor calls are engine-direct in this spike; they
are not on the Control API yet.

## Effort to close (estimates, not measured)

| Item | Estimate |
| --- | --- |
| Upstream patches A, B, C and clear the bounce flag | 2 to 3 days including review |
| VST3 parameter enumeration (F7) | 2 to 3 days |
| Request/response channel separate from audio wake-ups (F9) | 1 to 2 days |
| NixOS plugin search paths and symlinks (F6.5) | half a day |
| Editor on its own thread (F8) | 3 to 5 days |
| MIDI gate | 2 days to test; unknown to fix |
| Native capture alignment (F1) | 1 day to measure on hardware; fix unknown |

## Reproduce

All commands from the repo root unless noted. Nothing here touches the host system or another machine.

```sh
# Build the harness (stock engine, offline, pinned) and the generated test fixtures
nix build .#maolan-spike
nix build .#fixtures -o fixtures-out

# Host scenarios on the ALSA null device: render, restart, API envelope
result/bin/xyn-maolan-spike all --out /tmp/ev --fixture fixtures-out/sine-1k-18dbfs-5s.wav

# VM: playback, capture, impulse alignment, MTDM, PipeWire, JACK probe (no KVM here, so allow TCG)
nix build .#maolan-spike-vm --option extra-system-features kvm -L

# VM: MIDI record from a kernel virtual MIDI port (snd-virmidi) standing in for a controller
nix build .#maolan-midi-vm --option extra-system-features kvm -L
```

Real interface and controller (Scarlett Solo, Arturia MiniLab) in the VirtualBox guest: see
[HARDWARE-TEST.md](HARDWARE-TEST.md).

VST3 (host, virtual display, software GL). Needs a plugin host built from `maolan-plugin-host` 0.1.3 with patch C, and
a real (non-symlinked) copy of the bundle in a directory the scanner searches:

```sh
mkdir -p /tmp/home/.vst3 && cp -rL "$(nix build --inputs-from . nixpkgs#dragonfly-reverb --print-out-paths --no-link)"/lib/vst3/DragonflyRoomReverb.vst3 /tmp/home/.vst3/
MESA=$(nix build --inputs-from . nixpkgs#mesa --print-out-paths --no-link)
nix shell --inputs-from . nixpkgs#xvfb-run nixpkgs#xwininfo nixpkgs#imagemagick -c env \
  LD_LIBRARY_PATH=$MESA/lib LIBGL_DRIVERS_PATH=$MESA/lib/dri __GLX_VENDOR_LIBRARY_NAME=mesa \
  HOME=/tmp/home MAOLAN_PLUGIN_HOST=/path/to/patched/maolan-plugin-host \
  xvfb-run -a -s "-screen 0 1280x800x24 +extension GLX" \
  result/bin/xyn-maolan-spike vst3 --out /tmp/ev-vst3 --fixture fixtures-out/sine-1k-18dbfs-5s.wav \
  --plugin /tmp/home/.vst3/DragonflyRoomReverb.vst3
```

Applying the patches: copy `maolan-engine-0.4.29` (and `maolan-plugin-host-0.1.3`) from the cargo registry, apply the
matching files in `patches/` with `patch -p1`, then build with
`cargo build --release --config 'patch.crates-io.maolan-engine.path="/path/to/patched/engine"'`. Never commit a
`[patch]` that points outside the repo. The `--config` build rewrites `Cargo.lock`; restore it afterwards.

## Evidence

`evidence/` holds the JSON lines each run wrote (one record per check: expected, actual, verdict) and the editor
screenshot:

- `host-null-stock.jsonl`: stock engine, ALSA null device, host under load from a concurrent VM build.
- `host-null-patched-engine.jsonl`: same, engine with patches A and B.
- `host-null-patched-engine-idle.jsonl`: patches A and B, idle host, 3 runs after the review fixes (restart now restores from the saved file): 24/24 pass. The stock engine on the same idle host still fails the repeat and later bounces (F4).
- `host-vst3-patched-host.jsonl`, `vst3-editor-dragonfly-room.png`: VST3 load, parameter, editor (patch C host). Rerun after the review fixes; the editor check needs `xwininfo` on PATH, and is recorded as blocked without it.
- `vm-run2.jsonl`, `vm-run3.jsonl`: NixOS VM (TCG), snd-aloop at periods 1024 and 256, PipeWire, JACK probe. Run 3
  shared the host with a parallel engine build, so its stock renders and period-256 capture (9 xruns) show load
  effects; the -period/2 alignment and the MTDM timeouts were identical in both runs.
- `vm-midi.jsonl`: NixOS VM (TCG), `midi-record` at period 1024 from snd-virmidi (`.#maolan-midi-vm`).

## Rules kept

The harness never runs in an audio callback; it drives the engine's message API and analyses WAV files afterwards
(single-pass O(n) analysis, no FFT dependency). The spike is its own Cargo workspace so the engine's dependency tree
stays out of the main `Cargo.lock`. `unsafe_code` is forbidden in the spike crate.

## Rollback

Delete `spikes/maolan/` and `tests/nixos/maolan-spike.nix`, and remove the `maolan-spike` and `maolan-spike-vm`
entries from `packages` in `flake.nix`. Nothing else in the repo depends on them.
