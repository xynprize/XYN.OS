# XynOS patches on maolan-engine 0.4.29

This directory is `maolan-engine` 0.4.29 exactly as published on crates.io (git `ccf60d7`), plus
the patches below. `engine/maolan/Cargo.toml` points `[patch.crates-io]` here (ADR 004: a patched
build vendors the pinned crate inside the repository). The table links each patch to its source
and tracks upstream submission. When a Maolan release
contains every patch, delete this directory and the `[patch]` entry and move the pin.

| Patch | Files | Why | Upstream |
|---|---|---|---|
| J: stereo width and channel swap | `message.rs`, `track/mod.rs`, `track/process.rs`, `engine/topology.rs`, `engine/runtime.rs`, `engine/history.rs` | The XynOS mixer strip's swap L/R and stereo separation play live (`Action::TrackSwapChannels`, `Action::TrackStereoWidth`) | `upstream/maolan/pr-j-stereo-width-swap.md`, not posted |
| K: keep muted recording taps current | `track/process.rs`, `track/mod.rs` | Solo gates playback while armed tracks capture raw input in existing buffers | Regression and patch in XynOS PR #138, pending upstream submission |
| L: stopped monitoring and capture stalls | `engine/{bounce,fields,hardware,mod,runtime,transport}.rs`, `hw/{alsa,traits}.rs`, `workers/hw_worker.rs`, `message.rs` | Keep the ALSA pool rendering live inputs with a stationary playhead. Return incomplete periods to the dispatcher for Stop without appending stale audio. | XynOS DAW-03 regression tests, pending upstream submission |

Check after any change. The repository's root workspace sits above this directory, so run
Maolan's own tests on a copy (Linux):

```sh
cp -r engine/maolan/vendor/maolan-engine /tmp/maolan-engine && cd /tmp/maolan-engine
nix develop ~/XYN.OS -c cargo test --locked --features audio,midi,plugins
```

`engine/maolan/Cargo.toml` excludes this directory from its workspace, so the adapter's clippy
check does not lint Maolan's code.
