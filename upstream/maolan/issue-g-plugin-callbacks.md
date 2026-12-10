# CLAP main-thread and restart requests, and VST3 restartComponent, are ignored

## What happens (plugin-host 0.1.3)

In `src/clap.rs`, which `lib.rs` builds:

- `host_request_callback` is empty, and nothing in the crate calls a plug-in's `on_main_thread`. A CLAP plug-in that
  defers work to the main thread through `request_callback` never gets it done.
- `host_request_restart` is empty, so a plug-in that needs deactivating and reactivating (after a latency or port
  change, for example) never is. Latency is re-read after every block, but the CLAP spec only applies a latency change
  after a restart.
- `host_request_process` and `host_latency_changed` are also empty.

In `src/vst3/interfaces.rs`, `restartComponent` returns `kResultOk` and does nothing, so `kLatencyChanged`,
`kParamValuesChanged`, `kIoChanged` and the other restart flags are acknowledged but never acted on. A plug-in
that changes its own parameters, for example by loading a preset, can't get the host to re-read them.

`src/clap_engine.rs` has versions of these callbacks that set flags (`callback_flags.lock().restart = true`), but it
isn't listed in `lib.rs`, so it isn't built, and nothing reads those flags.

## Suggestion

- Set flags in the callbacks and handle them on the host's main loop: call `on_main_thread` after
  `request_callback`, and deactivate and reactivate after `request_restart` or `latency.changed`.
- Handle the VST3 restart flags the same way: re-read latency and parameters, and reconfigure the buses on
  `kIoChanged`.
- Remove `clap_engine.rs`, or build it if it's meant to replace these callbacks.

Found by reading the 0.1.3 code; not tested with a plug-in that relies on these callbacks.

---
Prepared with the help of an AI coding assistant (Claude Code).
