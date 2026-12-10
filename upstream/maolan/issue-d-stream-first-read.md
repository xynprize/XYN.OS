# Compressed stream: the first read ignores its start frame, so playback can start at the top of the file

## What happens

`StreamingClipBuffer::read_frames` (`src/track/streaming.rs`) posts a seek only when
`expected != u64::MAX && expected != from_frame`. `expected_next` starts at `u64::MAX`, so the first read never seeks
and the producer keeps decoding from frame 0. After that first read `expected_next` is `from_frame + len`, so the
following reads look sequential and no seek is ever posted.

As a result, a compressed or foreign-rate clip (anything not on the seekable WAV path) whose first read isn't frame 0
plays from the start of the file instead of from the requested frame. That happens when the clip has an `offset`, or
when playback starts part-way into the clip.

## Reproduction (0.4.29)

A 0.5 s mono ramp encoded as FLAC (every frame has its own value), `StreamingClipBuffer::start(&path, 48_000, 256, 4)`,
wait until 1024 frames are buffered, then read 256-frame blocks from frame 4000 onwards, 10 ms apart, and map each
block's first sample back to its frame:

```text
requested 4000 4256 4512 4768 5024 5280 5536 5792
got          0  256  512  768 1024 1280 1536 1792
```

The test used `tone_flac`-style encoding through `encode_audio_to_file` and the `wait_for_frames` helper from the
existing tests in `streaming.rs`.

## Possible fix

Also treat the first read as a seek when it doesn't start at frame 0:

```rust
let needs_seek = if expected == u64::MAX { from_frame != 0 } else { expected != from_frame };
```

That alone still plays the audio already in the rings once before the new position lands, which is the delay-line
behaviour the module docs describe for seeks. Here that would be the first few periods of the file. Flushing the rings
on a seek, as the seekable WAV stream does with its generation counter, would avoid it.

---
Prepared with the help of an AI coding assistant (Claude Code). The reproduction above was run, not inferred.
