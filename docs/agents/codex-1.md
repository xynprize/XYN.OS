# Codex 1

Codex 1 owns the XYN OS Control API in `xyn-protocol` and `xyn-control` on `codex/c1-control-api` from `main`. Ethan assigned the MacBook role and approved implementation and testing in Codex Cloud for this session.

- Claude cloud A owns the NixOS flake, PipeWire/musnix, VM tests and CI.
- Claude cloud B owns the Maolan spike on `claude/d04-maolan-spike`.
- Codex 2 and 3 are unassigned.

The agent-memory MCP connection and skill are unavailable in this session. Sync these notes when the connection returns.

## Control API v1 draft

Preserve the existing envelope. Decode command arguments at the session boundary. Use stable IDs and represent device, track, plugin input and sidechain endpoints explicitly. Plugin instances have one owning track. Parameter values are normalized. The engine spike remains independent.

Open questions for review include RXLA parameter ID discovery, bus numbering and the engine's audio-boundary acknowledgment contract.

The draft includes eleven routes and an MCP 2025-06-18 stdio bridge. The native service uses one bounded request/response per Unix connection. The adapter confirms application before the session publishes a new revision. Adapter handoff uses fixed-capacity command and acknowledgment queues from `rtrb` 0.3.6 (MIT option).

Verified on Codex Cloud with Rust 1.99.1. Formatting, Clippy, build and 16 tests passed. Full `scripts/check` needs Nix. No native audio or RXLA plugin was exercised.

PR #3 merged the initial Control API preview. Ethan opened draft PR #5 for Prompt 2 P1.

Effect chain edits retain stable instance IDs and use zero-based processing slots. Bypass preserves instance state and routes. Removal rejects connected plugin inputs and sidechains so clients can explicitly unpatch them first.

## Prompt 2 P1 handoff

- Branch `codex/c1-review-fixes`, draft PR #5. Implementation commit `36425c9`. This notes update follows it.
- Files changed: `crates/xyn-control/src/session.rs`, `project.rs`, `mcp.rs`, `crates/xyn-control/tests/control.rs`, `contracts/control-api.md`, and this note.
- Snapshot validation and the wire response now share the JSON-value conversion. The boundary test checks every accepted edit in the final batch over Unix framing with non-exact 0.1 parameters. The MCP integration test accepts a 128-character multibyte name and rejects 129 characters.
- Rust 1.99.1 in Codex Cloud. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, and `cargo build --workspace --locked --offline` exited 0. `cargo test --workspace --locked --offline` passed 17 tests, with 0 failures.
- Pending: Claude runs `scripts/check`. macOS, production engine, RXLA and VM behavior were unexercised. No engine trait change or new dependency. No new P1 questions. RXLA parameter discovery, bus numbering and the audio-boundary acknowledgment contract remain open.
- Next package: P2 transactions, undo/redo and channel clone. Start it on a separate branch from the latest `main`.

### Chain 01 done

`codex/c1-review-fixes` / PR #5. Implementation `36425c9`, handoff `8fc91e5`. Independently restoring each old behaviour made its regression test fail. Restoring both fixes passed fmt, Clippy and all 17 tests. Pending: Claude runs `scripts/check`. Starting chain 02 on the stacked transactions branch.

### Chain 02 done

`codex/c1-transactions`, implementation `bef7353`. Updated protocol routes, session, project validation, MCP schema, mock tests and contract. Fmt and Clippy exited 0. All 18 locked tests passed. Pending: Claude runs `scripts/check`. The adapter now needs an atomic batch operation. No new dependencies.

### Chain 03 done

`codex/c1-undo-redo`, implementation `8874401`. Added history module, protocol routes, session and MCP changes, mock tests and contract. The adapter now needs atomic snapshot restore. No new dependency. Fmt and Clippy exited 0. All 20 locked tests passed. Pending: Claude runs `scripts/check`.

### Chain 04 done

`codex/c1-clone`, implementation `60fdfe6`. Updated the protocol, project and transaction validation, MCP, T06 mock test and contract. Fmt and Clippy exited 0. All 21 locked tests passed. Pending: Claude runs `scripts/check`. No new dependency or adapter trait method. Paused before 05 per Ethan to change reasoning effort.

### Chain 04a done

- Branch `codex/c1-clone`, draft PR #8. Implementation `d1e097b`. The Prompt 02 and 03 branches keep their existing heads.
- Changed the protocol transaction route, session staging, MCP schema, mock tests and Control API contract. Malformed entries retain their zero-based index. The transaction ID limit counts Unicode scalar values. A gain gesture now requires gain and excludes arming in the MCP schema. A new regression test verifies that a refused undo or redo keeps the transaction history and revision intact.
- Before the fixes, the three review regression tests failed as expected. Afterward, Rust 1.99.1 passed `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, `cargo test --workspace --locked --offline` (24 passed, zero failed), and `cargo build --workspace --locked --offline`.
- No new dependencies or engine trait changes. Pending: Claude runs `scripts/check`. Production engine restore and opaque plugin state are outside the mock verification. Paused before Prompt 05 for Ethan to adjust reasoning effort.

### Chain 05 done

- Branch `codex/c1-persistence`, based on 04a at `1665ed9`. Implementation `ec98769`. Files: the project storage and checkpoint modules, control session, project model, MCP bridge and tests, protocol routes, Control API contract, and Cargo manifest and lockfile.
- Save and open use schema v1 and a host-selected root. The rooted store uses descriptor-relative lookup without symlinks, writes and syncs a same-directory temporary file, then renames and syncs the directory. Open validates the full model, awaits the existing engine restore, and only then replaces the project and clears both history stacks. No engine trait change. This format stores model data. Opaque plugin state remains an adapter concern.
- Rust 1.99.1 in Codex Cloud. Formatting, Clippy with warnings denied, and the locked workspace build exited 0. The locked workspace suite passed 27 tests, zero failed. The suite covers model round-trip, refused restore, corrupt and future-version files, escapes, and interruption after temporary-file sync before rename.
- Dependency: `rustix` 1.1.6 (MIT option) supplies safe Unix filesystem operations. Checked the manifests for locked transitive dependencies `bitflags`, `errno`, `libc`, `linux-raw-sys`, `windows-link`, and `windows-sys`; each offers MIT. No licence changes for XYN-owned code.
- Pending: Claude runs `scripts/check` and opens the stacked draft PR. macOS and real engine restore remain unverified. No new decision needed from Ethan. Roll back by reverting the implementation commit and retaining user project files. Paused after 05 as scoped in this session.

### Chain 06 done

- Branch `codex/c1-patterns`, based on 05 at `392ce4e`. Implementation `82ec1ba`. Updated the project timeline and checkpoint modules, session, MCP, protocol routes, tests and Control API contract.
- Patterns use 960 ticks per quarter note and support 1–256 sixteenth-note steps and up to 64 explicit notes. Clips use a tick or zero-based 4/4 bar. Clips on the same track cannot overlap. Version 1 checkpoints open with empty timeline maps and save as version 2.
- Rust 1.99.1 in Codex Cloud. Formatting, Clippy with warnings denied and the locked build passed. The locked suite passed 29 tests, zero failed. Tests cover undo/redo for each timeline route, overlap and bounds, the two-clip kick model round-trip and version 1 migration.
- No new dependencies or engine trait changes. Playback was outside this model-only package. Pending: Claude runs `scripts/check` and opens the stacked draft PR. Paused before 07 for Ethan to raise reasoning effort.

### Chain 07 done

- Branch `codex/c1-transport`, stacked on 06 at `e011eab`. Implementation `8dd0459`. Updated the protocol and transport types, session, project arm check, MCP tools, mock integration test and contract.
- `EngineControl::transport` acknowledges play, stop, record, seek and tempo before the session reports the result. The preview uses integer tick positions and 20–400 BPM. Transport actions stay outside history, checkpoints and transactions.
- Rust 1.99.1 formatting, Clippy and the locked build passed. All 30 locked tests passed, including refusal, unarmed recording, acknowledged seek position, revision and retry behavior, and undo skipping transport.
- No new dependencies. Pending: Claude runs `scripts/check` and opens the stacked draft PR. Production acknowledgment and audio capture remain unverified.

### Chain 08 done

- Branch `codex/c1-robustness`, stacked on 07 at `64caa38`. Implementation `c8ff2f5`. Updated Unix framing, MCP recovery, response error bounds, mock tests, Cargo manifest and lockfile, and the Control API contract.
- Stable Rust proptest runs 96 sequences covering atomic rejection, cycle prevention, monotonic revisions and undo back to the initial model. The malformed suites cover seven Unix and nine MCP cases, including recovery after oversized input. The three robustness tests ran in 0.09 s in the final workspace suite.
- Rust 1.99.1 formatting, Clippy with warnings denied and the locked build passed. The locked workspace suite passed 33 tests, with zero failures.
- Added `proptest` 1.12.0 as a dev dependency with only its `std` feature enabled. Verified an MIT option in proptest and newly locked dependencies (autocfg, cfg-if, chacha20, core_detect, cpufeatures, getrandom, num-traits, r-efi, rand, rand_core, rand_xorshift, regex-syntax and unarray). No engine trait change in 08.
- Pending: Claude runs `scripts/check` and opens the stacked draft PRs. No native engine behavior or timing was tested. Paused before 09 for Ethan to set xhigh effort.

### Chain 09 done

- Branch `codex/c1-rt-boundary`, stacked on 08 at `582e15f`. Implementation `fa13efc`. Updated the RT queue API, count-instrumented tests, mock Criterion benchmark, Cargo manifest and lockfile, and Control API contract.
- The drain now borrows its callback as `&mut FnMut` so it cannot drop captured resources. The saturation test completes with no peer running and detects no heap allocation or free. The reclamation test passes the endpoints and preallocated callback state back to control and observes both frees there. Reviewed the pinned rtrb push, pop and capacity paths for bounded index and atomic operations.
- Deliberately inserting one heap allocation per processed command made the drain regression fail (2 allocations, 8 bytes). Removing the injection restored the pass. All three RT tests passed in debug and release. Rust 1.99.1 workspace fmt, Clippy with warnings denied and the locked build passed. The full locked suite passed 35 tests, zero failed.
- Dev dependencies `allocation-counter` 0.8.1 and `criterion` 0.8.2 offer MIT. Checked all 35 newly locked manifests. The three ciborium crates declare Apache-2.0 only. The other new packages offer an MIT option. These licences are compatible with AGPL-3.0-or-later.
- Pending: Claude runs `scripts/check` and opens the stacked draft PR. Native scheduling, audio and plugin timing, and production adapter behavior are unverified. No engine trait change or new decision needed. Revert the implementation commit to roll back. Paused before 10.

**Mock-only latency** on Codex Cloud, x86_64 AMD EPYC 9V74, Rust 1.99.1 optimized build. Three consecutive runs of `cargo bench -p xyn-control --bench control_latency --locked --offline`. Each ran Criterion with 30 samples, then timed 10,000 individual JSON gain edits on a 16-track session with prefilled history and receipts. The mock applied and acknowledged through the SPSC inline. These figures omit socket I/O, device and plugin work, thread scheduling and audio-block wait.

| Run | p50 (ms) | p95 (ms) | p99 (ms) |
|---:|---:|---:|---:|
| 1 | 0.014271 | 0.014952 | 0.032629 |
| 2 | 0.014352 | 0.015022 | 0.029314 |
| 3 | 0.014332 | 0.015023 | 0.028843 |

The mock p95 was below the 50 ms guideline in all three runs.

### Chain 10 done

- Branch `codex/c1-manifests`, stacked on 09 at `802c57c`. Implementation `d8db043`. Updated protocol manifest and route types, control catalog and session, MCP, project instance lookup, fixtures, mock tests and the Control API contract.
- Host registration checks schema v1 and exact installed-version compatibility. `fx.setParamValue` validates dB, Hz/kHz, ms/s, percent, ratios, semitones and unitless values against declared bounds and types, then forwards the normalized edit. Linear and logarithmic conversion are supported. Unit errors and out-of-range values leave state unchanged. The route works inside atomic transactions and with normal undo.
- The two CC0-1.0 fixture manifests under `tests/fixtures/manifests` link to canonical JSON beside the consuming Rust tests. Verified the files and a clean isolated Cargo build with the same inputs selected by `rust.nix`. No dependencies, engine trait or Nix files changed.
- Rust 1.99.1 formatting, Clippy with warnings denied, and locked build passed. The locked workspace suite passed 38 tests, including all units, version mismatch, refusal, instance isolation, atomic transaction rollback and an MCP/Unix round trip.
- Pending: Claude runs `scripts/check` and opens the stacked draft PR. Real RXLA behavior remains unverified. Open RXLA questions include the source of the installed version and stable parameter IDs, which conversion curves and quantization real plugins need, and normal/sidechain bus numbering and MCP capability discovery.
- Roll back by reverting the implementation commit. Paused before 11.

### Chain 11 done

- Branch `codex/c1-xynscript-lexer`, stacked on 10 at `4b0983e`. Implementation `a9cb4da`. Added `crates/xyn-script`, lexer golden tests, and the workspace lockfile entry. No external dependencies or engine changes.
- Tokens carry half-open UTF-8 byte spans. The lexer preserves comments and newline tokens and recognizes typed units, compact ratios, compact integer fractions, notes, keys, escapes, keywords and punctuation. Compact fractions remain candidates for contextual interpretation in Prompt 12. Spaced slashes are division punctuation. Leading minus is separate from numeric literals.
- Rust 1.99.1 fmt, Clippy with warnings denied, and the locked build passed. All 41 locked workspace tests passed, including three lexer golden tests.
- Pending: Claude runs `scripts/check` and opens the stacked draft PR. Parser and execution coverage belong to later prompts. Paused before 12.

### Chain 12 done

`codex/c1-xynscript-parser`, implementation `1a328fe`. Added a bounded Pratt parser, positioned AST and golden tests for the documented examples. Compact fractions become durations in duration or length arguments and normal division elsewhere. Spaced slashes always divide. No dependencies or API changes. Rust 1.99.1 formatting, Clippy, build and all 44 locked tests passed. Pending: Claude runs `scripts/check` and opens the stacked draft PR.

### Chain 13 done

- Branch `codex/c1-xynscript-lowering`, stacked on 12 at `a575a11`. Implementation `ba7d4c5`. Added the XynScript planner, mock Control API integration tests, crate dependencies and contract notes. No new third-party packages or engine trait changes.
- The planner consumes an applied snapshot, host-provided channel and plugin bindings, and fresh IDs. It supports insert, FX add/remove/replace, track routing, manifest-based compression, channel clone and exclusions, and quick aliases. Reversible edits become one revision-checked transaction. The planner allows 32 statements and edits and checks a cooperative 250 ms deadline. It performs no script-directed file, network or OS operations.
- `bpm` maps to standalone transport tempo and is rejected in a multi-statement edit script, preserving the existing side-effect boundary. The CLI still needs to supply bindings and fresh IDs. Native playback and real engine behavior are unverified.
- Rust 1.99.1 formatting, Clippy and locked build passed. All 47 locked workspace tests passed. The mock kick-track scenario gives the same project as direct API edits and undoes the whole script in one step. Other tests cover stale snapshots, rollback, missing bindings, and limits.
- Pending: Claude runs `scripts/check` and opens the stacked draft PRs. Roll back by reverting this branch's implementation commit. Paused before 14.

### Chain 14 done

- Codex 2 took over on `codex/c1-xyn-cli`, stacked on 13 at `659d397`. Implementation commit `0840605`. Latest `main` was already an ancestor.
- The new `crates/xyn-cli` binary reads live snapshots and dispatches file or inline scripts through the existing Unix socket. Host-supplied JSON bindings provide channel slots, plugin aliases and optional manifests. The REPL has in-session history, Tab completion, positioned diagnostics, and live undo/redo. The planner now accepts quoted unique track names. No route, engine trait or RT path changed.
- Rust 1.99.1 passed `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, `cargo test --workspace --locked --offline` (49 passed, zero failed), and `cargo build --workspace --locked --offline`. The mock Unix-service integration test verified script dispatch, snapshot readback and undo/redo. A Linux pseudo-terminal check detected raw mode at the prompt and verified original terminal settings after `:quit`, Ctrl-D, Ctrl-C and a recoverable socket error followed by quit.
- Rustyline 17.0.2 declares MIT. Direct use of the already-locked getrandom 0.4.3 uses its MIT option. Reviewed all 19 newly locked transitive packages, including Rustyline itself. The Windows-only clipboard-win and error-code declare Boost Software License 1.0. The remaining additions offer MIT. No Xyn-owned licence changes.
- Pending: Claude runs `scripts/check` and opens the stacked draft PR for architect review. Production engine, native audio and macOS are unverified. Roll back by reverting the implementation commit. The prompt chain ends at 14.

### Chain 15a done

- Branch `codex/c1-xyn-cli`, draft PR #20. Fixes `7c81869`, `311461b`, `d865965`, and `f295dcd` in checkpoint loading, snapshot sizing, transport and XynScript alias resolution.
- All five review regression cases failed against the original code and passed with the fixes. Duplicate checkpoint fields and map keys are rejected before engine restore. The provisional v1 model budget retains 25 additional bytes for migration, and the measured maximum native envelope is bounded by 960 bytes. Transport is null until acknowledgment. Unquoted aliases use ASCII case-insensitive matching.
- Rust 1.99.1 passed `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and `cargo test --workspace --locked` (55 passed, zero failed). The Serde raw JSON feature uses the already-locked serde_json package. The engine trait and frame limit are unchanged.
- Pending: Claude runs scripts/check. Architect review remains pending. Roll back by reverting the four fix commits in reverse order.

### Chain 15b done

- Branch `codex/c1-xyn-cli`, fixes `de850f0` through `e1f2569`. Seven review regressions failed before the fixes. The locked workspace suite passed 60 tests afterward. Formatting and Clippy with warnings denied passed on Rust 1.99.1.
- BigDecimal and its new locked dependencies offer MIT-compatible terms. Pending: Claude runs scripts/check.

### Chain 16 done

- Branch `codex/c1-meter`, based on `main` at `dae105b`. Implementation `1d0e824` in `crates/xyn-meter` and Cargo.lock. Related acceptance targets are DAW-02 (mixer and export) and AUD-01 (real-time audio boundary).
- Interleaved mono/stereo metering at 44.1, 48 and 96 kHz supplies held sample peak, sliding RMS, count at or above full scale, cumulative 4x true peak and momentary, short-term and gated integrated loudness. A single producer publishes via atomic snapshots. EBU histogram mode keeps history bounded.
- Rust 1.99.1 passed workspace fmt, Clippy with warnings denied, locked build and locked tests (22 passed, zero failed). Six new tests cover generated EBU reference conditions, gating, per-channel levels, intersample peaks, snapshot consistency, validation and zero allocations/frees in the callback paths.
- MIT `ebur128` 0.1.11 plus MIT-compatible locked dependencies. No engine integration. Pending: Claude runs scripts/check and opens the draft PR for architect review. Roll back by reverting the implementation commit.

### Chain 17 done

- Branch `codex/c1-media`, stacked on 16 at `1057012`. Implementation `bda14f2` in `crates/xyn-media` and Cargo.lock. Acceptance scope is DAW-01 audio import and the Arrange waveform cache.
- Streams WAV and AIFF PCM, FLAC, MP3 and Ogg Vorbis, reports actual frame length and stream metadata, and rejects invalid input with structured errors. A bounded MP3 header scan detects an incomplete final frame in streams with or without a Xing count. Untagged MP3 cannot declare whether a whole trailing frame is missing.
- SHA-256 keys atomically published caches with min/max pairs per channel at 256, 1024 and 4096 frames, including final partial windows. A cache miss decodes once. The source file's size and timestamps are checked before publishing.
- Rust 1.99.1 passed workspace fmt, Clippy with warnings denied, locked build and locked tests (29 passed, zero failed, one FFmpeg fixture test skipped by default). The separate locked FFmpeg fixture run passed for FLAC, MP3 with and without gapless metadata, and Ogg Vorbis, including truncation cases. The isolated 32 MiB WAV import measured 98,586 bytes of peak heap against a 4 MiB test limit. The generated WAV and AIFF fixtures and all waveform reference comparisons passed.
- Locked dependencies include Symphonia 0.6.1 (MPL-2.0, compatible secondary licences available under section 3.3), sha2 0.10.9 and tempfile 3.27.0 (MIT options). All remaining new locked packages offer a compatible MIT option. FFmpeg generates test fixtures locally.
- Pending: Claude runs scripts/check and opens the stacked draft PR for architect review. Roll back by reverting the implementation commit. Block A ends here.

### Chain 18 done

- Branch `codex/c1-media-export`, stacked on 17. Implementation `492d40e` in xyn-media and Cargo.lock. Streaming Rubato conversion supplies project-rate samples. Atomic WAV export supports 16-bit, 24-bit and float32, with optional digital-silence tail, default TPDF for integer output and a full-scale overage report.
- Rust 1.99.1 passed formatting, Clippy with warnings denied and 33 locked workspace tests. The separate compressed FFmpeg fixture passed. Rubato 0.16.2 and num-integer offer MIT-compatible terms. Pending: Claude runs scripts/check and opens the stacked draft PR.

### Chain 19 done

- Branch `codex/c1-midi-file`, stacked on 18 at `c03dea5`. Implementation `f3fce96` in the independent xyn-midi-file crate and Cargo.lock.
- Imports SMF types 0 and 1 and exports type 1. Per-track notes, tempos and meters use 960 PPQ. Endpoint rounding is nearest with ties up. Overlaps pair FIFO per channel and pitch. Export rejects nested same-key intervals that cannot round-trip under FIFO. The strict Midly parser and file, track and event limits cover invalid and excessive running status.
- Rust 1.99.1 passed formatting, Clippy with warnings denied, locked workspace build, and 37 locked workspace tests. The separate compressed FFmpeg fixture passed. Midly 0.5.3 carries the Unlicense.
- Pending: Claude runs scripts/check and opens the stacked draft PR for architect review. Roll back by reverting the implementation commit. Chain 2 ends here.

### Chain 21 done

- Branch `codex/c1-render`, cut from main and fast-forwarded to `78e39f4` before the implementation commit `6ed380a`. Added `crates/xyn-render` and its workspace lockfile entry. The crate borrows shared decoded PCM through `Arc` and has no runtime dependencies. The already-locked allocation-counter dev dependency offers MIT-compatible terms.
- The T08 reference renders exactly the configured frame count, with fixture samples below full scale and bit-identical output at block sizes 1, 64, 1000 and 8192. The T10 fixture routes an impulse through delays of 0, 64 and 1000 samples. It has zero samples of alignment error and sums to exactly 0.875 in each channel. The renderer includes compensation latency in its configured duration. Automation uses program frames, sends tap the post-insert signal, and default buses pass both channels at unity.
- Rust 1.99.1 on x86-64 Codex Cloud passed `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo build --workspace --locked` and `cargo test --workspace --locked` (156 passed, zero failed, one FFmpeg fixture ignored by default). The run with `--include-ignored` passed all 157 tests. `cargo test -p xyn-render --locked --release` passed all 13 generated renderer fixtures, including zero measured allocations or frees during block processing.
- Pending: Claude runs scripts/check and opens the draft PR for architect review. Live engine, hardware and integrated WAV delivery await their own verification. Roll back by reverting `6ed380a`. Block D ends here.

#### Audio and streaming review

Reproduced the eight prompt 20 findings on the merged block A/B code. Block E owns their fixes.

- A generated untagged VBR MP3 with one second of 48 kHz noise followed by nine seconds of silence contained 418 MPEG frames (481,536 PCM frames). Both import and waveform cache returned 147,456 PCM frames. The fixture used FFmpeg libmp3lame quality 0 with `-write_xing 0`, and ffprobe counted the packets. A synthetic VBRI stream declared 49,536 PCM frames and accepted a copy with the last MPEG frame removed (48,384 PCM frames). Appending a matching ID3v2.4 header/footer caused the frame-extent scan to reject playable audio.
- Float WAV output had a 16-byte format chunk and omitted the fact chunk. At both 16 and 24 bits, default dither lifted 27 of 256 input samples of −1.5 one code above the integer minimum.
- After three seconds of silence and 50 ms of tone at 48 kHz, meter finish reported negative infinity for both momentary and short-term loudness.
- A MIDI loop with a last note ending at tick 2880 and an end-of-track at tick 3840 round-tripped with the end moved to tick 2880. Short tempo and meter payloads were silently accepted.

### Chain 20 done

- Branch `codex/c1-media-fixes`, based on main at `78e39f4`. Eight separate implementation commits from `c762f07` through `1e5efe2` fix MP3 import and waveform length, float WAV framing and clip saturation, final meter windows, and MIDI track duration and metadata validation.
- Every regression failed before its fix and passed afterward. Rust 1.99.1 passed formatting, Clippy with warnings denied, and 149 locked workspace tests. Four FFmpeg-generated cases ran separately and passed. No new dependencies.
- Pending: Claude runs scripts/check and opens the draft PR for architect review.

### Chain 22 done

- Branch `codex/c1-render-export`, stacked on chain 20 with chain 21 merged at `82ae984`. Implementation `a24011c` adds the versioned render plan CLI and verified-descriptor import. The CLI verifies hashes on the opened source, confines source resolution to the plan directory, and streams WAV and pre-quantization meter results. The WAV is atomically published after the report. A clipping rejection publishes the report and keeps the WAV staged for cleanup.
- Output-rate choices are 44.1, 48 and 96 kHz, matching xyn-meter. Rate changes stage float PCM as input to xyn-media's resampler. All dependencies were already locked in the workspace.
- Rust 1.99.1 formatting, Clippy with warnings denied and 167 locked workspace tests passed, including five new generated CLI fixtures. All four separate FFmpeg tests passed. Pending: Claude runs scripts/check and opens the stacked draft PR for architect review.

### Chain 23 done

- Branch `codex/c1-midi-sched`, stacked on chain 22. Implementation `f79be84` adds the independent xyn-midi-sched crate. Exact 960 PPQ conversion retains rational time across tempo/meter segments. Blocks use the caller's buffer, preserve same-sample note-off ordering, and release held notes and hold pedals at transport discontinuities. Insufficient mandatory buffer space allows retry at the same clock position. The new runtime has no third-party dependencies.
- Generation, block-size invariance, roughly 24-hour drift, looping, transport releases, overflows, and zero heap allocation/free passed in all eight optimized scheduler tests. The renderer publication follow-up `ad22b1b` passed six CLI fixture tests and is included via `9194628`.
- Rust 1.99.1 passed workspace formatting, Clippy with warnings denied, and the locked build and test suite (176 passed, zero failed, four FFmpeg cases skipped by default). All four separate FFmpeg cases passed. Pending: Claude runs scripts/check and opens the stacked draft PR for architect review. Roll back the scheduler by reverting `f79be84`. Block E ends here.

### Chain 23a done

- PR #38 on `codex/c1-media-fixes`: `67ab812` invalidates old short waveform caches, and `c3c8fc6` keeps trailing tags outside the MP3 decoder's byte range.
- PR #40 on `codex/c1-render-export`: `9248dce` protects plan and source paths, `22bd290` streams PCM directly into the resampler, and `8f43e9e` defaults the master ID.
- PR #41 on `codex/c1-midi-sched`: `760caaa` clears active keys and pairing on CC 123, `e607f8b` preserves same-sample controller ordering, and `9f3cfcd` credits pending note releases during admission.
- All eight regressions failed before their fixes and passed afterward. Formatting, Clippy with warnings denied, and locked workspace tests passed on all three branches (149 media, 171 render export, 182 MIDI scheduler). All six separate FFmpeg cases and eleven release-mode scheduler tests passed. No new dependencies. Pending: Claude runs scripts/check. Block E2 ends here.

### Chain 24 done

- Branch `codex/c1-test-signals`, implementation `f358c4b`. Added nine generated fixture types, xyn-signal, versioned CC0-1.0 manifests and reproducible SHA-256 verification. Audio uses float WAV with peak-level scaling. MIDI uses ticks, tempo, channel and velocity.
- Rust 1.99.1 formatting and Clippy passed. The locked workspace suite passed 181 tests and skipped four FFmpeg cases by default. All five fixture tests passed in release, including nine golden hashes and a fitted pink-noise slope within −3.0 ± 0.9 dB/octave. Pure-Rust libm uses the already locked MIT-compatible version.
- Pending: Claude runs scripts/check and opens the stacked draft PR.

### Chain 25 done

- Branch `codex/c1-benches`, implementation `21f01c0`. Added four Criterion harnesses using the locked test dependency. The media harness shares the production Rubato kernel setup. Rust 1.99.1 passed formatting, Clippy, 181 locked workspace tests, and `cargo bench --workspace --locked --no-run`. Pending: Claude runs scripts/check and opens the stacked draft PR.

**Cloud-only benchmark run.** Codex Cloud Linux 6.18.57, x86-64 Intel
Xeon Platinum 8573C, five visible logical CPUs, Rust 1.99.1 optimized,
Criterion 0.8.2. Per crate, ran
`cargo bench -p <crate> --locked --bench processing -- --warm-up-time 0.2 --measurement-time 0.5 --sample-size 10 --noplot`.
Values are Criterion point estimates in microseconds per block and
provide cloud comparisons only.

| Workload (48 kHz input) | 64 frames | 256 frames | 1,024 frames |
|---|---:|---:|---:|
| Stereo meter | 7.3816 | 26.647 | 168.46 |
| Stereo resampler to 44.1 kHz | 3.4838 | 12.929 | 51.946 |
| Renderer, one track | 1.8432 | 7.3613 | 31.469 |
| Renderer, 16 tracks | 17.505 | 82.079 | 339.84 |
| Renderer, 64 tracks | 70.226 | 316.29 | 1235.9 |
| MIDI scheduler | 0.076671 | 0.15411 | 0.21734 |

Meter includes periodic loudness updates. Resampling times only the
preallocated planar filter. Renderer tracks use an in-memory source,
gain inserts and delay on alternate tracks, with plan preparation outside
the timing. MIDI schedules a one-beat loop at 120 BPM with one note every
100 samples, alongside its note-off. These runs exclude hardware and
engine integration.

### Chain 26 done

- Branch `codex/c1-contracts`, implementation `1c97f8d`. Documented six built contracts under contracts/ and checked public declarations against the source. Recorded limits, errors, defaults, complexity, thread boundaries, unverified engine and device behavior, and architect integration questions.
- Rust 1.99.1 formatting and Clippy passed. Locked workspace tests passed 181 with zero failures, and four separate FFmpeg cases also passed. Pending: Claude runs scripts/check and opens the stacked draft PR for architect review. Block F ends here.

### Chain 27 done

- PR #40 on `codex/c1-render-export`, `88b93fe`. A rejected render writes a distinct sidecar and preserves the last good WAV and report. Successful exports remove the rejected sidecar under the publication lock.
- PR #41 on `codex/c1-midi-sched`, `9056bad` and `2e3c0a5`. CC 123 before a wrap uses only its controller slot, and cleared prior notes count once toward start admission. `d2f2157` limits the prior-note scan to the first span.
- PR #51 on `codex/c1-test-signals`, `cae0c15` and `27aab5f`. The CLI protects the recipe and can regenerate from its own sidecar. Crate-local float round-trip parsing preserves high-precision recipe values.
- All five items reproduced before their fixes and passed afterward. The five-branch stack merges forward through `codex/c1-benches` and `codex/c1-contracts`. The contracts reflect the shipped publication, streaming, scheduler and recipe behavior.
- Rust 1.99.1 passed formatting, Clippy with warnings denied, 194 locked workspace tests, six separate FFmpeg tests 21 release-mode scheduler and fixture tests, and the workspace benchmark build. Pending: Claude runs scripts/check. Block G ends here.

### Chain 27b done

- PR #40 on `codex/c1-render-export`, `b65ed73`. A bounded marker check under the publication lock limits rejection report replacement and cleanup to verified `xyn-render.rejected` reports. Files without the marker, including earlier unmarked reports, are preserved. Four CLI tests cover clipping conflicts, successful renders that preserve a large unrelated file, replacement and cleanup of marked reports, and symlinks.
- PR #51 on `codex/c1-test-signals`, `0b63f6b`. The CLI reads the opened input handle and checks path collisions for regular files and inputs with canonical paths. A CLI test verifies fixture generation and regeneration from `/dev/stdin`.
- All five new tests reproduced the regressions before their fixes. The fixes were merged forward through `codex/c1-midi-sched`, `codex/c1-test-signals`, `codex/c1-benches` and `codex/c1-contracts`. The render and test-signal contracts record the updated CLI behavior.
- Rust 1.99.1 passed `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and `cargo test --workspace --locked` with 199 passing and six FFmpeg cases ignored. All six passed under `cargo test -p xyn-media --locked -- --ignored`. No dependencies or licenses changed. Pending: Claude runs `scripts/check`. Block G2 ends here.

### Chain 28 done

- DAW-03, branch `codex/c1-take`, implementation `5641535`. Cut from contracts at `3c700e0`. Main at `78e39f4` was already an ancestor. Added the take crate, README and Cargo.lock entry. The SPSC callback drops whole overflowing blocks and reports gaps on the writer timeline. The worker writes float32 or PCM24, checkpoints every two seconds by default, upgrades large takes to RF64 and publishes with an embedded JSON discontinuity chunk.
- The worker locks staging files while live and never overwrites a published name. Salvage repairs the actual PCM extent after a simulated crash, preserves committed float bits and leaves malformed stages for inspection. The sync guarantee excludes frames still queued and time lost to stalled or failed I/O. Verified five-frame float32 and PCM24 RIFF files independently with `xyn-media::decode_file` and FFprobe. The large-file test uses a sparse RF64 extent and checks the 64-bit header fields.
- Rust 1.99.1 formatting, Clippy with warnings denied and 206 locked workspace tests passed. Seven tests were added for this crate. Six existing FFmpeg tests were ignored by the default run. All dependencies were already pinned and offer MIT licensing. Pending for Claude: `scripts/check`, the stacked draft PR and architect review. Registration and engine/device verification remain with their owners. To roll back, drop this branch from the integration stack and keep any take files already recorded.

### Chain 29 done

- DAW-01, branch `codex/c1-sampler`, implementation `5dd1077`. Stacked on prompt 28 at `9fa8901`. Added the sampler crate, README and Cargo.lock entry. The processor renders shared mono or stereo PCM with a preallocated voice pool, sample-accurate MIDI, independent trim and reverse, gated loops, AHDSR, sustain, choke, and declicked replacement. Cubic Hermite is the default and linear is available. Gated loops continue through release. The oldest released voice is stolen first, followed by the oldest started voice.
- Thirteen sampler tests passed. The allocation counter saw zero allocations or deallocations across note, sustain, choke and steal events. A generated 440 Hz tone played an octave up fell within 0.05 Hz of 880 Hz. The tests also verified bit-exact unity reversal on zero-padded trimmed PCM, output equality across block partitions up to 8,192 frames, and an adjacent-sample step at most 0.032 for the generated ±1 steal sequence with a 64-frame ramp.
- Rust 1.99.1 formatting and workspace Clippy with warnings denied passed. The locked workspace suite passed 219 tests with six FFmpeg tests ignored, and all six passed when run separately. All 20 take-writer and sampler tests passed in release mode. There are no sampler runtime dependencies. The allocation counter was already pinned and offers MIT. Pending for Claude: `scripts/check`, the stacked draft PR and architect review. Engine and device integration remain pending. Roll back by dropping this branch from the integration stack. Block H ends here.

### Chain 30 done

- Branch `codex/c1-live-waveform`, implementation `46c34ab`. The take worker publishes a stable prefix of complete waveform points at three zoom levels and writes the normal hash-keyed cache at finish. A cache failure leaves the take available. Float32 and PCM24 cache bytes match a fresh decode. The cache hit made zero decoder calls.
- Formatting, workspace Clippy with warnings denied and 222 locked workspace tests passed with six FFmpeg cases ignored. Pending: Claude runs `scripts/check` and opens the stacked draft PR.

### Chain 31 done

- Branch `codex/c1-slices`, implementation `1c02f30`. Added first-differenced Hann spectral flux, adaptive detection, zero-crossing snap, beat grid and shared gated zones starting at MIDI note 24. Opposite-polarity generated click positions were within one frame and sustained test tones had no onsets. Real-drum tuning remains pending.
- Added rustfft 6.4.1 and three transitive crates offering MIT or Apache-2.0. Formatting, workspace Clippy with warnings denied and 226 locked workspace tests passed with six FFmpeg cases ignored. Pending: Claude runs `scripts/check` and opens the stacked draft PR.

### Chain 32 done

- Branch `codex/c1-render-sampler`, implementation `6b09b96`. Offline sampler tracks share the renderer routing, fades, automation and PDC. MIDI uses the existing 960 PPQ tempo map and precomputed frames. Four generated kicks began on frames 0, 6000, 12000 and 21600 with a mid-plan tempo change. Output bytes matched across tested block sizes from 1 to 8192. A 37-frame instrument insert compensated the parallel audio path. An old schema-v1 plan produced identical WAV and report bytes against the previous binary.
- Formatting, workspace Clippy with warnings denied and 229 locked workspace tests passed with six FFmpeg cases ignored. Pending: Claude runs `scripts/check` and opens the stacked draft PR.

### Chain 33 done

- Branch `codex/c1-render-stems`, implementation `0151a5d`. Added half-open loop ranges at the plan rate, a master-peak threshold/hold/cap tail, and per-output tail length. Range renders process from frame zero and preserve the matched full-render float samples at the plan rate. The generated decaying tone stopped on the expected hold frame across block sizes and honored the cap.
- The mix and selected post-fader track/bus WAVs and reports publish together as one atomic directory. The test stems aligned with the mix at frame 20 and summed within 1e-6 with linear master inserts, gain and pan. Complete independent direct post-fader master inputs form the additive partition. A safe path encoding names other selected taps. Replacement checks bounded ownership reports and WAV hashes. Unmarked legacy output and unrelated files are preserved. Collision, altered-WAV and stem clipping tests preserved every file of the prior bundle. Ordinary WAV/report pairs retain locked WAV-last publication.
- Rust 1.99.1 formatting, workspace Clippy with warnings denied and 236 locked workspace tests passed. All six FFmpeg tests passed separately. No new dependencies in prompts 32 or 33. Pending: Claude runs `scripts/check`, opens the stacked draft PRs, and hands off for architect review. Engine, VM and real-drum verification remain pending. To roll back, drop the affected branch from the integration stack and retain exported files. Block I ends here.

### Chain 34 done

- Branch `codex/c1-click`, implementation `60cb07f`. Prepared bar tempo and meter changes with the existing 960 PPQ tempo map, accented generated click tones and a one-shot block-relative record boundary. Count-in before bar zero extends the initial tempo and meter. The click has its own monitor buffer and is excluded from default bounces.
- Five tests cover exact frame positions, count-in length, bit-identical block partitions, setup errors and zero process allocations. Formatting, workspace Clippy with warnings denied and 241 locked workspace tests passed with six FFmpeg cases ignored. Pending: Claude runs `scripts/check` and opens the stacked draft PR. Engine and device routing are pending.

### Chain 35 done

- Branch `codex/c1-benches-2`, implementation `5ce4e96`. Added four Criterion harnesses covering sampler interpolation and voice count, take drain and checkpoint throughput, live peak accumulation, onset detection and sampler-track render. Criterion remains a locked dev dependency.
- Formatting, workspace Clippy with warnings denied, 241 locked workspace tests and the optimized workspace benchmark build passed. Six FFmpeg cases were ignored in the default run. Pending: Claude runs `scripts/check` and opens the stacked draft PR.

**Codex Cloud benchmark run.** Linux 6.18.57 x86_64, Intel Xeon
Platinum 8573C, five visible logical CPUs, four-CPU cgroup quota,
Rust 1.99.1 optimized and Criterion 0.8.2. Ran each of the four
chain4 harnesses sequentially with
`cargo bench --locked -p <crate> --bench chain4 -- --warm-up-time 0.3 --measurement-time 0.75 --sample-size 10 --noplot`.
All inputs were generated at 48 kHz. Values are Criterion point
estimates on this Cloud machine. Native device latency and deadline
behavior require separate measurement.

| Sampler steady state (µs/block) | 64 frames | 256 frames | 1,024 frames |
|---|---:|---:|---:|
| Hermite / 1 voice | 1.773 | 9.784 | 59.152 |
| Hermite / 8 voices | 14.013 | 52.187 | 208.110 |
| Hermite / 32 voices | 44.199 | 197.800 | 739.630 |
| Linear / 1 voice | 1.123 | 6.710 | 19.719 |
| Linear / 8 voices | 7.956 | 30.488 | 120.800 |
| Linear / 32 voices | 28.130 | 115.960 | 495.650 |

The sampler uses sustained gated loops at fractional pitch. Setup
and the initial MIDI events are outside the timed blocks.

| One second of PCM (ms per job) | 64-frame blocks | 256-frame blocks | 1,024-frame blocks |
|---|---:|---:|---:|
| Take writer, final sync | 3.879 | 3.861 | 3.999 |
| Take writer, 20 ms checkpoints | 26.626 | 31.209 | 32.673 |
| Live stereo peak build | 0.398 | 0.414 | 0.703 |
| Sampler render, 1 instrument track | 7.184 | 7.797 | 5.836 |
| Sampler render, 16 instrument tracks | 102.820 | 103.980 | 105.370 |

Take timing includes callback submissions, worker drain, checkpoint
and final sync, WAV hashing and publication on the Cloud overlay
filesystem. Temp directory creation and writer startup are outside
the timed interval. At 256 frames, throughput was 94.84 MiB/s with
final sync and 11.73 MiB/s with checkpoints every 20 ms of drained PCM. Peaks include live
page allocation and exclude disk-cache publication. Each instrument
renders four held voices with gain inserts and alternating track
delay. Renderer preparation, file export and metering are outside
this measurement.

Mono onset detection processed one minute (2,880,000 frames) in 201.120 ms
with the default window, hop and threshold settings, including FFT setup.

### Chain 36 done

- Branch `codex/c1-contracts-4`, implementation `567edea`, stacked on `codex/c1-benches-2` at `4d28398`. Added recording, sampler and click contracts, updated the renderer contract and media README, and linked the behaviors to named regression tests. Added seven targeted tests for start-time validation, cache failure, fractional interpolation, tail defaults, instrument routing and monitor-only bounce behavior. Existing tests additionally cover waveform page capacity, event backpressure, literal stem IDs and invalid instrument MIDI. No production behavior or dependencies changed in prompt 36.
- Rust 1.99.1 formatting, workspace Clippy with warnings denied and 248 locked workspace tests passed. All six separate FFmpeg tests passed. Verified every named test in the new contract sections against the source. Pending: Claude runs `scripts/check`, opens the stacked draft PRs and hands off for architect review. Device behavior, native timing, real-drum tuning and power-loss validation remain pending. To roll back this prompt, drop its documentation/evidence branch from the stack. Block J and Chain 4 end here.

### Chain 43 format decision

The BSD-2-Clause maolan-plugin-host 0.1.3 crate from crates.io includes a CLAP scanner (src/scan.rs), CLAP runtime dispatch (src/cli.rs and src/host.rs), and Linux CLAP search paths (src/paths.rs). It also includes a Unix LV2 dependency and LV2 scan/run paths. CLAP is the first choice in prompt 43. Clack plugin, host and extensions 0.2.0 use MIT OR Apache-2.0. Use Clack without depending on the Maolan adapter.

### Chain 43 done

- Branch `codex/c1-plugin-boundary`, implementation `0a190ef` from `origin/main` at `7b962f8`. Stable CLAP ID `org.xynos.sampler`. Versioned zone map and hash-verified asset references load on the control thread. An active load requests host reactivation.
- ABI audit: one Clack export macro in `src/ffi.rs:26` (240 lines in the module), zero handwritten production unsafe blocks. Two commented test loader calls in `src/ffi/tests.rs:191` and `:204` (206 lines in the test module). Crate-level unsafe denial is relaxed only for `ffi`. Clack and clap-sys are pinned in Cargo.lock.
- Rust 1.99.1 on arm64 macOS: cargo fmt and strict Clippy for xyn-plugin-wrap, xyn-sampler and xyn-render passed. Locked tests for those crates passed 72/72. Clack loaded the built shared library, matched xyn-render at 1e-6, restored state in a fresh instance, and the linked ABI callback measured zero allocations or deallocations.
- Linux and live Maolan loading are pending. Full workspace tests and Clippy on macOS stop in existing Linux-only landlock and seccompiler dependencies. Nix scripts/check and VM validation are pending.

### Chain 44 done

- Branch `codex/c1-meter-bus`, implementation `8fb7720`, stacked on prompt 43 at `1bf5f84`. MeterBus publishes stereo or mono block peak, RMS and streaming 4× true peak. A track removal clears FIR history and gives the adapter a sequence barrier for slot reuse. No new dependencies.
- Rust 1.99.1 on arm64 macOS: fmt and strict Clippy for xyn-meter, xyn-plugin-wrap, xyn-sampler and xyn-render passed. Locked tests passed 83/83. Four MeterBus tests cover block metrics, invalid inputs, sequence barriers, no torn frames across 32,768 publications, and progress with a stalled consumer and zero producer allocations and deallocations.
- Criterion group `cloud-only/meter-bus-stereo-48000` ran locally as a benchmark smoke check. Local arm64 macOS estimates were 10.161 µs at 64 frames, 19.957 µs at 128, and 159.35 µs at 1024. Cloud timing remains pending. Full-workspace Mac Clippy/tests stopped in existing Linux-only landlock and seccompiler. Nix and VM checks remain pending.
- Block Q stops after 44.

### Chain 45 done

- Branch `codex/c1-take-import`, implementation `0194d00` from `f8157cc`. RIFF PCM/Float32 take import checks armed metadata, hashes and builds the existing waveform cache, and returns `asset.register` and `audioClip.place` in transaction order. `clip.place` is the pattern-only route in the current protocol. No route or engine trait change.
- Engine WAV salvage repairs only copies with identifiable whole frames, verifies existing recovery files for idempotence, and reports ambiguous headers. The signed capture placement correction defaults to zero. The Maolan F1 VM observation and adapter responsibility are in the take contract.
- macOS Rust 1.99.1 fmt and strict Clippy for xyn-take/xyn-media passed. Locked focused tests passed 35/35 (6 existing ignored), using canonical `TMPDIR=/private/tmp` for an existing path comparison. The three new fixtures include an applied mock-session transaction. Workspace Clippy/tests fail in existing Linux-only landlock/seccompiler dependencies on macOS. Nix and live Maolan validation remain pending.

### Prompt 37 done

- `codex/c1-input-modes` at `233a25a`, cut directly from
  `origin/main` at `8867895`. Added `crates/xyn-input` with physical
  Linux key codes, prevalidated dense maps, reserved chords, focus
  overrides, configurable mode toggles and release/repeat handling.
  The shell owns the indicator and action registry.
- On arm64 macOS, formatting and strict focused Clippy passed.
  Seven locked tests passed, including the randomized focus and
  release check. Checked all 119 named keys against the Linux UAPI
  header. Proptest is a previously locked development dependency.
  [Draft #115](https://github.com/xynprize/XYN.OS/pull/115)

### Prompt 38 done

- `codex/c1-input-piano` head `48e0c59`, implementation `399d124`, stacked on
  `233a25a`. Added 64-bit evdev record reading and a fixture source.
  Piano owns the descriptor only while focused and closes it before
  reporting an exit. The input side preserves each pressed pitch
  across octave changes and publishes releases before reporting mode
  changes or reader faults.
- The audio endpoint rounds monotonic nanoseconds to frames. It uses
  a preallocated overwrite ring for pending note-ons and locked rtrb
  0.3.6 (MIT OR Apache-2.0) for reserved note-offs. Release pressure
  can temporarily refuse new onsets. The locked rustix version has
  no safe evdev clock ioctl, so the backend converts realtime event
  timestamps using a bracketed monotonic clock sample.
- On arm64 macOS, formatting, strict focused Clippy and 20 locked tests
  passed. Tests cover an fd backed by generated bytes, zero reads
  during Typing, typed permission denial, every piano exit, sample
  placement at 44.1, 48 and 96 kHz across 32/64/128/1024 frames, no
  callback allocations or deallocations, and concurrent overflow.
  Repeated the concurrent overwrite test 12 more times.
- Full-workspace tests and Clippy were attempted for both prompts.
  Linux-only landlock and seccompiler fail to build on macOS.
  Pending with Claude: run `scripts/check` on Linux, then test the
  approved evdev permissions and focus/readiness behavior in the VM.
  Confirm that the audio adapter uses the same monotonic clock epoch
  and that leaving Piano releases notes in the live instrument.
  No live device was opened in this block.
  [Draft #116](https://github.com/xynprize/XYN.OS/pull/116)
- Block K stops here. To roll back Piano, drop the second branch from
  the stack. The input-mode branch is independent of the audio chain.

### Prompt 39 done

- `codex/c1-input-keymaps` head `100da18`, implementation `7f58e38`, stacked on
  `48e0c59` with `origin/main` at `59cd516` merged in. XynOS, FL
  Studio and Pro Tools TOMLs use source comments. XynOS and FL bind
  Space and F5–F9 in Studio, and Ctrl+S through a shell save action
  that can supply a path. Users can override or unbind one chord at
  a time. Switching maps releases sounding notes before installing
  the new map.
- `toml` 0.9.12 is MIT OR Apache-2.0. Formatting, strict focused
  Clippy and 26 locked tests passed on arm64 macOS. Fixtures cover
  preset gaps, TOML round trips, source comments, overrides, diagnostic
  locations, the FL resolver, Typing and a held-note map swap.
- The catalogue below is a test fixture. The shell must supply a real
  action registry before the shortcuts can control XynOS.

| Presets | Targets missing from the fixture catalog |
|---|---|
| XynOS, FL Studio | `view:tool.` draw, paint, delete, slice, select, zoom, playback |
| Pro Tools | `view:edit.` trim-start, trim-end, fade, fade-in, fade-out, separate, duplicate, copy, cut, paste, zoom-in, zoom-out, zoom-toggle |
| Pro Tools | `view:edit-mode.` shuffle, slip, spot, grid |
| Pro Tools | `view:tool.` zoom, trim, select, grab, scrub, pencil, plus `view:edit-mix.toggle` |

`Ctrl+Space` follows the requested Pro Tools preset mapping and is marked
unverified in the file. The target IDs are proposals for the shell
session and prompt 41. No Control API routes were added.
The earlier macOS workspace run stopped at Linux-only dependencies.
The Linux CI run for [draft #117](https://github.com/xynprize/XYN.OS/pull/117)
passed `scripts/check` at this head. Live shell verification is pending.

### Prompt 40 done

- `codex/c1-input-macros` head `db7ffd2`, implementation `8cb3a62`, from prompt 39 at
  `100da18`. Script and macro bindings resolve to sandboxed XynScript
  names. The script runner pins the host's directory, rejects paths and
  symlink files, and caps reads at 64 KiB. It caches unchanged source
  and can reuse a plan with no generated IDs in an identical context.
  Plans needing fresh IDs or a new snapshot lower again through the
  read-only XynScript API.
- The recorder verifies its actions against the pre-recording snapshot.
  It emits supported gain, FX, routing, bus, marker, meter, loop and
  standalone transport operations. It rejects unsupported or lossy
  actions, records nothing in Typing, and stops on the 32-step or
  two-minute limits. The verified script and the user TOML each publish
  atomically. Explicit overwrite is required for a preexisting script.
- Formatting and strict focused Clippy passed on arm64 macOS, with all
  34 focused tests passing, including an injected partial-write failure.
  Workspace builds hit Linux-only landlock/seccompiler.
  `toml_edit` 0.20.7 is MIT OR Apache-2.0 and preserves keymap comments.
- Daemon dispatch, the live registry and VM checks remain for the adapter
  owners. [Draft #148](https://github.com/xynprize/XYN.OS/pull/148)
- Prompt 47a was completed on the separate `codex/c1-click-fixes` branch
  at `9961fb5`. [Draft #147](https://github.com/xynprize/XYN.OS/pull/147)

### Prompt 41 review follow-up (2026-12-10)

- [Draft #143](https://github.com/xynprize/XYN.OS/pull/143), branch
  `codex/c1-input-contract`, review fix `1fdfc82`. The replay example
  drains full batches at the same block timestamp until the block is
  empty. Its 66-event regression puts both disconnect note-offs at
  frame 12. The original head moves those note-offs to the next block.
- `PianoInput` now reports the number of distinct pitches released on
  transitions, reader failures and keymap replacement. Tests cover each
  exit path and two physical keys sharing one pitch.
- The Control API proposal specifies a durable authenticated shell
  attachment, explicit subscription opt-in for new event kinds, and the
  shortcut binding flow after macro save. Daemon and shell adoption pass
  to their owners.
- On WSL Ubuntu with Rust 1.99.1, `cargo fmt --all --check`, strict locked
  all-target workspace Clippy, 38 focused input tests and fixture replay
  passed. `cargo test --workspace --locked --offline` stopped on an
  `xyn-cli` Unix socket timeout. Its isolated test reproduces the same
  error on the original PR head `1934e06`. The WSL Nix daemon refused
  connections from `nix develop` and `scripts/check`.

### Prompt 41 done

- `codex/c1-input-contract` head `b363b3a`, implementation `b00aa0c`,
  stacked on prompt 40 at `db7ffd2`. The review fix `1fdfc82` preserves
  all 66 events in the dense replay fixture and exposes release counts.
  The contract proposes routes, capabilities, opt-in events, authenticated
  shell attachment and macro binding. It lists all 37 preset view actions
  and the fixture-catalog gaps. The Control API and shell teams own adoption.
- The `replay` example feeds generated shell events and raw key records to
  `PianoInput` and drains its `LiveNotes` consumer. The fixture produces note
  60 at frame 6, its Typing-triggered release at frame 12, note 62 at frame 8
  of the next block and its disconnect-triggered release at frame 16.
- WSL Ubuntu, Rust 1.99.1. `nix develop -c cargo test -p xyn-input --locked
  --all-targets` passed 36 tests, including the two replay tests. The 37 view
  IDs match the shipped presets and all three proposed event examples parse
  as JSON. `cargo fmt --all --check` and `cargo clippy --workspace
  --all-targets --locked -- -D warnings` passed. At the draft handoff,
  `cargo test --workspace --locked` and `scripts/check` were still running
  on the shared WSL host. VM, device permission and live shell/engine
  validation are pending.
- Draft [#143](https://github.com/xynprize/XYN.OS/pull/143) at `1934e06`
  passed the GitHub Actions `check`, `engine-maolan` and `shell-look` jobs.
  [CI run](https://github.com/xynprize/XYN.OS/actions/runs/48478812771)
- At review head `b363b3a`, WSL passed formatting, all 38 focused tests
  (`cargo +1.99.1 test --offline --locked -p xyn-input --all-targets`),
  and the replay command. The pinned-shell Cargo test timed out locally.
  [Review head CI](https://github.com/xynprize/XYN.OS/actions/runs/48634673759)

### Prompt 42 done

- `codex/c1-input-benches` implementation `aa752a1`, stacked on prompt 41
  at `1934e06`. The harness exercises the production input path. Criterion
  0.8.2 was already locked and is added only as a development dependency.
  The README covers keyboard layers, keymaps, scripts and macros, raw input
  privacy, fixture replay and integration responsibilities.
  [Draft #146](https://github.com/xynprize/XYN.OS/pull/146)
- WSL passed `cargo fmt --all --check`, 36 focused tests and 10
  benchmark smoke cases (`cargo +1.99.1 test --offline --locked -p
  xyn-input --all-targets`). Local `scripts/check` timed out during
  flake evaluation on both drafts. The PR checks show the separate
  Linux CI results. VM and live keyboard checks are pending.

#### WSL benchmark measurements

Ubuntu in WSL2 (kernel `6.6.87.2-microsoft-standard-WSL2`), AMD Ryzen 7 9700X,
16 visible logical CPUs, Rust 1.99.1 optimized, Criterion 0.8.2. Ran
`cargo +1.99.1 bench --offline --locked -p xyn-input --bench keyboard -- --warm-up-time 0.5 --measurement-time 1 --sample-size 20 --noplot`.
All ten synthetic cases completed. These are point estimates from this
shared WSL host. Device-to-audio latency requires a separate hardware test.

The resolved Studio press/release pair took 13.17 ns. Preset load took
37.27 µs for XynOS, 37.35 µs for FL Studio and 52.32 µs for Pro Tools.

| Timed drain at 48 kHz | 0 events | 8 events | 128 events |
| --- | ---: | ---: | ---: |
| 64 frames | 20.18 ns | 67.45 ns | 721.07 ns |
| 1,024 frames | 21.30 ns | 61.99 ns | 729.59 ns |

Queue refill runs outside the measured interval, with all events generated
in memory. Each drain has an individual timer measurement, which contributes
to the empty-block result.

#### Input integration decisions

- Ethan and the OS owner choose which keyboard is authorized for raw input
  and how the NixOS session gets access only to the approved device.
- The Control API and shell owners review the proposed routes and view action
  IDs, including how the daemon authenticates the shell's focus reports and
  which preset gaps it can resolve. The engine owner confirms the shared
  monotonic clock and note-off delivery to the live sampler.
- The desktop reservations and Piano modifier fixes from prompt 40a
  ([draft #149](https://github.com/xynprize/XYN.OS/pull/149)) now enter
  the stack through #115 (`7e3f894`) and #116 (`1e4ba1b`). Both reach
  prompts 41 and 42 through #148. No separate code integration is needed.

Block M ends here. Prompts 37 to 42 have draft PRs and verification records.
