# Media import, export and waveform contract

## Import and identity

- `MAX_CHANNELS` is 8. `AudioFormat` is `Wav`, `Aiff`, `Flac`, `Mp3` or `OggVorbis`. Container detection uses the encoded bytes. The enabled decoder handles WAV/AIFF PCM, native FLAC, MP3 Layer III and Ogg Vorbis. Supported streams have a positive rate and fixed rate and channel count.
- `AudioSpec` carries `format`, `channels`, `sample_rate` in Hz and optional source `bit_depth`. Lossy formats have no fixed PCM bit depth. `AudioInfo` adds `frames` per channel after any supported delay/padding trim. `duration_seconds()` divides frames by rate in O(1).
- `decode_file(path, on_block)` returns `AudioInfo`. Each callback receives the spec and an interleaved finite `f32` slice. Propagate callback I/O errors. Packets delivered before a later decode or validation failure remain the caller's responsibility.
- `AssetHash(pub [u8; 32])` is the SHA-256 of all encoded bytes and displays as 64 lowercase hex digits. `hash_file(path)` hashes with a fixed 64 KiB buffer.
- `decode_verified_file(file, expected, on_block)` rewinds, hashes and decodes from the same open descriptor. Use a seekable regular file. It checks size and timestamps across the operation and returns `HashMismatch` or `SourceChanged` as applicable. Callers own path containment.

Decode takes O(encoded bytes + decoded samples) with packet-sized working
storage, an encoded packet cap of 16 MiB, a decoded cap of 65,536 frames per
packet, and 1 MiB per configured metadata-tag or visual limit. The
interleaved staging cap is 2 MiB. Verified decode adds an O(encoded bytes)
pass. MP3 verifies physical frames and honors declared lengths in
Xing/Info/VBRI metadata. Complete untagged MP3 frames carry no declared
total against which a missing whole trailing frame can be checked.

## Resampling and WAV export

| Item | Contract |
|---|---|
| `resample_file(path, sample_rate, sink)` | Reads the original file and emits interleaved blocks at the requested positive rate. Equal rates pass through. Otherwise the ratio is 1/16–16, the precision metadata becomes `None`, and the result has nearest-rounded frame count (ties up) with filter latency removed. The fixed 128-tap Rubato pipeline takes O(input + output samples) with duration-independent working storage and 1,024-frame conversion blocks. |
| `resample_pcm(channels, source_rate, output_rate, produce, sink)` | The producer submits interleaved PCM blocks to a callback. With different rates, channels 1–8 and ratio 1/16–16, the converter emits interleaved blocks and returns the nearest-rounded output length. It shares the file converter's fixed 1,024-frame state, delay flush and O(input + output samples) work. |
| `WavEncoding` | `Int16`, `Int24`, or `Float32` in RIFF/WAV. Float includes a `fact` frame count. |
| `WavOptions::new(sample_rate, channels, encoding)` | Initializes `sample_rate`, `channels` and `encoding`. The `dither` field defaults true and `tail_frames` defaults zero. The tail appends exact digital silence. Rate and byte rate must fit the WAV fields. Channel count is 1–8. |
| `export_wav(path, options, produce)` | Calls the producer with a `WavStream` and returns `WavReport`. The same-directory stage is finished and synced before rename. The directory is synced afterward. Output is bounded by the 32-bit RIFF size, including header, tail and padding. A directory sync failure can occur after rename. |
| `WavStream::write(samples)` | Write whole interleaved frames in O(samples). Reject nonfinite input and unaligned blocks. Integer output uses reproducible TPDF when enabled, with exact saturation for out-of-range samples. Float preserves finite amplitudes. |
| `WavReport` | `frames` includes the optional tail. `clipped_samples` counts input magnitudes strictly greater than one, including float overages. |

Export uses fixed write buffering and O(input + tail samples). Produce
blocks until the intended output length is reached, propagating errors
before the final publish.

## Waveforms and errors

`open_waveform(source, cache_dir)` opens or atomically builds
`<sha256>.xynwave`. It checks magic `XYNW`, version 2, source hash,
metadata and file size. A different source hash gets a different cache
key. Invalid headers trigger rebuild. Each `Peak { min, max }` is a
finite linear pair per channel. `Zoom::{Frames256, Frames1024, Frames4096}`,
`Zoom::ALL` and `Zoom::frames()` describe the three window sizes.
`Waveform::hash()`, `info()` and `path()` return cache metadata.
`point_count(zoom)` is the ceiling of frames divided by window size.
`read_point(zoom, point, peaks)` takes a zero-based point and one output
slot per channel. It uses one seek and O(channels) work. A cache hit costs
O(encoded bytes). A miss adds streaming decode and O(frames × channels)
peak accumulation with fixed per-zoom/channel state.

`Error` variants are `Io`, `Empty`, `Truncated`, `Corrupt`, `Unsupported`,
`ResourceLimit`, `SourceChanged`, `HashMismatch` and `InvalidCache`. A bad
point index or incorrectly sized point buffer returns invalid-input I/O.

Run import, verification, cache operations, resampling, and export on a
control or worker thread. Generated fixtures cover supported codecs,
sizing, hashing and atomic writes. Hardware capture, engine asset paging
and listening quality await integration verification.

**Architect question.** Which worker owns asset opening, resample policies,
cache invalidation and progress/cancellation from the Control API?
