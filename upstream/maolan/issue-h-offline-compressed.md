# Offline renders of compressed or foreign-rate clips can drop audio, and the random-access read can't replace the rings

## What happens

An offline bounce reads compressed (FLAC, MP3, Ogg, AAC) and foreign-rate WAV clips from the real-time streaming rings,
like live playback, so when the producer falls behind the bounce gets silence. That's the same problem the pull request
"Offline bounce: read seekable clips at random access" fixes for engine-rate WAV clips.

The random-access read used for those WAV clips doesn't carry over. `StreamingClipBuffer::read_window_into`
(`src/track/streaming.rs`):

- builds a new `StreamingDecoder` and decodes from the start of the file on every call, so reading a clip one block
  at a time costs time proportional to the square of its length;
- returns frames at the file's own sample rate. The producer thread resamples to the engine rate, but this path
  doesn't, so a 44.1 kHz file in a 48 kHz session comes back about 9% fast.

The pitch-correction and reversed-playback paths in `clip_render.rs` already call `clip_sample_window` on `Streaming`
buffers, so both points apply to them today.

## Suggestion

For offline renders, give each compressed clip a sequential reader: a decoder and resampler kept at the last position
read. A read that continues from there just decodes on, and only a jump restarts the decoder. A bounce reads in order,
so that keeps it linear and at the engine rate.

Found by reading the 0.4.29 code; not measured.

---
Prepared with the help of an AI coding assistant (Claude Code).
