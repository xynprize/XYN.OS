Effort: xhigh (block Q, prompts 43 and 44)

# 44: meter bus

Branch: `codex/c1-meter-bus`, from 43's branch.

Codex 2's prompt 36 publishes meters to clients and needs a producer. In `xyn-meter`, add an engine-neutral `MeterBus`:

- `MeterProducer` (audio side): `push(track_slot, &[f32] per channel)` computes peak, RMS and true peak per block with `xyn-meter`'s existing kernels, wait-free, no allocation after `prepare(max_tracks, channels, sample_rate)`.
- `MeterConsumer` (control side): `latest(track_slot) -> MeterFrame` with a sequence number, plus `drain_changed()` returning only slots updated since the last call. Latest-value semantics: a slow consumer never blocks the producer and never sees a torn frame.
- Slot assignment is the adapter's job; document how a track ID maps to a slot and what happens on track removal.

Done when: a loom or stress test with one producer and one consumer shows no torn frames; allocation and lock tests pass on the audio side; benchmark per block at 64, 128 and 1024 frames (label it cloud-only).
