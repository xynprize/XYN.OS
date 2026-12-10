# A clip whose file fails to load plays as silence, with no error to the client

## What happens

When a clip's file is missing or can't be decoded, nothing reaches the client and nothing is logged above debug level:

- `TrackData::load_audio_clip_buffer` (`src/track/clip_render.rs`) turns the decode error into `None` with `.ok()?`.
- `preload_audio_clip_cache` records the result only as `tracing::debug!("Preloaded clip ... (found=false)")`.
- At render time the clip has no buffer, so it plays as silence.

A client can't tell "this clip is silent" from "this clip's file is gone or unreadable", and a user just hears a gap.
It's easy to hit when a session is moved without its audio files.

## Suggestion

- Log a failed load at `warn` with the path and the decoder error.
- Report it to clients, for example with a per-clip "missing or unreadable" status or an error notification naming
  the track and clip, so a UI can mark the clip and offer to relink it.

Found by reading the 0.4.29 code; not reproduced separately.

---
Prepared with the help of an AI coding assistant (Claude Code).
