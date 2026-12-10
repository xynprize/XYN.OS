Effort: high (block D, prompts 09 to 12)

# 12: Scan queue, backoff and bundle discovery (T04, docs/06-plugin-lab.md)

Branch: `codex/c3-scan-queue`, from 11's branch. Code in `crates/xyn-plugin-scan`.

## Review fix first (Devin, yellow on #33; branch `codex/c3-plugin-scan`, then merge forward)

The worker in `lib.rs` checks cancellation only for a successful manifest. When `cancel` returns true while a failing scan is being killed and reaped (for example at its timeout), the `Err` branch still records `Quarantined` and inserts or replaces a quarantine entry. The next ordinary scan then rejects the path. Claude confirmed this in the code at 2543267.

Fix: under the publication lock, any outcome after an accepted cancel publishes `Cancelled` and leaves the existing quarantine exactly as it was. Test: cancel a hanging scan just before its deadline is published, and the status is `Cancelled`, no new quarantine entry is created, and an earlier quarantine reason is unchanged. Do this on `codex/c3-plugin-scan` and merge it forward through 08 to 11's branches before starting the queue work.

T04 asks for no repeated scan loop and a session that stays responsive. Build on 04's supervisor:

- Discovery: walk caller-given roots for Linux VST3 bundles (`*.vst3/Contents/x86_64-linux/*.so`) and CLAP files. Read `Contents/moduleinfo.json` when it exists. Never load or execute a plugin during discovery. Bound the walk's depth and entry count, and don't follow symlinks out of a root.
- A scan queue that never blocks the caller: submit returns at once, and status is polled or delivered by callback.
- Per-plugin attempt counts with exponential backoff and a maximum. A plugin that keeps crashing or timing out is quarantined and isn't retried until its content hash changes. A whole-scan budget stops a rescan of everything from running away.
- Keep this state in memory. 06 persists it later.

Done when tests use 04's fake scanner and fixture bundle trees (CC0-1.0 under `tests/fixtures/scan/`, built from empty or tiny generated files, never real plugins) and cover: discovery of nested bundles with and without `moduleinfo.json`, depth and count limits, a symlink escape refused, backoff timing with an injected clock, quarantine after the maximum, re-admission after a hash change, the scan budget, and submit staying non-blocking while a scan hangs.
