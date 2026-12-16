Effort: high (block G2, prompt 20a)

# 20a: scanner sandbox under a normal umask (urgent, #61), then Recall stops listening on time (two #45 findings)

Do the sandbox fix first: CI on #61 to #63 stays red until it lands, and every later branch inherits it.

## 0. Scans quarantined under umask 022 (#61, `codex/c3-scan-sandbox`)

Claude reproduced this in the cloud with plain cargo and under Nix: 12 of 15 tests in `crates/xyn-plugin-scan/tests/supervisor.rs` fail on 16, and 14 of 20 on 17. `scan_once` in `crates/xyn-plugin-scan/src/lib.rs` (line 437 at `codex/c3-lab-measure`) makes the child's working directory with `tempfile::Builder::new().prefix("xyn-scan-").tempdir()`, which follows the umask (0755 under 022). The sandbox `Policy` check in `sandbox.rs` (line 205) rejects any working directory with `mode & 0o077 != 0`, so every scan is quarantined as `SandboxSetup(Paths)`. Your container likely runs a stricter umask, which is why your notes say the tests passed.

Fix: create it with `.permissions(std::fs::Permissions::from_mode(0o700))` (Claude tested this; all 15 pass). Check every other directory or file the sandbox requires to be private and do the same, including 17's staging copy (`tempfile::tempdir()` at line 444). Add a test that sets umask 022 for the scan (in a child process or with a scoped umask guard) and asserts the scan succeeds. Run the whole suite under `umask 022` before you push.

Commit on `codex/c3-scan-sandbox`, push, then merge forward in order through `codex/c3-review-fixes`, `codex/c3-lab-measure`, `codex/c3-validator` and `codex/c3-trace-stats`, pushing each. Never rebase or force-push.

## Recall consent (items 1 and 2)

Branch: `codex/c3-recall-consent`, cut from `codex/c3-trace-stats` after item 0 is merged into it, so the fix sits at the stack tip. One commit per item with its test. Push. Code in `crates/xyn-recall`. Line numbers are at `codex/c3-review-fixes` b3bfbdd.

Ethan decided (2026-11-29) that both must be fixed in code, not only documented. Revocation and expiry decide when Recall stops capturing and what it may publish, so these outrank convenience.

1. Revoke waits on a stuck file save. `export.rs:362-373` holds `publication_guard()` (the audit mutex, `policy.rs:106-109`) across `fs::rename`. `GrantHandle::revoke` (`policy.rs:155-161`) takes the same mutex before it stores the deadline, so while a rename is stuck (slow or hung filesystem) the deadline stays open and the callback keeps capturing. Fix: `revoke` stores `deadline = 0` (Release) and advances the tick before taking any lock, so the next callback stops capturing no matter what publication is doing. The audit entry is appended afterwards. Publication must not hold the audit mutex across a filesystem call; give it its own ordering (a separate publication mutex, or the re-check in item 2).
2. A grant can expire between the check and the rename. `publication_guard` checks `allowed()` once, then the rename runs while the callback tick moves past the deadline. Fix: after the rename returns, check `allowed()` again. If revoke or expiry happened before the rename completed, remove the published file, sync the directory, append an audit entry for the withdrawn publication, and return `ExportError::PermissionDenied`. If you find a safer equivalent (for example publishing only when the deadline is far enough past `now`), use it only if it gives the same guarantee and you say why in the doc comment.

Tests (each fails before its fix):
- Revoke while a rename is blocked: add a test hook that blocks inside the rename step (like the existing `before_rename` hook at `export.rs:317`, but inside the guarded section). From another thread, `revoke` returns within a bounded time, and the next callback captures nothing.
- Expiry during a blocked rename: grant with a deadline, block the rename, advance the callback tick past the deadline, release. The export returns `PermissionDenied`, the target file does not exist, and the audit shows the withdrawn publication.
- Existing revoke-before-rename and grant tests still pass.

Update `contracts/recall.md` (or wherever 07 documents consent ordering) with the new guarantee: revoke takes effect at the next callback without waiting on I/O, and nothing stays published if consent ended before its rename completed.

Done when every test passes under `umask 022`, all six branches are pushed, and the notes file logs the commits. Block H (21) is cut from this branch.
