Effort: medium (block E, prompts 05, 06, 13 and 07)

# 13: Bounded-input property tests (T19)

Branch: `codex/c3-fuzz`, from 06's branch.

T19 asks that oversized and malformed inputs stay bounded. Add proptest suites (proptest is already a test-only dependency; no nightly or cargo-fuzz) for every parser and decoder in the three crates:

- 03's `pw-dump` parser.
- 09's event log reader.
- 06's quarantine and known-good files.
- 12's `moduleinfo.json` reader.
- 02's export inputs.

Each property: no panic, memory stays under the stated limit, and every rejection is a structured error. Keep case counts small enough that `cargo test --workspace --locked` stays fast. Use an env var for a long local run, and document it.

Done when each suite runs in `cargo test`, and a deliberately injected panic in one parser is caught by its suite and then removed.
