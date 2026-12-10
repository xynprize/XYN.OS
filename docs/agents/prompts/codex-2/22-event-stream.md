Effort: xhigh (block D, prompts 22 and 23)

# 22: Event streaming (contracts/control-api.md "Snapshot and delta events")

Branch: `codex/c2-events`, cut from `origin/codex/c2-tui` (your chain 21 head; its draft PRs are being opened, so it isn't on `main` yet). Then merge `origin/main` in and push. Never rebase.

The contract says "Event streaming is pending" and every client still polls `project.get`. Build the delta stream so the TUI, the CLI and agents see the same changes the moment they are acknowledged.

Shape:

- A new route `events.subscribe` with optional `fromSequence` and an optional `kinds` filter (`model`, `transport`, `history`, `project`). Unlike every other route, the connection stays open: the first frame is the response (`applied`, the current `revision` and `sequence`), then the server writes one event frame per change on the same four-byte framed JSON stream. Same 1 MiB frame limit.
- Event = `{sequence, revision, type, payload}` as the contract's Objects section describes. `sequence` is per session, starts at 1 and never repeats or goes backwards. Payload for model edits is the normalized reversible edit list the journal already records (not a full snapshot). Transport events carry only acknowledged state, never a playhead guess.
- A bounded replay ring of the last 1024 events. `fromSequence` inside the ring replays from there, then goes live with no gap and no duplicate. Outside the ring the server sends one `resync` event with the current revision, and the client re-reads `project.get` (paged as today).
- Each subscriber gets its own bounded queue (256 events). The session never waits on a subscriber. A full queue drops that subscriber's backlog, marks it, and its next frame is `resync`. Slow readers can't slow edits, other subscribers or the engine.
- Coalescing: consecutive gain-only edits under one `gestureId` collapse into the latest value inside a subscriber's queue if not yet written. Write the rule down.
- Limits: at most 16 subscribers per session; the 17th gets `RESOURCE_LIMIT`. Read-only sessions may subscribe. Subscriptions end cleanly on client close, server shutdown and project open (which sends `project` then `resync`).
- MCP: the bridge exposes `xyn_events_subscribe` as a tool that returns the current sequence, and forwards events as MCP `notifications/message` (log level `info`, logger `xyn.events`), using the same filter. Bound the bridge's own buffer the same way.
- The control thread is the only writer of the ring. Use a design with no locks shared with the engine side; the audio side is untouched.

State Big-O for publish, replay and drop in doc comments.

Done when tests cover: ordered delivery to three subscribers for a mixed run of edits, a transaction, undo, redo and transport; replay from a sequence inside the ring with no gap or duplicate; `resync` from outside the ring; a stalled subscriber that doesn't slow a fast one or block edits (mock clock, no sleeps longer than the test needs); queue overflow giving `resync`; the 17th subscriber refused; gesture coalescing; project open ending with `resync`; MCP notifications matching the native stream; malformed `subscribe` arguments. Update `contracts/control-api.md`, replacing "Event streaming is pending" with the real rules.
