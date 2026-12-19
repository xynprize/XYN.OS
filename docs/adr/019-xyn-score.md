# ADR 019 — Haskell for the offline score compiler

**Status** — Accepted by the founder, 19 December 2026 (proposed 17 December 2026). Scoped exception to [LANGSYS-01](../01-product.md#rust-first-implementation-requirement-langsys-01-p0).

## Context

The founder's Haskell compiler already represents durations as exact fractions and checks
pattern references before evaluating them. Its tests cover parser round trips, transform
laws and MIDI files. Reusing it preserves those semantics and gives musicians a way to
write and export a whole song without running the studio.

## Decision

Keep the [score language and compiler](../xyn-score.md) in a separate Haskell executable.
The only output needed for playback today is a Standard MIDI File. Rust retains ownership
of the project, daemon, real-time scheduling, audio and input. XynScript keeps control
commands, macros and bindings.

## Consequences

Nix pins a second build toolchain and its dependencies. Only the executable and its runtime
closure belong on the guest. There is no in-process Haskell runtime on an audio thread.
MIDI rounds exact times to ticks. An event interface that preserves fractions would need
its own contract review before the daemon could accept it.
