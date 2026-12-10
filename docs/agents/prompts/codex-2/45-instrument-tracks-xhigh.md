Moved (2026-12-02): the pattern playback thread (Claude, branch `claude/project-thread-0oavtk`) does this prompt. Codex 2: do not run it.

Effort: xhigh (block X, prompt 45)

# 45: instrument tracks in the live engine

Branch: `codex/c2-live-instruments`, from 44's branch. Step 3 of the pattern playback plan (`docs/agents/wiring-plan.md` links it; the plan's text is summarised here).

An instrument track (`kind: instrument`) is refused by the adapter today. Build it:

- A Maolan track with one MIDI input and two audio outputs. Load Codex 1's Xyn Sampler by CLAP ID `org.xynos.sampler` (`TrackLoadClapPlugin`), clear Maolan's default passthrough, wire the track's MIDI into the sampler (`TrackConnectPluginMidi`) and the sampler's stereo out to the track outputs (`TrackConnectPluginAudio`), and route the track to the master like audio tracks.
- The sampler's state comes from 41a's sampler definition: turn each zone into the sampler's JSON state (absolute path from the asset store, SHA-256, key and velocity ranges, trims, envelope), with the adapter's existing source checks (hash, rate, regular file). Load it with `TrackClapRestoreState`.
- Known Maolan behaviour (checked by Claude): `maolan-plugin-host` activates a CLAP before `load_state` and ignores `request_restart`. So a changed definition reloads the plug-in instance (remove, load, restore, rewire) instead of loading state into an active one.
- Plug-in loads and state restores are refused by Maolan while the track processes audio. Creating an instrument track or changing its sound during playback is refused with "stop playback first"; don't queue it.
- An instrument track with no definition exists and is silent, and the adapter says so in `engine.status` (not an error).
- Gain, mute, pan, phase, FX off and solo as on audio tracks (44).
- Undo, redo, restore and restart rebuild instrument tracks and their state.

The image already ships what you need (PR #105, commit 979b08e; merge `origin/main` or `origin/claude/project-thread-i968zg` first, as in 44): `xyn.apps.engineService` installs `maolan-plugin-host` 0.1.3 (the version maolan-engine 0.4.29 speaks to, plugin protocol 0.0.21) and the Xyn Sampler at `/run/current-system/sw/lib/clap/XynSampler.clap` (ID `org.xynos.sampler`). `xynd` gets `MAOLAN_PLUGIN_HOST` (the host's store path) and `CLAP_PATH` (`%h/.nix-profile/lib/clap`, `/etc/profiles/per-user/%u/lib/clap`, `/run/current-system/sw/lib/clap`); the unit's own PATH is minimal and doesn't hold the host, so use the variable. In a system scan the plug-in path comes back as `<file>::<id>`; resolve and compare by ID, not by file path. Don't edit `modules/` or `flake.nix`; the Nix side stays Claude's.

Your tests use the fake backend: record the request sequence and assert it (load, restore, wiring order; a reload on change; the refusal during playback). In your done entry, list what needs the VM.

Checks as in 44.

Then carry straight on to 46.
