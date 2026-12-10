# Xyn instrument plug-ins

Build the Xyn Sampler CLAP module with `cargo build --release --locked -p xyn-plugin-wrap`.
On Linux, publish `target/release/libxyn_plugin_wrap.so` as `XynSampler.clap` to
a host's CLAP search path. The stable plug-in ID is `org.xynos.sampler`. It has one
MIDI input port, no audio input, and one stereo f32 output. Send MIDI 1.0 note
on/off and CC64 events. Events are applied before rendering their exact frame.
Simultaneous messages retain input order.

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
