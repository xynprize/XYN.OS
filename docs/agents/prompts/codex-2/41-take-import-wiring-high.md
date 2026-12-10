Effort: high (block W, prompts 39 to 43)

# 41: recording end to end in the session (engine take files to clips)

Branch: `codex/c2-take-wiring`, from 40's branch.

`transport.record` exists, and Codex 1's prompt 45 (`xyn-take`, on `main` once #95 merges; read its contract) verifies a finished take, builds its waveform cache, and returns the `asset.register` plus `clip.place` it needs. Nothing joins them.

- Add an engine-neutral `EngineControl::recording_finished(&mut self) -> Vec<FinishedTake>` (default empty), where a `FinishedTake` names the track, the file path the engine wrote, its start sample and channel count.
- When transport stops after recording, the session collects the finished takes and runs Codex 1's import for each as one transaction with undo: register the asset, place the clip on its track. A take that fails verification is not placed; the client gets a typed warning naming the track and the reason, and the file is kept for salvage.
- At daemon start, run Codex 1's salvage for takes a crash cut short, as 45 describes.
- Events: `record.take` with track, clip ID and length, on `events.subscribe`.

Recording itself stays refused on engines that can't record (the Maolan adapter until Claude wires it); test with a mock engine that writes WAV files.

Done when: mock-engine tests cover a good take, a truncated take, two tracks at once and crash salvage at start, and the contract lists the new event and hook.
