Effort: high (block O, prompts 33 to 36)

# 33: engine health and restart

Branch: `codex/c2-engine-health`, from 32's branch.

A real engine can fail. Add to `EngineControl` (with defaults so existing mocks still compile):

- `fn status(&mut self) -> EngineStatus` (running, degraded with reason, failed with reason, plus sample rate, block size and device name when known).
- `fn restart(&mut self) -> Result<(), Error>` (default `UNSUPPORTED`).

In the daemon and Control API:

- `engine.status` route and an `engine` event on every change. The control thread polls `status` at a bounded rate (document it) and on any `apply` error.
- While the engine is failed: edits that need the engine get a typed `ENGINE_UNAVAILABLE` error and leave the model unchanged; reads and saves keep working.
- `engine.restart` route: calls `restart`, then `restore_open_project` with the current snapshot, then reports the result. A failed restore leaves the engine marked failed, never half-restored.

Done when: a scripted mock engine that fails mid-session shows the event, the refused edit with an unchanged revision, a successful restart that replays the project, and a restart whose restore fails. Contract updated, including the new trait methods for the adapter author.
