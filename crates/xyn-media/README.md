# Audio import and waveform cache

Use `decode_file` on a control or worker thread for WAV and AIFF PCM,
native FLAC, MP3, and Ogg Vorbis. It reports the actual decoded frame count,
sample rate, channel count and source bit depth where applicable. It passes
normalized, interleaved `f32` packet slices to the caller. Import supports
one to eight channels and a fixed rate and layout per stream. MP3 frame
extents are checked separately because the demuxer can accept EOF inside a
final frame. A valid untagged MP3 segment has no declared total frame count.

Use `hash_file` for the SHA-256 of the bytes on disk. `open_waveform` uses
that hash as the cache key, reads a matching cache when available, or decodes
once to write min/max pairs per channel in 256, 1024 and 4096 frame windows.
Use `Waveform::read_point` for random access. The final point in each level
can contain a partial window. The cache filename, header hash and version
must agree. The builder syncs a same-directory temporary file before rename
and checks that the source has not changed before publishing.

The application keeps a 64 KiB stack buffer for hashing, at most 2 MiB of
interleaved PCM staging, and three sets of per-channel extrema. The decoder
has its own packet and metadata buffers. Memory does not grow with the
decoded PCM duration or the number of waveform points. The generated 32 MiB
stereo WAV test enforces a peak heap allocation limit of 4 MiB for the entire
import and cache build.

Run the compressed fixture test with FFmpeg and its FLAC, libmp3lame and
libvorbis encoders. It generates all audio locally in a temporary directory.

```sh
cargo test -p xyn-media --locked -- --ignored
```

[Symphonia 0.6.1][symphonia] supplies demuxing and decoding. Its packages
use MPL-2.0 with secondary licences available under section 3.3, including
AGPLv3. The existing upstream source notices apply. The locked SHA-256 and
atomic-file dependencies, sha2 and tempfile, and their remaining
dependencies offer MIT-compatible terms. Exact releases and checksums are
in Cargo.lock.

[symphonia]: https://crates.io/crates/symphonia/0.6.1

## Conversion and WAV export

`resample_file` streams interleaved blocks at the project rate using the
MIT-licensed Rubato 0.16.2 sinc resampler. It uses fixed-size working buffers
and rounds output length to the nearest sample frame, ties up. It reads the
source without modifying it. The supported output/input rate ratio is
1/16 to 16.

Pass interleaved blocks to `export_wav` for 16-bit integer, 24-bit integer,
or 32-bit float WAV. Integer export defaults to reproducible TPDF dither.
Set `dither` to false to disable it. The optional tail appends exact digital
silence. The report counts input samples beyond full scale. Integer output
saturates those samples and float output preserves them.

### Live waveforms

`LiveWaveform::new(AudioSpec)` accepts decoded interleaved PCM through
`push` on a worker thread. A `LiveWaveformReader` snapshot captures
the same immutable prefix across the 256, 1,024 and 4,096-frame levels.
Only complete windows are visible while recording. Reading a point
costs O(channels). Each level retains one packed min/max pair per
channel and point. Geometric pages reserve less than twice used
capacity, plus fixed page metadata. Test:
`concurrent_readers_hold_an_immutable_prefix_of_every_zoom`.

`persist(cache_dir, hash)` includes the last partial window in each
level and writes the normal SHA-256-keyed cache. `open_waveform`
checks the source hash and reuses a valid cache with zero decoder
calls. Tests: `live_cache_is_byte_identical_and_has_no_decode_on_open`
and `take_waveform_matches_a_fresh_decode_in_both_recording_formats`.

### Onsets and slice boundaries

`detect_onsets(samples, channels, settings)` uses rustfft,
Hann-windowed spectral flux of first differences, a trailing adaptive
threshold and a minimum gap. It returns detected frame positions and
strengths. The defaults at 48 kHz are a 1,024-frame window, a
128-frame hop and a 45 ms minimum gap. The first full window primes
the detector. The generated opposite-polarity clicks were found
within one frame. Sustained generated tones had zero onsets. Tests:
`finds_every_generated_click_even_in_opposite_polarity_channels` and
`sustained_tones_have_no_onsets`. Tuning on real drums remains pending.

`grid_starts` provides a constant-tempo fallback. `snap_slices`
moves starts back to preceding zero or sign crossings within the
selected lookback where available and returns contiguous ranges.
Test: `grid_and_zero_snap_produce_contiguous_nonempty_slices`.
