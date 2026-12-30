# Shell redraws

The linked shell checks the project every 250 ms on a worker. An unchanged
snapshot sends no Iced message. Even a message whose handler returns an
empty task can invalidate the view. A change wakes the UI to refresh from
the service, so a delayed snapshot cannot overwrite a local edit. Transport
and play mode count even without a new project revision.

The counter drives playback at a target of 60 Hz. The playlist caches its
grid, clips and headers separately from the playhead. Scrolling, resizing
and edits invalidate that cache. The browser and channel rack also reuse
geometry across playback frames.

While the mixer is open it subscribes to meter events. Both bars show the
maximum linear sample peak across the track's channels, clamped at full
scale. A full-scale peak falls to zero in half a second without further
input. Silence does not wake the window. An engine without a meter source
leaves the wells empty. The demo animation remains opt-in.

## Repeating the idle check

1. In the pinned development shell build the release binaries with
   `cargo build --locked --release -p xyn-daemon` and
   `cargo build --locked --release --manifest-path shell/Cargo.toml -p xyn-shell`.
2. Use a fresh private runtime, config and projects directory for each run.
   Start `xynd --projects "$projects"` and run the linked shell on a
   1920 × 1080 Xvfb display with the default window layout. Leave
   `XYN_SHELL_ANIMATE` and `XYN_SHELL_UNCACHED` unset.
3. Count calls to the counter's draw branch, once per draw. Redraw events
   alone overcount because Iced can process an event again after an update.
   Sample the shell's user and system ticks in `/proc/PID/stat` and divide
   the delta by `CLK_TCK` and elapsed seconds for the fraction of one CPU.
4. Measure first idle, then after external `transport.play`, then after
   `transport.stop`. Allow two seconds to settle before each eight-second
   sample. Compare builds on the same machine and display. To compare
   targets temporarily change `FRAME` from 16,667 to 33,333 microseconds.
   The silent daemon exercises GUI playback without testing audio hardware.
