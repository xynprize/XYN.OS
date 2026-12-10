# Track stereo width and channel swap

This adds two per-track controls for two-output tracks, next to level, balance and phase:

- `Action::TrackStereoWidth(track, width)` scales the side signal `(L - R) / 2` by `width`. 1 leaves the image as it is, 0 folds the track to mono, 2 doubles the side. Values are clamped to [0, 2]; non-finite values are ignored.
- `Action::TrackSwapChannels(track, swapped)` swaps left and right.

Both run in the track's output stage, swap first and then width, before level, balance and phase, so balance acts on the image the listener hears. They are setters rather than toggles, so a client restoring a session sends the value it wants without tracking the engine's current state. Tracks with any other output count ignore them, and `hw:out` ignores them, as it ignores `TrackTogglePhase`.

When neither control is active, the output loop is unchanged: it writes each channel with its gain as before. When either is active, the loop writes the unscaled sum, and a second pass applies the image, then the per-channel gain, and only then updates `last_audio_outputs`, the peak meters and the `finished` flags (moved into a small `finish_audio_output` helper so both paths share it). Both are atomics on the track, like `balance` and `phase_inverted`, so the dispatcher never blocks the audio thread.

They are undoable (`undo_should_record`, inverse actions with the previous value), classified in `is_undoable_command`, replayed by the track-recreation actions next to level and balance, and handled with the other track topology actions in the runtime.

Not included: OSC addresses, MIDI-learn targets, automation lanes and GUI session persistence. Happy to add any of them if you want them in the same PR.

Tests: `swap_and_stereo_width_shape_the_image_before_level_balance_and_phase` (in `track/mod.rs`) runs a two-input, two-output track with input monitoring and checks swap, widths 0, 0.5, 1 and 2, swap with phase, and balance after swap, against the expected matrix. `stereo_width_is_clamped_and_ignores_non_finite_values` checks the setter. The history classification test lists both new actions.

Checks on Linux, debug: `cargo fmt --check` clean, `cargo test --features audio,midi,plugins` passes, `cargo clippy --all-targets` has no warnings from this change.

Prepared with the help of an AI coding assistant; I reviewed and tested it.
