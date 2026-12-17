# Linux VST3: call ModuleEntry, give editors an IRunLoop, and pump it

## Problem

On Linux, 0.1.3 can't host DPF-based VST3 plug-ins (tested with Dragonfly Room Reverb):

1. It never calls `ModuleEntry(handle)`, which the VST3 SDK requires on Linux before `GetPluginFactory`
   ("Module entry points"). DPF plug-ins segfault in the factory without it.
2. `HostPlugFrame` doesn't expose `Linux::IRunLoop`, which Linux editors query from the plug frame. DPF asserts and has
   no event loop.
3. The editor's container window isn't synced to the X server before its ID is handed over. The plug-in uses its own
   X connection, so its first request on the window fails with `BadWindow` and Xlib kills the host.
4. The run-loop pump (`gui_on_main_thread`) exists but nothing calls it, so editors never paint and the window stays
   black.

## Change

- `PluginFactory::new` calls `ModuleEntry` with the module's `dlopen` handle when the module exports it.
  `RTLD_NOLOAD` returns the handle `libloading` already holds. `Drop` calls `ModuleExit`.
- `HostPlugFrame` implements `Linux::IRunLoop` on Linux by delegating to the host's existing process-wide run loop
  (`run_loop_register_event_handler` and friends).
- `create_vst3_gui` calls `XSync` before the window ID goes to the plug-in.
- `run_vst3` calls `processor.gui_on_main_thread()` on each pass of its loop while an editor is open.
- Host requests that fail are logged to stderr instead of only setting the status word.

## Tests

- With the change, Dragonfly Room Reverb loads, a parameter write by ID moves its 1 kHz output level by -9.7 dB
  (baseline and result each rendered twice, agreeing within 0.2 dB), and the editor embeds and paints under Xvfb.
  Stock 0.1.3 segfaults on the same plug-in.
- `cargo test`: 31 passed. `cargo fmt` and `cargo clippy --all-targets` are clean.

## Notes for review

- The pump runs on the same thread that answers audio blocks, so a slow editor redraw can delay audio. An editor
  thread of its own would be better. This change only gets editors working.
- The extra reference that `RTLD_NOLOAD` takes is held until the process exits, so the module is never unloaded. I
  can release it right after `ModuleEntry` if you prefer: `libloading`'s own handle keeps it valid until `Drop`.

---
Prepared with the help of an AI coding assistant (Claude Code). The plug-in results above were run, not inferred.
