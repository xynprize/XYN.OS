# Meter contract

## Public API

| Item | Contract |
|---|---|
| `Config` | `sample_rate` in Hz, `channels` in 1–2, positive `max_block_frames` and `rms_window_frames` per channel, `peak_hold_frames` (zero allowed), and finite positive `peak_release_db_per_second`. The caller supplies every value. |
| `Meter::new(config)` | Preallocates DSP and snapshot storage and returns the single-writer meter and a `MeterReader`. Rates are 44,100, 48,000 and 96,000 Hz. |
| `Meter::process(samples)` | Processes finite interleaved `f32` samples in whole frames up to the configured maximum and publishes a snapshot. Bad shape or nonfinite input leaves the readings unchanged. |
| `MeterReader::try_read()` | Returns a coherent `Reading` or `None` if publication overlapped the read. The reader is clonable. |
| `Meter::finish(self)` | Consumes the meter, flushes the true-peak FIR and publishes and returns the final reading. The final momentary and short-term measurements use the last actual input sample. Integrated loudness retains whole 100 ms steps, and the FIR flush contributes no RMS or loudness samples. |
| `ChannelReading` | `sample_peak` is the held/released linear peak, `rms` is linear RMS, `clip_count` counts magnitudes at least 1.0, and `true_peak` is the cumulative peak from 4× oversampling. |
| `Reading` | `channel_count`, `channels: [ChannelReading; 2]` with unused mono data zeroed, and `momentary_lufs`, `short_term_lufs`, `integrated_lufs`. Silence and unavailable windows yield negative infinity. |

Momentary and short-term windows are 400 ms and 3 s. Live loudness updates
every 100 ms, and integrated loudness uses K-weighting and EBU gating with
a fixed histogram. RMS uses the available input until the configured
window fills.

`MeterError::InvalidConfig` covers unsupported geometry or memory reservation
failure. `InvalidBlock` is a malformed or oversized interleaved block,
`NonFiniteSample` covers NaN and infinity, and `Loudness` wraps an EBU error.

## Complexity and verification

Construction uses memory and initialization time proportional to the RMS
window plus the backend's rate-dependent fixed windows and histogram.
Processing is O(frames × channels), plus
O((3 × sample rate × channels + 1000) × updates) for loudness queries.
A reader attempt is O(1). Finishing incurs a fixed FIR flush and at most
one query per full loudness window.

Call `process` on the audio side and read snapshots independently.
Processing uses prepared buffers and atomic publication without heap
allocation, locks or syscalls. Construct, clone/drop ownership, and
finish off the callback. Tests cover generated EBU tolerances, intersample
peaks and allocation behavior. Live meter agreement with the selected
engine, hardware capture calibration, and native callback timing await
integration tests.

**Architect question.** Where should taps sit relative to the engine's
pre/post faders, master and device output?
