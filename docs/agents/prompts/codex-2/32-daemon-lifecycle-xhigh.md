Effort: xhigh (block N, prompts 31 and 32)

# 32: daemon lifecycle

Branch: `codex/c2-daemon-lifecycle`, from 31's branch.

- Start-up: take the journal's writer lock (fail with a clear message and exit code if another `xynd` holds it), run `journal::recover`, reopen the last project if recovery says so, then bind the socket. Bind only after the session is ready.
- Stale socket: if `control.sock` exists and nothing answers a ping, remove it and bind; if something answers, exit as "already running".
- systemd: `sd_notify` READY=1 after bind, WATCHDOG=1 from the control thread while it is responsive, STOPPING=1 on shutdown. Use a small pure-Rust implementation over the `NOTIFY_SOCKET` datagram (no libsystemd dependency); no-op when the variable is unset.
- SIGTERM and SIGINT: stop accepting, finish the request in flight, flush the journal and save the open project, close subscriptions with a `shutdown` event, exit 0. Handle signals without `unsafe` (the workspace forbids it); use a maintained crate with a permissive licence.
- Exit codes documented in the contract.

Done when: tests kill the daemon process (SIGKILL) mid-transaction and show the next start recovers to the last acknowledged revision with no partial edit; SIGTERM saves and a restart reopens the same project at the same revision; a second daemon refuses to start; a fake `NOTIFY_SOCKET` receives READY then STOPPING in order.
