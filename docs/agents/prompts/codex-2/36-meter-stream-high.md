Effort: high (block O, prompts 33 to 36)

# 36: meter frames to clients

Branch: `codex/c2-meter-stream`, from 35's branch.

Depends on Codex 1's prompt 44 (`MeterBus` in `xyn-meter`, branch `codex/c1-meter-bus`). If it isn't on `main` or that branch yet, skip this prompt, note it in your notes file and go on to 37.

- `EngineControl::meter_bus(&mut self) -> Option<MeterConsumer>` (default `None`). The control side drains it; the audio side is Codex 1's.
- A `meters` subscription topic on `events.subscribe`: latest value per track and bus, coalesced, at a client-chosen rate capped at 60 Hz. Never queue meter frames; a slow client just sees fewer.
- Tap point per track (pre-fader or post-fader) stored in the model.

Done when: a mock producer at audio rate and two clients at 10 Hz and 60 Hz show bounded memory, no control-thread stall and latest-value semantics; the tap point round-trips.
