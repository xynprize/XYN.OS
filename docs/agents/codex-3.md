# Codex 3 notes

Chain: `docs/agents/prompts/codex-3/` (start at `00-README.md`). Add a done entry here after each prompt.

## Prompt 01 — done

- Branch `codex/c3-recall-ring`. Implementation commit `e113855e00e83c0a16b4badfe14278d1c80d8e73`.
- Rust 1.99.1 on Codex Cloud. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` passed. `cargo test --workspace --locked` passed 25 tests, including 9 Recall tests, with 0 failures or ignored tests. The allocation regression test failed independently when a heap allocation was injected into each push path, then passed after both injections were removed.
- Reused `rtrb 0.3.6` (MIT OR Apache-2.0). Added `allocation-counter 0.8.1` as a test-only dependency (MIT OR Apache-2.0, no transitive dependencies). Both licenses are compatible with AGPL-3.0-or-later.
- The adapter supplies the initial sample-clock timestamp. Pause freezes that clock. Reads expose the exact expired range and distinguish queue loss within the retained window. Cumulative stats count dropped and overwritten frames separately, including after expiry. Disconnect is a zero-frame boundary marker.
- Pending: Claude runs `scripts/check` and opens the draft PR for architect review. VM, live PipeWire capture, and native real-time timing were not exercised. This block covers the capture core of T11 and allocation/overflow checks in the style of T26.
- Roll back by reverting this notes commit and the implementation commit on the branch.

## Prompt 02 — done

- Branch codex/c3-recall-export. Implementation commit 443ce189d7c63114339ab7f0940a947765d033a0.
- Rust 1.99.1 on Codex Cloud. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked passed 29 tests with 0 failures or ignored.
- No dependency or license changes. Four export and consent tests. The worker copies at most 4096 frames between drains, and the sealed snapshot can be written on a scoped I/O thread. The simulation exercises error cleanup before rename. Abrupt process termination can leave a private temporary file.
- Pending: Claude runs scripts/check and VM validation and opens the stacked draft PR for architect review.
- Roll back by reverting the implementation and notes commits.

## Prompt 03 — done

- Branch codex/c3-trace-graph. Implementation commit 7d87ad391ed67b0aee82f3d2a676d4811b158e20.
- Rust 1.99.1 on Codex Cloud. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked passed 35 tests with 0 failures or ignored.
- Reused the locked serde_json 1.0.154 dependency (MIT OR Apache-2.0). Six Trace tests. Semantic errors carry object and field positions. Input is capped at 1 MiB, stable key components at 512 bytes. Fixtures are CC0-1.0. No live PipeWire connection.
- Pending: Claude runs scripts/check and VM validation and opens the stacked draft PR for architect review.
- Roll back by reverting the implementation and notes commits.

## Prompt 04 — done

- Branch codex/c3-plugin-scan. Implementation commit 488655e8731daa864997f579c445875b7d5950dd.
- Rust 1.99.1 on Codex Cloud. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked passed 41 tests with 0 failures or ignored.
- Six scanner integration tests use a fake Rust executable. Timeout and cancel were checked by waiting for the actual child PID to disappear. The Linux supervisor runs one scan at a time and holds quarantine in memory. The deployment launcher is responsible for sandboxing. No real plugins were loaded.
- Reused serde 1.0.229 and serde_json 1.0.154 (MIT OR Apache-2.0). Added rustix 1.1.6 and linux-raw-sys 0.12.1 (MIT OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception). Added locked transitive bitflags 2.13.2, errno 0.3.15, libc 0.2.191, windows-link 0.2.1 and windows-sys 0.61.2 (all MIT OR Apache-2.0). Checked the locked crate license declarations for AGPL-3.0-or-later compatibility.
- Pending: Claude runs scripts/check and VM validation and opens the stacked draft PR for architect review.
- Roll back by reverting the implementation and notes commits.

## Prompt 08 — done, 2026-11-29

- Branch `codex/c3-patch-plan`. Implementation commit `b4f95bf`. The Trace review fixes are in `aba02e4` on `codex/c3-trace-graph` and were merged into `codex/c3-plugin-scan` before branching. The stack includes `main` at `78e39f4` and preserves the Recall drop-order fix.
- Rust 1.99.1 on Codex Cloud. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` passed. `cargo test --workspace --locked` passed 169 tests with zero failures and one pre-existing ignored FFmpeg fixture test. `cargo test -p xyn-trace --locked` passed nine tests on the Trace review branch and 16 on the final Patch branch. The cycle property check also passed with `PROPTEST_CASES=4096`.
- Reused the workspace's locked `proptest 1.12.0` (MIT OR Apache-2.0) as a Trace dev-dependency with the same features. No new locked packages. The hand-written PipeWire fixtures are CC0-1.0.
- Stable identity and ambiguity handling are documented in `contracts/trace.md`. The planner emits removals first, validates incremental cycle safety, and requires exact source consent for sensitive or unknown sources connected directly to Recall. Observed links are treated as instantaneous. A validated edit may request a positive delay for a future adapter to implement.
- Pending: Claude runs `scripts/check`, Nix lint and VM validation and opens the stacked draft PR for architect review. Live PipeWire application and delayed-feedback protection were not exercised.
- Roll back Patch by reverting its notes and implementation commits. The Trace identity fix is a separate commit on the preceding branch.

## Prompt 09 — done

- Branch codex/c3-trace-events. Implementation 6eb5821.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 173 passed, 0 failed, 1 ignored.
- No new dependencies. Raw index updates are amortized constant time plus affected descendants. Exact stable-key diff notifications materialize only affected connected components, with component-size cost. Tests use CC0-1.0 logs and permutations of independent add events within pending capacity.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 10 — done

- Branch codex/c3-device-policy. Implementation 43629ce.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 176 passed, 0 failed, 1 ignored.
- No dependency changes. Hold output on unplug even while recording and defer disruptive configuration. Reconnection is keyed by serial or bus path plus vendor, product and profile. Observations are fixture based.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 11 — done

- Branch codex/c3-recall-policy. Implementation 620e242.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 180 passed, 0 failed, 1 ignored.
- Reused proptest 1.12.0 (MIT OR Apache-2.0). Authorization uses adapter monotonic ticks. Revoked or expired callbacks withhold samples and disclose gaps. A denied block whose queue is already full is disclosed as queue loss. Managed exports require an active grant at publication, including retrospective ranges.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 12 — done

- Branch codex/c3-scan-queue. Implementation 9776bc4.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 184 passed, 0 failed, 1 ignored.
- Reused sha2 0.10.9 (MIT OR Apache-2.0) for discovery hashes. The cancellation review fix is commit 4953add on the scanner branch and was merged through prompt 11 before the queue. Queue timing uses injected milliseconds, and the batch budget counts child launches. Tests used the fake Rust scanner and generated fixture trees only.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 05 — done

- Branch codex/c3-trace-dump. Implementation d774df7.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 187 passed, 0 failed, 1 ignored.
- No dependency changes. Diagnostic aliases are local to a report, shared across both sides of a diff. Text and JSON publish only aliases, whitelisted categories and numeric audio fields. Event replay and plan preview are read-only.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 06 — done

- Branch codex/c3-scan-quarantine. Implementation cbd66fb.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 189 passed, 0 failed, 1 ignored.
- No dependency changes. Queue snapshots persist known-good manifests, quarantine and remaining backoff keyed by path and content hash. Corrupt or newer files are preserved beside the active file. The standalone supervisor continues to use in-memory state.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 13 — done

- Branch codex/c3-fuzz. Implementation d799554.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 197 passed, 0 failed, 1 ignored.
- Reused proptest 1.12.0 and allocation-counter 0.8.1 (both MIT OR Apache-2.0). Eight new tests cover measured small-input allocations and hard size rejection. The Trace property test caught a deliberate panic, which was removed before the full suite. Set PROPTEST_CASES for longer runs.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 07 — done

- Branch codex/c3-contracts. Implementation 5340331.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 197 passed, 0 failed, 1 ignored.
- No dependency changes. Reviewed the contracts against 182 distinct public item names across the crates. Documented consent, limits and costs, deferred adapter decisions, fixture-only validation and the longer PROPTEST_CASES run.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 14 — done

- Branch codex/c3-lab-builds. Implementation afcb65b.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 201 passed, 0 failed, 1 ignored.
- Reused the scanner and locked rustix 1.1.6 (MIT OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception), serde 1.0.229 and serde_json 1.0.154 (MIT OR Apache-2.0). No new locked external packages. Complete-tree VST3 fingerprints replace the old module-plus-metadata hash. Prior scanner entries with legacy hashes are revalidated once. Polling assumes published drop entries came from an atomic staging rename. Fixtures are CC0-1.0.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 15 — done

- Branch codex/c3-lab-ab. Implementation 6f972e0.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 205 passed, 0 failed, 1 ignored.
- No dependency changes. The adapter rechecks the exact transport boundary before unloading, and the plan always loads the target in a fresh worker. Compatible state needs explicit confirmation, and report JSON is fixture-tested. No engine or real plugin was loaded.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 16 — done

- Branch codex/c3-scan-sandbox. Implementation 77f6994.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked: 210 passed, 0 failed, 1 ignored.
- Added landlock 0.4.8, enumflags2 and enumflags2_derive 0.7.12, thiserror and thiserror-impl 2.0.21 (all MIT OR Apache-2.0), and seccompiler 0.5.0 (Apache-2.0 OR BSD-3-Clause). Reused libc 0.2.191 and tempfile 3.27.0 (MIT OR Apache-2.0), nix 0.30.1 (MIT), and rustix 1.1.6. Cloud fixtures verified descriptor and environment cleanup, no-new-privileges, core-dump restriction, UDP and Unix socket denial, memory limit and one bounded spawn refusal. Landlock reported unavailable; filesystem-denial assertions were skipped with a printed reason and the fallback report was verified. No real plugin was loaded.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 17 — done

- Branch codex/c3-review-fixes. Recall f9f73a8 covers #31 item 1 and #45 item 10. Trace ea2d35a covers #32 items 2–3, #42 item 4, #43/#47 item 5, #47 items 6–8 and #44 item 9. Scanner 53e52d1 covers #46 items 11–12 and #48 items 13–16.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked reports 224 passed, 0 failed, 1 ignored.
- No dependency changes. The scanner hashes bytes read from the source descriptors while writing a private staging copy, then scans the staged module and bundle resources. Ethan retains the two open #45 consent-rule decisions.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the three implementation commits in reverse order.

## Prompt 18 — done

- Branch codex/c3-lab-measure. Implementation 02785d2.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked reports 229 passed, 0 failed, 1 ignored.
- No dependency changes. Generated buffers verify three impulse delays, bounded normalized correlation, sanity, tail truncation and seeded bypass nulls. Tail results describe the supplied observation window. Exact nulls have a typed negative-infinity value. No plugin was loaded.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 19 — done

- Branch codex/c3-validator. Implementation 144a670.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked reports 230 passed, 0 failed, 1 ignored.
- No dependency changes. Fake Rust validator (CC0-1.0) verifies both transcript formats, explicit failure, crash, hang, unknown options, help gating, raw capture size and rejecting a changed build hash. No real validator was installed or run. Reports are attached in memory, with the latest attempt per kind. The sandbox report identifies available kernel controls.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 20 — done

- Branch codex/c3-trace-stats. Implementation 2497b15.
- Rust 1.99.1. cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings passed. cargo test --workspace --locked reports 234 passed, 0 failed, 1 ignored.
- No dependency changes. Handwritten CC0-1.0 batch and profiler fixtures cover joining after renumbering, ambiguity, missing fields, resets, skipped cycles and 64-sample history wrap. Cycle attribution requires adjacent recorded profiler cycles for the same driver. No live PipeWire session was used.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 20a — done

- Scanner umask fix 2c69631 on codex/c3-scan-sandbox and merged forward to codex/c3-review-fixes (staging 685fe28), codex/c3-lab-measure, codex/c3-validator (validator staging 8bafec6) and codex/c3-trace-stats. The isolated regression reproduced SandboxSetup(Paths) under umask 022 before the fix.
- Branch codex/c3-recall-consent. Revocation 89f24f3 and expiry withdrawal 8c20a1c answer the remaining #45 review items.
- Rust 1.99.1. cargo fmt --all --check, cargo clippy --workspace --all-targets -- -D warnings and cargo test --workspace --locked passed under umask 022. The workspace ran 238 passing tests with 0 failures and 1 ignored. The scanner umask test additionally ran its isolated child check.
- No dependency changes. Managed WAVs use atomic no-clobber publication so withdrawal cannot overwrite a prior export. Consent is rechecked after publication and directory sync. The fake fixtures do not exercise a production filesystem or live capture.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PRs for review.
- Roll back by reverting the notes and consent commits newest first. Revert the scanner fix and its staging follow-ups on the affected branches if needed.

## Prompt 21 — done

- Branch codex/c3-recall-timeline. Implementation 2714a14.
- Rust 1.99.1. cargo fmt --all --check, cargo clippy --workspace --all-targets -- -D warnings and cargo test --workspace --locked passed under umask 022. The workspace ran 241 passing tests with 0 failures and 1 ignored.
- Reused sha2 0.10.9 (MIT OR Apache-2.0) for exact PCM24 WAV hashing. No new locked external package. Synthetic blocks exercise wrapped viewport gaps, block snapping and exact trim, grant and generation rechecks, and sampler metadata. The caller supplies the project-relative asset path.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 22 — done

- Branch codex/c3-patch-destinations. Implementation bef2c15.
- Rust 1.99.1. cargo fmt --all --check, cargo clippy --workspace --all-targets -- -D warnings and cargo test --workspace --locked passed under umask 022. The workspace ran 243 passing tests with 0 failures and 1 ignored. The generated planner-agreement test also passed with PROPTEST_CASES=4096.
- No dependency changes. One graph traversal checks existing cycles and computes destination reachability for the dragged source, keeping ambiguous members separate. The query exposes the planner's consent and route checks and classifies existing edges as already linked.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review.
- Roll back by reverting this notes commit and the implementation.

## Prompt 23 — done

- Branch codex/c3-lab-contracts. Implementation 30b20e3.
- Rust 1.99.1. cargo fmt --all --check, cargo clippy --workspace --all-targets -- -D warnings and cargo test --workspace --locked passed under umask 022. The workspace reports 243 passed, 0 failed, 1 ignored. The ignored media fixture requires FFmpeg with the specified codec encoders.
- No dependency changes. Audited public types, calls, fields and enum variants in the four crates against their contracts. The documents describe defaults, limits, error outcomes, complexity, callback constraints, fixture coverage and the remaining architect decisions.
- Pending: Claude runs scripts/check, Nix lint and VM validation and opens the stacked draft PR for review. Real validators, live PipeWire and Landlock filesystem denial still need target verification.
- Roll back by reverting this notes commit and the contract commit.

## Prompt 20b — done

The fixes were merged forward and pushed through `codex/c3-lab-contracts`,
including the existing Block H branches. Regressions were exercised against
the pre-fix behavior and again after each change.

| Item | Branch | Implementation |
| --- | --- | --- |
| 0 | `codex/c3-review-fixes` | `7a259eb`, `fb7ed72` isolate fixture outputs and linker intermediates |
| 1 | `codex/c3-lab-builds` | `db90b0b` prefers standard moduleinfo and hashes both paths |
| 2 | `codex/c3-lab-builds` | `1b5f9c8` skips symlinks in scanner discovery and keeps Lab strict |
| 3 | `codex/c3-lab-builds` | `c7af7b3` enforces the encoded registry budget |
| 4 | `codex/c3-lab-builds` | `599380e` preserves valid stores at a lower record cap |
| 5 | `codex/c3-lab-builds` | `52aee7b` frees pending entries on schema rejection |
| 6 | `codex/c3-scan-sandbox` | `479aa64` reports exec errno separately from plugin exits |
| 7 | `codex/c3-review-fixes` | `7c31801` rechecks ambiguous topology before applying plans |
| 8 | `codex/c3-review-fixes` | `130d4ba` evicts removed supervisor history |
| 9 | `codex/c3-review-fixes` | `e1e08db` charges only confirmed launcher starts |
| 10 | `codex/c3-review-fixes` | `05e6c2e` shares inspection bounds and distinguishes staging errors |
| 11 | `codex/c3-lab-measure` | `7ac79a1` uses the overlap available at each lag |
| 12 | `codex/c3-lab-measure` | `cc9cec2` leaves the lag unknown for zero correlation |
| 13 | `codex/c3-review-fixes` | `3d6912c` forgets explicitly deleted routes on user patch apply |
| 14 | `codex/c3-validator` | `4608e60` passes the exact staged VST3 bundle root argument |
| 15 | `codex/c3-validator` | `c605375` accepts exit 1 only with recognizable SDK help |
| 16 | `codex/c3-trace-stats` | `cd69ac9` diagnoses malformed profiler JSON |
| 17 | `codex/c3-trace-stats` | `a958a1d` validates activation timestamps and phase |
| 18 | `codex/c3-trace-stats` | `807395b` parses decimal-comma timing |
| 19 | `codex/c3-trace-stats` | `2b0cbd8` separates driver clock geometry and latency |
| 20 | `codex/c3-recall-consent` | `522db19` checks consent after either sync result and withdraws |

**Scanner CI diagnosis.** Concurrent harnesses under UID 1000 compiled to
the same scanner executable and linker object paths. The revised exec
report recorded `ENOENT` during a race, and the linker log showed competing
access to the same object path. A separate no-execute-bit fixture confirmed
`EACCES` had previously appeared as plugin exit 126. The original CI jobs
logged only generic exit statuses, so their exact errno is unavailable.
Putting the process ID in the basename isolated both compiler intermediates
and executable paths. Four concurrent runs of all 26 scanner integration
tests with eight threads each passed under umask 022 without raising the
sandbox process cap. The single-spawn limit test still ran.

**Decisions for Ethan.**

- **S1 confirmed.** The launcher filter covers sockets and group changes, and
  Landlock governs filesystem access. The applied reports do not establish a
  signal boundary for same-UID processes. Put scanner and validator workers in
  a supervisor-owned PID namespace with a trusted init and reaper. Keep the
  supervisor outside it and report process isolation separately. This would
  need Linux namespace support, an authorized launch mechanism and worker
  lifecycle tests.
- **S2 confirmed.** `Launch::confine` records an unavailable seccomp policy
  and continues to execution. Treat network and process-group filtering as a
  required setup stage and report a typed failure before running the tool
  when installation fails. An injected setup failure can verify the
  behavior with the existing seccomp dependency. Unsupported kernels would
  need a supported deployment configuration to run scans.

- Stack tip `codex/c3-lab-contracts` includes contract updates in `e3c4676`.
  Commit `5cbed22` updates the existing cancellation test for item 9's
  launch accounting.
- Rust 1.99.1. `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and
  `cargo test --workspace --locked` passed under umask 022.
  Workspace results were 262 passed, 0 failed and 1 ignored. The ignored
  media fixture requires FFmpeg with the specified codec encoders.
- No dependency changes. Tests used workspace fixtures and fake binaries.
  Pending: Claude runs scripts/check, Nix lint and VM validation and opens
  or updates the stacked draft PRs. Real validators, live PipeWire and
  Landlock filesystem enforcement still need target verification.
- Roll back by reverting the relevant item and test commit on its owning
  branch and merging the revert forward. Revert the notes and contract
  commits on the tip if rolling back the entire review pass.

## Prompt 20c — done

- Item 0 (#62) was already fixed by `5cbed22`. Its cancellation test supplies
  `launched = true` because it models a child that ran before
  the worker published a known timeout outcome. Both `publish` call sites account for launch.
  Reproduced E0061 from the parent source. The fixed scanner suite had 31 passes
  as UID 1000 under umask 022. The controlled 126 and 127 exits were distinguished
  from launcher errors, with no intermittent misclassification in these runs.
- Item 1 (#62) is `ad07bcc` on `codex/c3-review-fixes`. Three sparse 180 MiB
  resources reproduced a failed discovery. The new report names the oversized
  VST3 once and preserves the unrelated CLAP. Scanner discovery and staging
  share a named 512 MiB aggregate limit. Lab registration hashes without staging
  and applies its configured inspection limits. A separate smoke test
  registered the 540 MiB fixture after two matching inspections. Validator
  staging still enforces its 512 MiB limit.
- Item 2 (#63) is `c10ac74` on `codex/c3-lab-measure`. The measured lag changed
  from 5 frames to 1 for the reported regression. Each eligible lag covers
  the same signal-bearing reference window, and the work cap remains.
- Item 3 (#65) is `eab5be9` on `codex/c3-trace-stats`. The partial-clock
  regression now reads 48 kHz and leaves quantum unset.
- Stack tip before these notes and contract updates was `7186055` on
  `codex/c3-lab-contracts`. No dependency changes.

Rust 1.99.1. All branches passed `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets -- -D warnings`, and
`cargo test --workspace --locked` under umask 022 before push.

| Branch | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| `codex/c3-review-fixes` | 238 | 0 | 1 |
| `codex/c3-lab-measure` | 246 | 0 | 1 |
| `codex/c3-validator` | 247 | 0 | 1 |
| `codex/c3-trace-stats` | 255 | 0 | 1 |
| `codex/c3-recall-consent` | 259 | 0 | 1 |
| `codex/c3-recall-timeline` | 262 | 0 | 1 |
| `codex/c3-patch-destinations` | 264 | 0 | 1 |
| `codex/c3-lab-contracts` | 264 | 0 | 1 |

The single ignored test is the existing media fixture that requires FFmpeg
with specific encoders. Nix is unavailable here. Pending: Claude runs
`scripts/check`, Nix lint, and VM validation, and updates the stacked PRs.
Roll back by reverting the affected item on its owning branch and merging
the revert forward. Revert the contract and notes commit on the tip when
rolling back the full pass.

## Prompt 20d — done

Implementation `e3238ca` on `codex/c3-lab-measure` (#63). Merged through `codex/c3-lab-contracts`.

The report compares every viable lag with the longest input prefix that
fits the entire requested range. Two frames let correlation compare shape
across time. Retaining at least half the input's finite signal energy
prevents a low-energy prefix from standing in for the main signal.
The 16 Mi sample-comparison cap remains and rejected a full-range probe
that exceeded it. Ties keep the earliest lag.

The 20b through 20e values used the original captures with `cc9cec2`,
`c10ac74`, `e3238ca`, and `4c6ebcf`. The 20f column uses the same input
fixtures with a full capture where needed. The inadequate-capture
variants retain their short captures.

| Regression | 20b | `c10ac74` | 20d | 20e | 20f |
| --- | --- | --- | --- | --- | --- |
| Silent first frame, lag 17 requested with 25 captured frames | 5 frames | 5 frames | 5 frames | 5 frames | 5 frames |
| Devin's short-tail match | 5 frames, mismatch | 1 frame | 1 frame | 1 frame | 1 frame with capture tail |
| Equal-length 48-frame capture with pure delay | 7 frames | 0 frames, mismatch | 7 frames | 7 frames | 7 frames with capture tail |
| Insufficient coverage, eight-frame capture or four-frame common prefix with too little energy | InvalidGeometry / 7 frames | InvalidGeometry / 0 frames, mismatch | InsufficientCaptureCoverage for both | InsufficientCaptureCoverage for both | `InsufficientCaptureCoverage` for both |
| Equal-length 48-frame capture with gain and mild saturation | 7 frames | 0 frames, mismatch | 7 frames | 7 frames | 7 frames with capture tail |
| 384,000-frame padded fixture, max lag 44 | `ExcessiveCorrelation` | 7 frames | `ExcessiveCorrelation` | 7 frames | 7 frames |
| Five-second fixture over the work cap | `ExcessiveCorrelation` | `ExcessiveCorrelation` | `ExcessiveCorrelation` | `WorkLimitExceeded`, sanity, tail and bypass available | `WorkLimitExceeded`, sanity, tail and bypass available |
| Clipped two-event capture | 6 frames, mismatch | 2 frames | 6 frames, mismatch | `Inconclusive` | 2 frames with capture tail |

The original silent-first fixture captured only 18 frames at the same
requested maximum. Both previous versions reported 5 frames even though
only one common frame fits. The test keeps that configuration and now
expects `InsufficientCaptureCoverage` alongside the adequately captured
case. JSON and CSV expose the outcome. A capture ending before the input
end also records zero observed tail frames.

The measurement test target passed all 11 tests. Rust 1.99.1.
`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
and `cargo test --workspace --locked` passed under umask 022 before each push.

| Branch | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| `codex/c3-lab-measure` | 249 | 0 | 1 |
| `codex/c3-validator` | 250 | 0 | 1 |
| `codex/c3-trace-stats` | 258 | 0 | 1 |
| `codex/c3-recall-consent` | 262 | 0 | 1 |
| `codex/c3-recall-timeline` | 265 | 0 | 1 |
| `codex/c3-patch-destinations` | 267 | 0 | 1 |
| `codex/c3-lab-contracts` | 267 | 0 | 1 |

No dependency changes. The ignored media fixture requires FFmpeg with
specific encoders. Nix is unavailable here. Claude’s `scripts/check`, Nix lint, VM validation
and stacked PR updates remain pending.
Roll back by reverting the implementation on `codex/c3-lab-measure` and
merging the revert forward, then reverting the contract and notes on the tip.

## Prompt 20e — done

Both fixes are on `codex/c3-lab-measure` (#63) and merged through `codex/c3-lab-contracts`.

- `2757abc` trims trailing all-zero frames and reports `WorkLimitExceeded` without losing sanity, tail, or bypass measurements.
- `4c6ebcf` rescores up to four positive candidates and reports `Inconclusive` for closely matched scores.

The 20d table includes the new fixtures, measured against all four
implementations. The two budget regressions failed with
`ExcessiveCorrelation` before the first fix. The clipped fixture returned
six frames and the rescore-budget fixture returned zero frames before the
second fix. The latter spends its entire budget on the common-window
search, so the report now gives `WorkLimitExceeded` when confirmation
requires additional comparisons. JSON and CSV export both new outcomes.
All five 20d scenarios still pass.

The measurement test target passed all 15 tests. Rust 1.99.1.
`cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
and `cargo test --workspace --locked` passed under umask 022 before each push.

| Branch | Passed | Failed | Ignored |
| --- | ---: | ---: | ---: |
| `codex/c3-lab-measure` | 253 | 0 | 1 |
| `codex/c3-validator` | 254 | 0 | 1 |
| `codex/c3-trace-stats` | 262 | 0 | 1 |
| `codex/c3-recall-consent` | 266 | 0 | 1 |
| `codex/c3-recall-timeline` | 269 | 0 | 1 |
| `codex/c3-patch-destinations` | 271 | 0 | 1 |
| `codex/c3-lab-contracts` | 271 | 0 | 1 |

No dependency changes. The ignored media fixture requires FFmpeg with
specific encoders. Nix is unavailable here. Claude’s `scripts/check`,
Nix lint, VM validation, and stacked PR updates remain pending.
Roll back by reverting the affected commits newest first on
`codex/c3-lab-measure` and merging the reverts forward. Revert the contract
and notes commit on the tip when rolling back the full pass.

## Prompt 20f — done (Block G7)

Implementation `e067748` on `codex/c3-lab-measure` (#63), merged forward
through `codex/c3-lab-contracts`. The least-squares fit scores every lag
against the full fixture and derives polarity from the sign of the winning
dot product. Confidence uses the energy of the entire capture. The
sparse search charges every nonzero input sample at every lag to the
16 Mi comparison cap. The source documents the derivation and work bound.

All in-tree `measure()` callers are in
`crates/xyn-plugin-lab/tests/measure.rs`. Its simulated renderer feeds
`max_lag_frames` of silence after the entire fixture so the capture
includes every tested shift. There is no production render caller in
this stack. Equal-length captures with a positive search maximum, and
a capture one frame short of full coverage, report
`InsufficientCaptureCoverage`.

| 20f regression | Observed result |
| --- | --- |
| Nearly constant fixture, 2-frame delay | 2 frames with full coverage. Truncated capture: `InsufficientCaptureCoverage` |
| Clipped transient with trailing silence | 1 frame |
| Clipped transient among four quieter repeated events | 2 frames with full coverage. Original short capture: `InsufficientCaptureCoverage` |
| Gain −1 with 4-frame delay | 4 frames, inverted, confidence 1 in JSON and CSV |
| Period-8 sine with 3-frame delay | 3 frames, normal polarity |
| Exact tie across polarities | `Inconclusive` in JSON and CSV |
| 8,191 nonzero samples across 4,096 lags | `WorkLimitExceeded`, sanity and tail available |
| Unmatched energy beyond the fixture | Confidence falls to 1/√2 when half the capture energy is explained. Below 1e-6, the outcome is `NoMatch` |

A Rust probe against `4c6ebcf` reproduced the three reported wrong lags
of 0, 0 and 16 with the original capture lengths. The padded nearly
constant fixture and padded repeated-event fixture both returned 2 in
that probe. The clipped transient with trailing silence used full
coverage in both versions and changed from 0 to 1.

Rust 1.99.1. All 22 tests in
`cargo test --locked -p xyn-plugin-lab --test measure` passed. Each branch
passed `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets -- -D warnings` and
`cargo test --workspace --locked` under umask 022 before push.

| Branch | Implementation or merge | Passed | Failed | Ignored |
| --- | --- | ---: | ---: | ---: |
| `codex/c3-lab-measure` | `e067748` | 260 | 0 | 1 |
| `codex/c3-validator` | `8897b92` | 261 | 0 | 1 |
| `codex/c3-trace-stats` | `81f6068` | 269 | 0 | 1 |
| `codex/c3-recall-consent` | `fc1b79b` | 273 | 0 | 1 |
| `codex/c3-recall-timeline` | `99d86b2` | 276 | 0 | 1 |
| `codex/c3-patch-destinations` | `13db9e2` | 278 | 0 | 1 |
| `codex/c3-lab-contracts` | `5cbbe13` | 278 | 0 | 1 |

The single ignored media fixture requires FFmpeg with specific encoders.
No dependencies or licenses changed. Nix is unavailable. `scripts/check`
stopped at `nix: command not found`. Claude owns the pending
`scripts/check`, Nix lint, VM validation and stacked draft PR updates.
Architect review is pending.

To roll back, revert `e067748` on `codex/c3-lab-measure`, merge the revert
forward and revert this contract and notes update on the stack tip.

## Prompt 20g — done (Block G8)

Implementation `ce8138c` on `codex/c3-lab-measure` (#63), merged through
`codex/c3-lab-contracts`. `FixtureKind::latency_method()` selects latency
behavior from fixture metadata. `SteadyTone` covers sine and other steady
periodic tones. They report `NotApplicable` with the reason
`periodic fixture` in JSON and CSV. The impulse peak and least-squares
algorithms retain their existing behavior, including the period-8 scoring
test. Sanity, tail and optional bypass measurements run for both new tests.

Both tests recreate the repository's 1 kHz, −18 dBFS, five-second 48 kHz
mono tone with 24-bit PCM quantization and search lags 0–63. The same
assertions failed with the 20f measurement path and passed after adding
the fixture-kind gate.

| 20g regression | Before the gate | After the gate |
| --- | --- | --- |
| 64-frame delay, outside the search range | `Measured(40)` | `NotApplicable`, periodic fixture |
| 11-frame delay, inside the search range | `Measured(11)` | `NotApplicable`, periodic fixture |

The Lab contract documents the fixture classifications. The shared fixture
generator and README still list latency as a sine use. Those files sit
outside this prompt chain's ownership.

Rust 1.99.1. All 24 tests in
`cargo test -p xyn-plugin-lab --locked --test measure` passed. Each branch
passed `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets -- -D warnings` and
`cargo test --workspace --locked` under umask 022 before push.

| Branch | Implementation or merge | Passed | Failed | Ignored |
| --- | --- | ---: | ---: | ---: |
| `codex/c3-lab-measure` | `ce8138c` | 262 | 0 | 1 |
| `codex/c3-validator` | `d488433` | 263 | 0 | 1 |
| `codex/c3-trace-stats` | `34fef63` | 271 | 0 | 1 |
| `codex/c3-recall-consent` | `673fe9b` | 275 | 0 | 1 |
| `codex/c3-recall-timeline` | `c0e8c18` | 278 | 0 | 1 |
| `codex/c3-patch-destinations` | `0ef4a55` | 280 | 0 | 1 |
| `codex/c3-lab-contracts` | `381b12d` | 280 | 0 | 1 |

The single ignored media fixture requires FFmpeg with specific encoders.
No dependencies or licenses changed. Nix is unavailable. `scripts/check`
stopped at `nix: command not found`. Claude owns the pending
`scripts/check`, Nix lint, VM validation and stacked draft PR updates.
Architect review is pending.

To roll back, revert `ce8138c` on `codex/c3-lab-measure`, merge the revert
forward and revert this contract and notes update on the stack tip.

## Prompt 24 — done (Block T, S1)

Implementation `74f1657` on `codex/c3-pid-namespace`, based on
`origin/main` at `7b962f8`. The scanner and validator share a launcher
that enters an unprivileged user namespace and creates a PID namespace
with a trusted PID 1. The supervisor remains in the host PID namespace.
The reaper tracks the worker's real wait status and keeps cleanup and
exec errors on the private launcher protocol. Use the matching launcher
binary when deploying. Namespace creation failures are reported separately
in `sandbox::Report::process_isolation`. At this stage, unavailable
namespaces allow the existing confinement path. Prompt 25 sets the
deployment requirement.

The real namespace test verified cleanup of a long-lived worker descendant
and that the worker could not reach the supervisor with signal 0. A
test-only inherited kernel filter denied namespace creation and verified
`Unavailable { errno: EPERM }` independently of the applied seccomp filter.
The 29 scanner supervisor tests passed.

Rust 1.99.1 under umask 022. `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings`, and
`cargo test --workspace --locked` passed with 468 passed, 0 failed and six
existing FFmpeg-dependent tests ignored. The separately executed helper
subprocess passed and is excluded from the workspace count. The existing Landlock test
reported filesystem enforcement unavailable in Cloud. Nix was unavailable
and `scripts/check` stopped at `nix: command not found`. Claude owns the
target VM checks and draft PR. Architect review remains pending.

The only dependency change enables the existing `nix` 0.30.1 crate's
`sched` feature (MIT). Cargo.lock is unchanged. Roll back by reverting
`74f1657` and this handoff update, then carrying the revert forward.

## Prompt 25 — done (Block T, S2)

Implementation `8bb461c` on `codex/c3-seccomp-required`, stacked on
`codex/c3-pid-namespace` at `ed45dd7`. Scanner and validator workers
require the user and PID namespaces and successful installation of the
network and process-group seccomp filter. I chose to refuse the scan when
process isolation is unavailable as well. The report distinguishes
`Stage::ProcessIsolation` from `Stage::Seccomp`. A refused setup becomes
`Failure::SandboxStage` and queue `StartFailed`, with no plug-in
quarantine or known-good snapshot entry.

An inherited seccomp test policy denied filter installation in the actual
launcher. The regression confirmed `Stage::Seccomp`, empty tool output,
no worker exit status, and no persisted scan entry. The namespace denial
regression also confirmed typed failure before tool execution. The real
namespace lifecycle test and all 30 scanner supervisor tests passed.

Rust 1.99.1 under umask 022. `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings`,
`cargo test --workspace --locked` and `cargo build --workspace --locked`
passed. The workspace had 469 passed, 0 failed and six existing
FFmpeg-dependent tests ignored. The two passing filtered subprocess runs
are excluded from that count. There were no further dependency or license
changes. `scripts/check` and VM validation are pending because Cloud
lacks Nix. Landlock enforcement also requires target verification. Claude
owns the target checks and draft PRs. Architect review remains pending.

Roll back by reverting `8bb461c` and this handoff from the stacked branch.

## Prompt 25a — done

The version 3 launcher and supervisor exchange a private authorization byte before launching the worker. Version 2 refuses the new invocation token. The namespace worker has its own process group, separate from the trusted launcher and reaper group. Exec failures retain both the errno and the worker's actual wait status. All 32 scanner supervisor tests passed. No dependencies changed. Revert the 25a commit and deploy its matching launcher to roll back.

## Prompt 26 — done (Block U)

`codex/c3-live-trace` adds a bounded, supervised monitor with stable graph diffs and stale/restart state. Three focused tests passed, including the synthetic engine-stream replay, child restart and overflow bounds. The crate reuses locked rustix 1.1.4 (Apache-2.0 with LLVM exception, Apache-2.0, or MIT). Claude owns real VM replay and scripts/check. Revert the live Trace commit to roll back.

## Prompt 27 — done (Block U)

`codex/c3-patch-apply` adds exact command previews, ordered application, live observation and reverse rollback of confirmed named edits. Three fake-tool tests passed for dry run/order, rollback and stale/recording refusal. PipeWire CLI operations have no atomic compare-and-swap against concurrent external changes. The adapter checks observed identities and reports uncertain state or rollback failure. No dependency changes. Revert the Patch commit to roll back.

## Prompt 28 — done (Block U)

`codex/c3-live-recall` adds explicit raw f32 capture through pw-record, existing source authorization, immediate child signalling on revoke or clock expiry, and a discontinuity on exit. Three fake-tool tests passed with exact samples, a tested revoke-and-reap budget of 500 ms, a new grant that could not consume stale pipe data, and expiry at the exclusive deadline. The crate reuses locked rustix 1.1.4 (Apache-2.0 with LLVM exception, Apache-2.0, or MIT). Claude owns real PipeWire, Nix and VM checks. Revert the live Recall commit to roll back.

### Block U validation

Rust 1.99.1 with umask 022. Each revision passed
`cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings`
and `cargo test --workspace --locked`.

| Prompt | Implementation | Passed | Failed | Ignored |
| --- | --- | ---: | ---: | ---: |
| 25a | `0f1f968` | 471 | 0 | 6 |
| 26 | `8824e5e` | 474 | 0 | 6 |
| 27 | `c8294b8` | 477 | 0 | 6 |
| 28 | `38f8fb7` | 480 | 0 | 6 |

Filtered helper subprocess runs are excluded. The six existing ignored
tests require FFmpeg. `scripts/check` stops because Nix is unavailable.
The tests used synthetic PipeWire input and fake tools. Claude owns
`scripts/check`, live PipeWire and target VM validation. Architect
review remains pending.

### Block U check against main at `5493094`

Merged `main` into the Trace branch and carried the merge through Patch
and Recall. The Block U implementation matched the original stack after
the merges. Formatting, locked workspace Clippy with warnings denied,
and locked workspace tests passed on every branch.

| Prompt | Merge commit | Passed | Failed | Ignored |
| --- | --- | ---: | ---: | ---: |
| 26 | `25b53a6` | 489 | 0 | 7 |
| 27 | `ff35348` | 492 | 0 | 7 |
| 28 | `6872e98` | 495 | 0 | 7 |

The ignored tests are six FFmpeg-dependent tests and the daemon lifecycle
fixture's subprocess entry point. `scripts/check` still requires Nix.
Live PipeWire and VM validation remain with Claude.

Carried Trace's shared Cargo and Nix fixture commit `9ae8800` through
Patch and Recall. Formatting, focused Trace, Patch and Recall tests, and
final workspace Clippy passed with the shared fixture.

### Block V review fixes

- 25b defers authorization EOF until launcher exit, after draining stderr. A typed setup stage takes precedence. All 33 scanner supervisor tests passed.
- 26a uses private restart test directories and publishes each complete graph batch in wire order. A single read and split reads produced identical diffs.
- 27a drains queued monitor batches within a bound before dispatch, compares route validation inputs separately from observed rates, and expects absence after a confirmed removal. The queued-conflict, incomplete-batch, active-format and replacement tests failed before the fix and passed after it.

## Prompt 29 — done (Block V)

`86c016c` on `codex/c3-plugin-paths` resolves Nix and user search roots,
enforces store boundaries for discovered entry links, inspects LV2
bundles, and publishes a versioned daemon-readable registry. The fake
profile and interrupted-write checks passed. The output keeps explicit
environment overrides ahead of home directories and Nix profiles.

## Prompt 30 — done (Block V)

`2c741ad` on `codex/c3-helper-binaries` exposes the scanner registry
publisher and live Trace JSON Lines helpers. Integration coverage
verified both help paths, complete and partial scans, refused publication
with the previous registry intact, and once and follow graph output.

## Prompt 31 — done (Block V)

The scanner, Trace, Patch and Recall contracts describe the protocol,
failure ordering, live batching and route checks, registry schema,
helper outputs, and remaining VM checks. Claude owns Nix packaging
validation, real-kernel sandbox checks and PipeWire fixture capture.
Daemon registry loading remains with the daemon owner. Chain 4
implementation is complete through 31.

Block V reused locked `tempfile` 3.27.0 (MIT or Apache-2.0) for Trace
tests. No crate versions changed. Roll back prompts by reverting the
relevant implementation on its branch and merging the revert forward.

### Block V validation

On Rust 1.99.1 with umask 022, each revision passed
`cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings` and
`cargo test --workspace --locked`.

| Work | Tested commit | Passed | Failed | Ignored |
| --- | --- | ---: | ---: | ---: |
| 25b, 26a, 27a | `55994d5` | 500 | 0 | 7 |
| 29 | `86c016c` | 502 | 0 | 7 |
| 30 | `2c741ad` | 504 | 0 | 7 |
| 31 | `6780239` | 504 | 0 | 7 |

The seven ignored entries are six FFmpeg-dependent tests and one daemon
subprocess fixture. `scripts/check` stopped because Nix is unavailable.
The VM checks in the contracts remain pending.

## Prompt 32 — done (Block Y)

`34af777` on `codex/c3-review-fixes-4` fixes the Chain 4 reviews.
Each regression failed against the previous behavior and passed with
the fix.

- 25c uses the native Rust fake scanner as a launcher in
  `preauthorization_failure_reports_typed_stage_after_control_eof`. It
  sends control EOF before reporting `Stage::Paths`. The earlier absolute
  `sleep` fixture still failed in the Nix build on draft PR #140. The
  other shell launcher fixture uses shell builtins.
- 29a keeps healthy candidates beside invalid LV2 bundles and charges
  their inspection to the shared scan budget in
  `discovery_keeps_healthy_artifacts_beside_invalid_ones` and
  `lv2_members_count_toward_installation_entry_and_depth_limits`.
- 30a preserves healthy registry entries in
  `scanner_helper_publishes_complete_and_partial_results_and_preserves_refusals`,
  shuts down cleanly in `follow_exits_and_reaps_an_idle_monitor_after_stdout_closes`,
  and preserves ambiguous routing in
  `helper_distinguishes_links_rewired_between_ambiguous_members`.

The original WSL Rust 1.99.1 run with umask 022 passed workspace fmt,
locked Clippy with warnings denied, and locked tests (508 passed, zero
failed, seven ignored). For the fixture follow-up `e89f575`, Windows
workspace fmt passed. WSL could not start the Linux test command
(`Wsl/Service/E_UNEXPECTED`). Draft PR #140 runs the Nix `scripts/check`
gate. Revert `e89f575` to roll back the fixture follow-up. VM checks
remain pending. Trace uses the
`event` feature of its existing rustix dependency (MIT or Apache-2.0).
No dependency version or license changed. Roll back by reverting
`34af777` and merging the revert forward. Architect review is pending.

## Prompt 33 — done (Block Y)

`046f165` on `codex/c3-load-plan` verifies CLAP module identity and returns
the resolved path, class and declared ports. The adapter constructs a
`LoadRegistry` from the installed registry, current search paths and
quarantine state, supplying current installation discovery for Nix
profile targets. Call `load_plan` on the control thread immediately
before each load and `validate_state` before handing the state payload
to the host. Existing scanner manifests without a ports field still
decode.

Draft PR #141 includes the scanner fixture follow-up as `1c9659d` so
the branch can be tested independently of a synthetic PR merge. Windows
workspace fmt passed for the follow-up. WSL could not start the Linux
test command. PR #141 runs the Nix `scripts/check` gate. Revert
`1c9659d` to roll back the fixture follow-up.

Rust 1.99.1 with umask 022 passed workspace fmt, locked Clippy with
warnings denied, and locked tests. 515 passed, zero failed, seven ignored.
No new dependencies or license changes. Real Maolan CLAP loading and
`scripts/check` remain with Claude. Roll back by reverting `046f165`
and merging the revert forward. Architect review is pending.

## Prompt 34 — done (Block Z)

`e4fe3fe` on `codex/c3-input-sources` derives stable mono and stereo recording
inputs with Recall consent requirements. It merges PR #105's branch,
including the CC0-1.0 `daos-smoke` test captures in `cf45787`. Whole
and seven-byte replay produced identical diffs and the same five nodes
and two active Maolan-to-sink links. The diff totals were 11 node adds,
6 removals, 6 changes, 14 link adds and 12 removals. The capture fixture
also confirmed playback and sink monitor ports are excluded from inputs.
Synthetic fixtures exercised mono, stereo pairs, stereo ports, and replug
with changed global IDs.

Rust 1.99.1 with umask 022 passed workspace fmt, locked Clippy with
warnings denied, and locked tests. 524 passed, zero failed, seven ignored.
No dependency changes. The unedited VM fixtures retain their CC0-1.0
dedication and provenance. Live recording inputs and `scripts/check`
remain with Claude. Roll back by reverting `e4fe3fe` and merging the
revert forward. Architect review is pending.

## Prompt 35 — done (Block Z)

`7fd524d` on `codex/c3-chain5-contracts` documents discovery exclusions,
pre-load and state validation, Trace follow-mode cleanup, ambiguous
observations, recording inputs and the VM capture. The scanner and Trace
crate READMEs link to the contracts and test entry points.

Rust 1.99.1 with umask 022 passed `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings` and
`cargo test --workspace --locked`. Relative document links were checked.

| Prompt | Tested commit | Passed | Failed | Ignored |
| --- | --- | ---: | ---: | ---: |
| 32 | `34af777` | 508 | 0 | 7 |
| 33 | `046f165` | 515 | 0 | 7 |
| 34 | `e4fe3fe` | 524 | 0 | 7 |
| 35 | `7fd524d` | 524 | 0 | 7 |

Counts exclude filtered fixture subprocess runs. Six ignored tests depend
on FFmpeg and one is the daemon lifecycle subprocess entry point.
No dependencies or licenses changed in prompt 35. `scripts/check`
stops at the missing Nix executable. Claude owns the deployed CLAP load
and state restore in Maolan and live input discovery and replug checks
on PipeWire. Architect review is pending. Roll back by reverting the
relevant implementation and merging the revert forward.

### Block Z draft handoff on 2026-12-10

- Prompt 34 uses `codex/c3-input-sources` at `ea35fa7`, stacked on prompt
  33. The branch contains the recordings from PR #105, now on `main`.
  [Draft PR #144](https://github.com/xynprize/XYN.OS/pull/144)
- Prompt 35 uses `codex/c3-chain5-contracts`, stacked on prompt 34. The
  fixture README now records the availability of the VM capture consistently.
  [Draft PR #145](https://github.com/xynprize/XYN.OS/pull/145)

The draft CI runs reproduced the failure in
`preauthorization_failure_reports_typed_stage_after_control_eof` from
prompts 32 and 33. The Nix job returned `SandboxSetup` where the fixture
expects `SandboxStage { stage: Paths }`. Address that failure on the
branch that owns the scanner fixture before integrating the stack.
[Prompt 34 CI](https://github.com/xynprize/XYN.OS/actions/runs/48520209422/job/149060688573)
[Prompt 35 initial CI](https://github.com/xynprize/XYN.OS/actions/runs/48520678901/job/149062272417)

### Draft review follow-up, 2026-12-10

The queue in PR #104 still lists Blocks Y and Z as pending. Prompts 32–35
already have completion entries and stacked drafts. The queue ends at prompt
35. This session addressed reviews on those drafts and the earlier drafts in
the same stack.

| Draft | Reviewed branch | WSL regression coverage |
| --- | --- | --- |
| [#101](https://github.com/xynprize/XYN.OS/pull/101) | `codex/c3-live-trace` at `64bfb31` | 3 live Trace tests |
| [#102](https://github.com/xynprize/XYN.OS/pull/102) | `codex/c3-patch-apply` at `f38431f` | 10 live Trace and Patch tests |
| [#103](https://github.com/xynprize/XYN.OS/pull/103) | `codex/c3-live-recall` at `7458461` | 33 scanner supervisor tests on `5a1206d`. The follow-up changes only Trace, whose monitor source matches #102 |
| [#111](https://github.com/xynprize/XYN.OS/pull/111) | `codex/c3-plugin-paths` at `030a5af` | 36 installation and supervisor tests |
| [#112](https://github.com/xynprize/XYN.OS/pull/112) | `codex/c3-helper-binaries` at `009f64e` | 41 scanner and Trace helper, installation, and supervisor tests |
| [#140](https://github.com/xynprize/XYN.OS/pull/140) | `codex/c3-review-fixes-4` at `1cc08e6` | 41 scanner and Trace helper, installation, and supervisor tests. Workspace formatting and Clippy passed |
| [#141](https://github.com/xynprize/XYN.OS/pull/141) | `codex/c3-load-plan` at `9b6796a` | 10 load-plan tests |
| [#144](https://github.com/xynprize/XYN.OS/pull/144) | `codex/c3-input-sources` at `100936a` | 16 live Trace, helper, recording input, and recorded-stream tests |
| [#145](https://github.com/xynprize/XYN.OS/pull/145) | `codex/c3-chain5-contracts` | Rust sources match #144. Workspace formatting and Clippy passed |

Counts exclude the scanner supervisor's two helper subprocess runs. The
tests used Rust 1.99.1 under umask 022. The WSL workspace run on #140
encountered a socket timeout in the CLI integration suite. VM verification
still requires Maolan plug-in load and state restoration and live PipeWire
recording inputs. The WSL account lacks access to `/dev/kvm`.

Trace now reports every completed monitor batch, waits within a bounded
budget before Patch commands, and permits link replacement and expected
sample-rate negotiation. The helper uses signal direction for ambiguous
connections. Idle stdout shutdown is verified on Linux. The scanner
continues past candidate-local failures and preserves the previous registry
when destination staging fails. A native launcher fixture exercises control
EOF and a typed setup failure without relying on shell commands.

The Maolan adapter should call `load_selected` with the Control API's exact
selection, pass the staged path to the host, and hold the plan through
unload. The tests cover source replacement, duplicate UID selection,
stale selections, and configured file limits. The staging policy copies
one CLAP module, so module-relative siblings can affect compatibility.
The fixes reuse the locked workspace dependencies.

To roll back, revert the follow-up commits on the corresponding draft
branches in reverse order. Keep the scanner launcher and supervisor
versions paired for deployment.
