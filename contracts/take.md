# Recording take contract

`xyn-take` is the DAW-03 recording writer. The host provides interleaved
PCM and owns device selection, capture authorization and clip registration.
Use `TakeWriter::start(directory, name, options)` on a control thread to
obtain one `TakeInput` producer and one writer handle.

| Input or result | Behavior and evidence |
|---|---|
| `TakeOptions` | Defaults are 48 kHz, stereo Float32, start position zero, 16,384 SPSC entries and a two-second checkpoint interval. Choose 1–8 channels, a positive rate whose WAV byte rate fits in `u32`, 1–1,048,576 entries and a positive checkpoint interval. The name is a single lowercase-extension `.wav` filename in an existing directory. Invalid geometry or names fail before staging. Tests: `invalid_take_inputs_fail_without_staging_or_advancing`. |
| `TakeInput::push(&[f32])` | Accepts a complete channel-aligned block or drops it when the ring cannot fit it. `InvalidInput` leaves the timeline unchanged and `Closed` means admission ended. A drop advances the original timeline, with missing frames tracked separately from the compact WAV. Tests: `a_backed_up_ring_drops_whole_blocks`, `invalid_take_inputs_fail_without_staging_or_advancing`, `drop_and_device_events_keep_their_timeline_positions`. |
| `xrun`, `rate_change`, `disconnect` | Xrun can advance the timeline by lost frames. Rate change records the new rate as event metadata and retains the original WAV rate. The caller supplies original-rate audio afterward or starts a new take. Xrun and rate-change entries share ring capacity, so `Full` lets the caller retry in order. Disconnect ends admission and drains the queue. Tests: `drop_and_device_events_keep_their_timeline_positions`, `a_backed_up_ring_drops_whole_blocks`. |
| Formats and metadata | Float32 preserves sample bits. PCM24 rounds to nearest with ties away from zero and clamps to the signed 24-bit range. Output upgrades from RIFF to RF64 when the sizes require it. A WAV `xYst` chunk stores the original start frame. An `xYdi` JSON chunk stores schema version 1, start position, salvage status and the ordered discontinuities with original position, missing-frame count and reason. Tests: `a_committed_take_is_recovered_bit_exact_after_abandonment_and_a_torn_frame`, `publishes_pcm24_with_odd_data_padding_and_preserves_unknown_stage`, `drop_and_device_events_keep_their_timeline_positions`, `sparse_take_crossing_four_gib_uses_rf64_extents`. |
| `TakeWriter::finish()`, `TakeRecord` | Finish closes admission, drains, syncs and publishes under the takes-directory lock without replacement. The result includes path, SHA-256 of the entire WAV, captured frames, rate, channels, format, start position, discontinuities, salvage flag and optional waveform result. A name collision returns `AlreadyExists` and keeps both the existing file and staged take available. Tests: `drop_and_device_events_keep_their_timeline_positions`, `publish_never_overwrites_and_recovery_ignores_partial_metadata_after_seal`. |
| `start_with_waveform` | Returns a live reader and attaches the normal hash-keyed cache at finish. The worker builds peaks from the written PCM, including PCM24 quantization. A cache error is returned in `TakeRecord::waveform`, with the published WAV still available. Tests: `take_waveform_matches_a_fresh_decode_in_both_recording_formats`, `a_waveform_cache_failure_keeps_the_published_take`. |

## Callback and durability

Only the single-producer input methods belong on the audio thread.
They use preallocated SPSC storage and atomics without locks or
syscalls. A successful push costs O(frames × channels), an overflow
costs O(1), and metadata entries cost O(1). Start, finish, salvage and
handle destruction belong off the audio thread. The allocation counter
covers accepted and dropped pushes and disconnect in
`rt_push_has_no_allocations_or_deallocations`.

The writer flushes audio and the journal, backpatches lengths, and
calls `sync_data` at the configured elapsed or drained-audio interval.
On storage that honors those syncs, a completed checkpoint preserves
its whole PCM frames and recorded discontinuities. Audio still in the
queue or in transit can be lost. Blocked or failing I/O can extend the
time since the last successful checkpoint. The test
`a_committed_take_is_recovered_bit_exact_after_abandonment_and_a_torn_frame`
exercises an observed checkpoint and abandonment, with byte-exact
recovery of committed float samples. Power-loss behavior depends on
the underlying filesystem and device.

`salvage(directory)` yields a `SalvageReport` with recovered records
and per-stage path/error entries. It skips locked live stages, retains
whole written PCM frames, drops any torn final frame and honors the
durable seal that bounds PCM before appended metadata. Recovered WAVs
publish under distinct names with `salvaged: true`. Unrecognized stages
are preserved. See
`a_committed_take_is_recovered_bit_exact_after_abandonment_and_a_torn_frame`,
`publish_never_overwrites_and_recovery_ignores_partial_metadata_after_seal`
and `publishes_pcm24_with_odd_data_padding_and_preserves_unknown_stage`.

The disk worker scans samples and events and hashes the final encoded
bytes. Salvage scans directory entries, the journal and recovered file
bytes. These operations and device, OS and power-loss validation are
outside the callback tests.

## Engine-produced takes

Call `xyn_take::import_take(path, &expected)` on the control side after the
engine closes the file. The armed operation supplies the expected encoding
(PCM16, PCM24, PCM32 or Float32 in RIFF WAVE), sample rate, channel count and
exact frames. Import checks RIFF and data extents, frame alignment and PCM
geometry, then builds or opens the existing hash-keyed waveform cache using
the same file descriptor. Source files must be regular, within the project
root, and at most 1 GiB. Relative path components may not traverse symlinks.
The source remains in place. Call `TakeImport::commands(is_registered)` with
the asset registry from the project revision used for the transaction. For
a new hash it returns `asset.register` and `audioClip.place`; for an existing
hash it returns only `audioClip.place`. Submit the returned commands in a
single `project.transaction` with that expected revision and an existing track. The timeline's pattern
`clip.place` route cannot place a WAV asset.

`capture_offset_frames` is a signed correction in the asset's frame units.
Absent means zero. A positive correction shifts placement later. Corrections
that underflow or overflow the sample range fail. The Maolan VM spike F1
observed capture peaks half a period early (128 frames at period 256 and 512
at period 1024). These measurements are not defaults. The live adapter must
measure and provide its own correction.

Call `xyn_take::external::salvage(dir)` at startup with no active writer.
It scans ordinary `.wav` files and writes a synced, no-clobber
`*.recovered.wav` copy for recognizable RIFF headers with missing size
fields or data truncated at EOF. It keeps whole frames, repairs RIFF, data
and fact lengths, checks Float32 PCM for finite samples, and reports
unrecoverable candidates with the reason. Short or unsupported headers and
ambiguous trailing bytes remain for manual inspection. With a missing data
size and an in-bounds fact frame count, the remaining bytes must form complete
RIFF chunks after the indicated PCM and its padding. A byte-identical
recovery already present is a no-op. Originals are kept byte for byte.
This API is separate from the checkpointed Xyn writer's existing
`xyn_take::salvage`; an RF64 writer staging directory still uses that path.

Import is O(file bytes + decoded samples), with streaming peak buffers.
Startup salvage is O(directory entries + inspected or copied bytes) with
fixed-size buffers. Neither runs on the audio thread.

Regression evidence: `imports_peaks_and_applies_asset_and_clip_in_one_mock_transaction`
applies both a new asset and a duplicate hash through the session.
`missing_data_size_uses_fact_and_excludes_empty_junk` checks recovery
with trailing metadata, ambiguous bytes and preservation of the input.
