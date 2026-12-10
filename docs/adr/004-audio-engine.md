# ADR 004 — Primary audio engine: Maolan 0.4.29, patched upstream-first

**Status:** Accepted by the founder, 30 Nov 2026 (10:32 PM EST): "arent we going with patched
maolan". Proposed 1 Dec 2026 UTC; the decision was due by 15 Dec 2026
([02 Architecture](../02-architecture.md#engine-selection--rust-first-supersedes-the-earlier-two-engine-shortlist)).

## Context

[02 Architecture](../02-architecture.md) names Maolan as the preferred spike, SoundCraft/Transit as a
related family, Tracktion as the fallback and Sushi as a reference, and sets hard gates and a
December scorecard. What happened since:

- The D04 spike ([spikes/maolan/SPIKE.md](../../spikes/maolan/SPIKE.md), PR #4) ran Maolan 0.4.29
  against the gates. Verdict: no-go as shipped, go as the lead candidate on a pinned engine carrying
  three small patches while they go upstream.
- On 29 Nov 2026 the founder said he leans to Maolan with the spike's patches, partly to contribute
  upstream, and asked for SoundCraft/Transit to be reviewed for design and requirements only, not as
  an engine (PR #34, `docs/research/soundcraft-transit-review.md`).
- Tracktion was not spiked. No other engine was scored. The scorecard therefore has one column.
- On 30 Nov 2026 the founder approved the wiring plan (`docs/agents/wiring-plan.md`, PR #70), which
  builds on this ADR: a real `EngineControl` adapter, the `xynd` daemon and a VM test that makes sound.

Gate evidence (VM and cloud host only; no native timing figure exists):

| Gate | Stock 0.4.29 | With patches | Still to prove |
|---|---|---|---|
| Reproducible pinned build | Pass | Pass | |
| Audio playback | Pass (VM) | Pass (VM) | Through the Control API: `daos-smoke` (this ADR's PR) |
| Render (bounce) | Fail (F4) | Pass (patch A) | |
| MIDI input | Pass (VM, virtual port) | Not run | A real controller |
| MIDI playback and render | Not tested | Not tested | Everything |
| Native VST3 editor and parameter | Fail (F6) | Pass with caveats (patch C) | Parameter list (F7), editor thread (F8), show acknowledgement (F9) |
| State roundtrip | Pass | Pass | |
| Input capture | Partial (F1) | Partial | Alignment on native hardware |
| Restart | Pass | Pass | Device hot-unplug |
| Licence | Pass | Pass | Re-audit at each pin bump |

## Decision

1. **Maolan is the one primary engine**, pinned exactly to `maolan-engine =0.4.29` (and
   `maolan-plugin-host 0.1.3` when plug-ins arrive), by crates.io checksum in a `Cargo.lock`.
   BSD-2-Clause, compatible with AGPL-3.0-or-later Xyn code (ADR 018).
2. **Upstream-first patches.** The spike's three patches stay in `spikes/maolan/patches/` and are
   offered upstream (wiring plan task C5; texts and status in `upstream/maolan/`) before XynOS
   depends on them:
   - A, offline bounce reads clips at random access instead of the real-time rings (F4);
   - B, track creation under JACK (F2);
   - C, Linux VST3 loading and editors in the plug-in host (F6).

   Each patch is applied only when the feature that needs it is wired: A with bounce/render, B with
   JACK, C with plug-ins. The first adapter slice uses none of them and runs stock 0.4.29, so no
   patched engine ships before it is needed. A patched build vendors the pinned crate inside the
   repository; a `[patch]` never points outside it. If upstream takes a patch, the pin moves to the
   release that contains it.
3. **Xyn owns the project; Maolan holds runtime state only** (ADR 008). The adapter maps Xyn IDs to
   engine names (`xyn-<uuid>`), confirms structural changes with a query (F3), holds the state of
   Maolan's toggles (mute, arm), and rebuilds the engine from the Xyn model on restore. Maolan's own
   session files (recordings, peak caches) live in a per-user state directory, never in a project.
4. **The adapter lives outside the main Cargo workspace**, in `engine/maolan/` with its own
   `Cargo.lock`, because Maolan needs ALSA and JACK headers that Codex Cloud does not have. It
   depends on `xyn-control`, `xyn-protocol` and `xyn-model` by path and implements
   `xyn_control::EngineControl`. Nix builds and tests it (`nix build .#xyn-engine-maolan`).
5. **Unsupported means refused.** Every Control API edit or project field the adapter cannot make
   audible is refused with `Unsupported` before the engine is touched, so no client shows a control
   working that the engine ignores (AGENTS.md rule 3). The first slice and its gaps are listed in
   [engine/maolan/README.md](../../engine/maolan/README.md).

### Crash boundary (wiring plan gap G4)

[02 Architecture](../02-architecture.md#processes-data-and-ownership) allows the engine in the
daemon's process only if an ADR explains the crash boundary. Decision: **same process for 0.1;
split the engine into its own process in 0.3**, once the daemon and an engine IPC exist.

Why this is acceptable for 0.1:

- **Plug-ins are already out of process.** Maolan runs CLAP, VST3 and LV2 plug-ins in separate
  `maolan-plugin-host` processes, so the most common crash (a third-party plug-in) does not take
  down the daemon or lose the project.
- **The project is never in the engine.** The session journals every applied edit before it
  answers (prompts 31 and 32), so a daemon crash loses at most the edit in flight. systemd restarts
  the service and the journal is replayed into a fresh engine.
- **An engine that stops answering is contained.** Every request has a 10 s deadline, and a
  request Maolan holds for its audio cycle counts as stuck after 1 s if the engine still answers a
  query (its output device stopped taking audio). A stuck request, a timeout or a lost engine task
  means the engine state is unknown, so the adapter quits that engine, starts a fresh one and
  rebuilds what the old one was last confirmed to hold, stopped; the request fails with an error
  that says so, except a stop, which that achieves. Only if the rebuild fails too are all edits and
  transport refused until a project restore (open, undo, redo, snapshot) restarts Maolan and
  rebuilds it from the model. (Amended 2026-12-01: first seen in the VirtualBox VM, where a stuck
  stop left the engine refusing work until the project was reopened.) A refusal part-way through an
  edit is rolled back, so the engine stays equal to the model. Codex 2's prompt 33 adds the
  `engine.status` route and an explicit restart.
- **Nothing blocks the engine.** The adapter reads Maolan's broadcast channel continuously on its own
  task, because Maolan awaits each send to a client and a client that stops reading would stall the
  engine's control loop.

What it costs: a panic or abort inside Maolan's own code, or a hung audio thread, takes the daemon
with it (systemd restarts it, clients reconnect). Split triggers, any one of which brings the split
forward: an engine crash reproduced in normal use, a need to restart audio without dropping client
connections, or a second engine process for a separate use case (which would need its own ADR).

## Consequences

- Wiring proceeds on Maolan now: the adapter (PR #93, merged with the `xynd` user service and the
  `daos-smoke` VM test), Codex 2's `xyn-daemon` (prompts 31 to
  38), Codex 1's instrument boundary (prompt 43, which reads `maolan-plugin-host` 0.1.3 to choose
  CLAP or LV2) and Codex 3's live PipeWire work.
- The comparison the architecture asked for is incomplete: Tracktion is unspiked and no scorecard
  ranks alternatives. If Maolan fails a hard gate that has no bounded fix by 15 Dec, the fallback is
  a bounded Tracktion spike behind the same `EngineControl` trait, as 02 Architecture says.
- Open items carried by this decision: MIDI playback and render, a real MIDI controller, native
  capture alignment (F1, to be measured with Codex 1's prompt 45 capture offset), VST3 parameter
  metadata (F7), the editor thread (F8) and acknowledgement (F9), NixOS plug-in search paths (F6.5),
  bounce mutating live state (F5), Maolan's internal undo history growing beside Xyn's.
- Rollback: the adapter is one directory (`engine/maolan/`) plus its flake outputs; removing them
  leaves the silent preview service (PR #86) and every client unchanged.
