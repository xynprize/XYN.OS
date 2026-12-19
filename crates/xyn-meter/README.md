# Xyn meters

Construct a `Meter` and its `MeterReader` on the control thread. Pass
interleaved mono or stereo `f32` blocks to `process` from one audio thread.
Move the meter off that thread for teardown. The reader can retain its last
snapshot when `try_read` returns `None` during an update.

Sample peak holds for the configured frame count before falling at the
configured dB per second. RMS uses a sliding frame window. Clip counts and
true peaks are cumulative from construction. Call `finish` for an offline
export to include the remaining true-peak FIR tail.

Loudness uses a 400 ms momentary window, a 3 s short-term window and
integrated gating in 100 ms steps. The fixed histogram uses 0.1 LU bins.
Loudness readouts use negative infinity for silence or a window that has
yet to fill. The allocation test exercises cold start, window updates and
gating with the reader active at 44.1, 48 and 96 kHz.

True peak uses the four phases in [ITU-R BS.1770-4 Annex 2, Table 1][itu].
Generated stereo steady tones and intersample test tones use the
[EBU Tech 3341][ebu] loudness and true-peak tolerances.

[ebur128 0.1.11][crate] supplies K-weighting, windowing and gated integration.
Its MIT licence and the MIT options in bitflags, dasp_frame, dasp_sample,
smallvec and the allocation-counter test dependency are compatible with
AGPL-3.0-or-later. Versions and registry checksums are in Cargo.lock.

[itu]: https://www.itu.int/rec/R-REC-BS.1770-4-201510-I/en
[ebu]: https://tech.ebu.ch/publications/tech3341
[crate]: https://crates.io/crates/ebur128/0.1.11

## Track meter bus

`MeterBus::prepare(max_tracks, channels, sample_rate)` allocates a fixed slot
array and returns one `MeterProducer` and one `MeterConsumer`. The audio
adapter pushes planar mono or stereo blocks through `producer.push(slot,
&[left, right])`. Each frame carries per-channel linear sample peak, block
RMS, block clip count and 4× FIR true peak. The true peak delay line persists
between blocks, so an interpolated peak is attributed to the block that
computes it. Producer work is O(frames × channels). It never waits for a
reader and uses no allocation, locks or syscalls after preparation.

The control thread reads `consumer.latest(slot)` or drains changed slots with
`consumer.drain_changed()`. A read that overlaps publication uses the last
complete value, when available. Intermediate updates coalesce by slot and
each published value has a slot-local sequence. `latest` is O(1) and does not
advance the drain cursor. A drain is O(max_tracks) with at most one update per
slot. Source and destination own their handles and drop them off the audio
thread.

The adapter owns a map from stable track IDs to slot indexes. It installs that
mapping at the same audio boundary as the graph change. When a track is
removed, the producer calls `clear(slot)`. This publishes a tombstone and
clears the FIR history before any reuse. The adapter carries the returned
clear sequence in its control-side acknowledgement. Before assigning a
reading to the new track ID, discard cached or drained readings at or before
that sequence. A drain may coalesce a tombstone with a later frame.

The Criterion group `cloud-only/meter-bus-stereo-48000` measures one stereo
push at 64, 128 and 1024 frames. Run with
`cargo bench -p xyn-meter --locked --bench processing -- 'cloud-only/meter-bus'`.

[MeterBus adapter contract](../../contracts/meter.md#track-meterbus-for-the-host-and-control-service).
