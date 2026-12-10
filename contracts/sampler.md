# Sampler and monitor click contract

## Sampler

`Sampler::new(config, zones)` prepares a stereo sampler with a
preallocated voice pool. It takes shared mono or interleaved stereo
`Arc<[f32]>` PCM with a source rate per zone. A `SamplerZone` supplies
root key, inclusive MIDI key and velocity ranges, nonnegative linear
gain, stereo balance in [−1, 1], coarse semitones, fine cents,
half-open trim and optional loop ranges in source frames, reverse,
trigger mode, choke group and an AHDSR envelope. Defaults include
48 kHz output, 32 voices, cubic Hermite and a one-ms boundary ramp.
`new` rejects invalid options and zone geometry through `ConfigError`.
See `invalid_sampler_options_and_zone_geometry_fail_preparation` and
`velocity_zone_pan_gain_and_tuning_use_prepared_controls`.

| Operation | Behavior and evidence |
|---|---|
| `process(output, events)` | Overwrites stereo pairs. Events carry a block-relative offset and run before that frame, with same-frame events applied in input order. Malformed MIDI or unordered or out-of-block offsets return `ProcessError` before output or voice state changes. Tests: `block_partitions_up_to_8192_frames_are_bit_identical`, `malformed_events_leave_sampler_and_output_unchanged`. |
| Pitch, level and pan | Pitch advances by source/output rate times `2^((key − root + coarse + fine/100)/12)`. Velocity applies `(velocity/127)^2`. Channel balance is unity at center. Hermite is the default, with four Catmull–Rom taps, and linear uses two taps. Tests: `an_octave_up_reads_a440_as_880_hz_with_both_interpolators`, `interpolation_modes_use_the_expected_fractional_sample`, `velocity_zone_pan_gain_and_tuning_use_prepared_controls`. |
| Trim, reverse and slicing | Zones index the original shared PCM. At unity pitch, unattenuated frames retain their original sample values. Boundary fades apply to the output. `slices_to_zones` maps contiguous whole-source ranges to consecutive gated MIDI keys, defaulting to C1 (MIDI 24), with one shared allocation. Tests: `reverse_reads_the_trimmed_stereo_frames_bit_exact_at_unity`, `sliced_zones_tile_stereo_pcm_and_share_storage`. |
| Notes, envelopes and pedals | Gated note-off starts release, subject to per-channel sustain. Velocity-zero note-on is note-off. One-shots ignore note-off and pedal. Gated loops can continue through release. Linear AHDSR uses output frames, and early release ramps down without increasing the start ramp. Tests: `sustain_releases_gated_notes_on_their_channel_and_one_shots_ignore_note_off`, `ahdsr_uses_output_frames_and_release_starts_at_the_current_level`, `release_during_a_start_ramp_does_not_rise`, `gated_loop_continues_through_release_at_the_trim_boundary`. |
| Choke, voice reuse and declick | Matching layers can choke an earlier voice in the same group and channel. A full pool prefers the earliest release then the oldest start. Steals and chokes ramp from the previous audible slot contribution. The generated ±1 steal test bounds the per-sample step to 0.032 with a 64-frame ramp. Tests: `choke_fades_older_notes_without_choking_layers_on_the_same_note`, `steals_released_voices_before_held_and_then_the_oldest_held_voice`, `stealing_and_rapid_resteals_bound_the_sample_step`. |

Prepare and destroy the sampler off the callback. Processing uses
fixed voice state and shared samples without allocation, locks or
syscalls. The allocation test
`process_uses_no_allocator_during_events_and_voice_turnover` includes
note, sustain, choke and steal events. A voice costs O(1) per frame.
A note-on visits the zones and voice pool and can search the pool once
per matching layer. Other MIDI events cost at most one scan per pass.
See the `Sampler::process` doc comment for the full block complexity.

## Monitor click and count-in

`click::Metronome` accepts an ordered zero-based bar map of BPM and
beats per bar. Playback starts on a selected bar. Recording mode begins
N bars earlier, extending the initial tempo and meter for bars
before zero. Setup rejects invalid tempo, meter and timeline overflow.
It generates separate accented and unaccented stereo tones. Tests:
`clicks_land_on_exact_frames_across_tempo_and_meter_changes`,
`invalid_meter_tempo_and_overflow_fail_in_setup`.

`record_start_frame()` exposes the exact capture boundary from the
first monitor frame. `process` overwrites the caller's monitor buffer
and returns the block-relative boundary once. The host owns capture
and sends the click to monitoring. The default renderer excludes it
from bounces. Tests:
`record_starts_after_exact_count_in_including_bars_before_zero`,
`click_and_record_offset_are_bit_identical_across_block_partitions`,
`monitor_click_is_separate_from_bounce`.

Click processing uses preallocated tones and cursor state, with
O(frames + beats × log(tempo changes + 1)) time and O(1) extra space.
The allocation counter verifies the callback at beats and record start
in `process_performs_no_allocations_at_beats_or_record_start`.
