# Xyn instrument plug-ins

Build both instruments into one CLAP bundle with
`cargo build --release --locked -p xyn-plugin-wrap`. On Linux, copy
`target/release/libxyn_plugin_wrap.so` into the host's CLAP search path as
a single `Xyn.clap` file. The host selects an instrument by its stable ID.

## Xyn Sampler

`org.xynos.sampler` has one MIDI input port, no audio input, and one
stereo f32 output. Send MIDI 1.0 note on/off and CC64 events. Events apply
before rendering their exact frame in input order.

The state extension accepts UTF-8 JSON. An empty zone list is a silent
instrument. Pass each asset's absolute path and SHA-256 of the encoded file.

```json
{
  "version": 1,
  "zones": [
    {
      "asset": "/path/to/asset.wav",
      "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
      "root_key": 60,
      "keys": [36, 84],
      "velocities": [1, 127],
      "trim": [0, 24000],
      "gated": true
    }
  ]
}
```

The example hash is a placeholder. Persist the references alongside the project
assets. This state format does not embed PCM. Optional zone fields are `gain`
(linear), `pan`, `coarse_semitones`, `fine_cents`, `reverse`, `loop_points`
(half-open source frames, gated), `choke_group`, and `envelope` with
`attack_ms`, `hold_ms`, `decay_ms`, `sustain` and `release_ms`. Unspecified
values use the sampler defaults. Each instance prepares a 32-voice Hermite
sampler with a 1 ms declick at the host sample rate.

State load validates and decodes files on the main thread. Failed loads leave
the previous state in place. A successful load while active requests a CLAP
restart. The new zones become audible when the host deactivates and reactivates.
The callback neither opens files nor allocates. It uses the activation-sized
scratch buffer and the sampler's existing voice pool.

`cargo test --locked -p xyn-plugin-wrap` compares a generated note against
`xyn-render` at a per-sample tolerance of 1e-6, reloads into a fresh instance
and measures allocations across the linked CLAP processing callback.

## Xyn Click

`org.xynos.click` follows CLAP transport position, meter and tempo. It
puts an accented tone on each downbeat. Count-in bars defaults to 1 and
can be automated from 0–8. The host supplies pre-roll and record timing.
Assign the stereo output to the monitor path. Offline mode is silent.

[Host integration and state contract](../../contracts/plugin-wrap.md).

## Callback benchmark

```sh
cargo bench --locked -p xyn-plugin-wrap --features bench-support --bench callbacks
```

The `cloud-only/clap-stereo-48000` group uses an in-process CLAP host
with 64-, 128- and 1024-frame blocks. It measures prepared audio callbacks
including a sampler note-on or click downbeat. Asset generation, plug-in
loading and activation are outside the timed loop. Use `-- --test` for a
local functional smoke run. Cloud timings do not establish native latency.
