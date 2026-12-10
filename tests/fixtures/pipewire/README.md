# PipeWire graph fixtures

## Recorded in the VM

`monitor-daos-smoke.json-stream`, `top-daos-smoke.txt` and `profiler-daos-smoke.json-stream` are unedited output
of `pw-dump --monitor --no-colors`, `pw-top -b -n 4` and `pw-profiler -J`. The `daos-smoke` NixOS VM test
(`tests/nixos/daos-smoke.nix`) recorded them on 1 Dec 2026 in CI run 46577336509, with PipeWire 1.6.11 under QEMU.
The graph holds the test's null sink `xyn-test-sink`, `xynd` playing a tone through Maolan's ALSA backend
(`alsa_playback.xynd-maolan`), and the test's `pw-record` captures. The monitor stream covers the whole test, so
captures and the service restart come and go in it; `pw-top` and `pw-profiler` cover about 5 seconds of the tone.
The only identifying values are the VM's own: user `developer`, host `machine`, process ids and Nix store paths.
They are dedicated to the public domain under CC0-1.0, like the other fixtures. `crates/xyn-trace/tests/recorded.rs`
checks them against the stats parsers. `crates/xyn-trace/tests/live.rs` checks live monitor replay and stable
routes in whole and seven-byte chunks. The input source tests use the final playback-only graph to verify
that a sink's monitor ports stay out of the recording input list.

To record new ones, run the test and decode the base64 block between `BEGIN pipewire-recordings.tgz.b64` and
`END pipewire-recordings.tgz.b64` in its log (`base64 -d | tar xz`), or take `evidence.tgz` from the
`daos-smoke-evidence` CI artifact.

## Handwritten

These hand-written `pw-dump`-shaped excerpts use synthetic devices, streams and ports. Each fixture is dedicated to the public domain under CC0-1.0.

The JSON links point to the crate's test assets so the Cargo tests can also run
inside the Nix Rust build, which stages the Cargo workspace without this directory.

The handwritten `top-batch.txt` and `profiler.json-stream` fixtures use
CC0-1.0 and follow the PipeWire batch and profiler JSON layouts.

The profiler name, activation, and partial-clock regressions use
handwritten CC0-1.0 samples.

`monitor-synthetic.json-stream` wraps the engine dump in monitor batches
and adds a metadata update and a link removal and restoration. It is
synthetic replay evidence. VM recording remains pending.
