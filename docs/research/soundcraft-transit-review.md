# SoundCraft and Transit review: design ideas and DAW requirements for XynOS

Status: proposal (research note). Nothing here changes an accepted requirement; every item below is a
suggestion for the architect and founder to accept, change or drop (AGENTS.md rule 5).
Reviewed: 2026-11-29. References: R55 (SoundCraft) and R56 (Transit) in [11-references.md](../11-references.md);
the candidate-family notes in [02-architecture.md](../02-architecture.md).

## Summary

- **This is a design and requirements review, not an engine review.** The engine direction is Maolan
  with the spike's patches, sent upstream (ADR 004 gate, 2026-12-15). Nothing here argues for swapping it.
- **SoundCraft is a Pro Tools-workflow DAW; Transit is its fork with an Ableton/Logic-style UX.**
  Neither has an FL-style pattern workflow: no step sequencer, no pattern blocks, no channel-rack
  equivalent. The beat-making core that XynOS wants (DAW-01, Compose view) is Xyn's own work either way.
- **What is worth taking is mostly process and architecture, not screens:** one command registry that
  every surface (GUI, keys, CLI, MCP/agent, XynScript) dispatches through; a headless-reach report; an
  audio-health endpoint; non-panicking error values; a design-token file with a drift test; and a
  set of piano-roll, sampler and clip-editing behaviours that fit a trap producer's hands.
- **Both are MIT OR Apache-2.0**, so ideas and, later, specific crates are legally usable. This review
  copied no code or assets. Provenance cautions are listed below; the main one is that SoundCraft
  deliberately mirrors Pro Tools' menu tree and feature vocabulary, which XynOS should not inherit.

## What was reviewed

| Project | Revision inspected | Licence | Stage |
|---|---|---|---|
| [storytold/soundcraft](https://github.com/storytold/soundcraft) | `35dcf1d412b9d33ab8b79b57d24275281dd2265a` (2026-11-29), v0.21.0 | MIT OR Apache-2.0 (workspace `Cargo.toml`, `LICENSE-*`, `NOTICE`) | pre-alpha by its own README |
| [transit-audio/transit](https://github.com/transit-audio/transit) | `be82146289d496fbcbe77644d14b078940104407` (2026-11-29), v0.7.5 | MIT OR Apache-2.0 | alpha by its own README |

Read: README, NOTICE, ATTRIBUTION, AGENTS.md, `docs/architecture.md`, `docs/control-protocol.md`,
`docs/gaps.md` (SoundCraft); README, NOTICE and ADRs 0008, 0019, 0021, 0034, 0041, 0045 (Transit).
Nothing was built or run. Feature claims below are the projects' own documentation, not tested
behaviour; treat them as design references, not evidence (same rule as 02-architecture.md applies
to roadmaps).

## Licence and provenance

| Item | Finding | Consequence for XynOS |
|---|---|---|
| Code licence | MIT OR Apache-2.0, both repos. Compatible with ADR 010 and the repo licence (ADR 018). | Ideas free to use. Any later crate reuse needs a pinned revision, the notice carried, and an entry in `upstream/licenses/`. |
| SoundCraft brand | ArtCraft name, wordmark and logos in `docs/brand/` are trademarks under a separate non-open licence. | Never copy. Not relevant to us anyway. |
| SoundCraft menu catalogue | `crates/engine/catalog/menus.txt` is a 512-line transcription of Pro Tools' menu leaves (it includes entries such as "Window > Pro Tools Search"). Their parity score is measured against it. | **Do not import or reproduce.** It is another vendor's UI wording and the opposite of the FL direction. Our command catalogue is written from our own features. |
| SoundCraft feature names | Uses Avid vocabulary (AudioSuite, Elastic Audio, Memory Locations, Big Counter, Shuffle/Slip/Spot/Grid). Its own agent rules forbid trademarked feature names, so this is a known tension in that repo. | Use our own words. Same applies to FL: see "Naming" below. |
| Clean-room claim | SoundCraft's AGENTS.md requires clean-room work (no copying other products' code, assets or wording; no reading GPL/LGPL/AGPL source; spec-writer and coder separated). Most of the code is agent-written (their gaps estimates are in agent-hours). The claim is policy, not something we can verify. | Fine for borrowing ideas. Before vendoring any crate, do a per-crate provenance read (02-architecture.md already asks for this). |
| Dependencies | SoundCraft pins forks: `storytold/egui` and about twenty `storytold/craft-libs` crates at one rev. | A reused crate would drag the craft-libs pin. Prefer upstream egui/iced; audit craft-libs licences crate by crate before any use. |
| Transit third-party DSP | Macro Oscillator and Texture are Rust ports of Mutable Instruments firmware (MIT, notices in `crates/macro-osc/LICENSE-THIRD-PARTY`); stock effects are Airwindows ports (MIT, ADR 0042); IBM Plex fonts under OFL. Brand icons are the author's, MIT OR Apache-2.0. | Cleanly attributed. A good model for how we record ports. |
| Lineage | Transit is a fork of SoundCraft (Transit ADR 0008: keep the engine, build its own UX). | Count them as one family. Do not treat agreement between them as independent evidence (AGENTS.md rule 8). |

## Fit with the XynOS direction

The founder wants an FL Studio / trap-producer feel: a channel rack, a playlist of patterns and audio,
paint and cut tools, and a clean piano roll. Measured against that:

- SoundCraft's UX (Edit window, Mix window, edit modes, Pro Tools shortcuts) is a tracking/editing
  model. It matches our "Pro Tools editing" principle (01-product.md, principle 2) for Arrange and
  Mixer, not Compose.
- Transit's UX is closer: adaptive grid, clip-internal loops, a pad/slice sampler, scale mode and a
  multi-clip piano roll. Several of these map directly onto a beat workflow.
- Neither offers patterns, step entry on a grid of channels, or a pattern-to-playlist flow. Those are
  the defining FL behaviours and stay Xyn-owned (DAW-01, 03-daw.md "Compose").

## Proposed requirements

Priorities follow 01-product.md. "Source" says which project shows the idea; it is never a code source.
IDs use a temporary `SCR-` prefix so the architect can fold them into existing IDs or reject them.

### Architecture and control plane

| ID | Pri | Proposal | Source | Lands in |
|---|---|---|---|---|
| SCR-01 | P0 | **One command registry.** Every user action is a registered command with a stable id, label, shortcut, parameter schema, `enabled` with a reason, and a run function. Menus, shortcuts, the command palette, XynScript, CLI, control API and any agent bridge all dispatch the same ids. Panels change state only through commands. | SoundCraft architecture, Craft rule 14 | Extends 03-daw.md "one action registry" and `contracts/control-api.md`; `xyn-control`, `xyn-protocol` |
| SCR-02 | P0 | **Programmatic calls never open dialogs** and accept defaults or the current selection; a separate "invoke as if clicked" call exists for UI tests. | SoundCraft control protocol | `contracts/control-api.md` |
| SCR-03 | P0 | **Inspect returns what changed.** A `project.inspect` call returns tracks, clips, patterns, inserts, sends, automation, transport and the current undo label, so a script (or a test) can check its own work. | SoundCraft `session.inspect` | LANG-01, `xyn-control` |
| SCR-04 | P1 | **Headless-reach report.** Generated from the registry: for each command, whether it works without the GUI, and if not, why (needs window, OS, engine gap). Keeps the "everything from the terminal" promise (LANG-01/02) honest. | SoundCraft RFC-0052 parity column | `scripts/`, CI report |
| SCR-05 | P0 | **Audio-health endpoint.** Callbacks, xruns, late callbacks, worst callback load as a share of the buffer period, device, rate and buffer; resettable without a gap. Feeds the status bar CPU/xrun readout and QA evidence. | SoundCraft `audio.health` | AUD-01, AUD-03, 10-verification.md |
| SCR-06 | P0 | **Continuous gestures merge into one undo step** (a fader drag, a velocity paint stroke, a pattern paint stroke). | SoundCraft `execute_merged` | DAW-04, `xyn-model` undo |
| SCR-07 | P0 | **Errors are values, never panics, on bad input.** A malformed project, a bad script call or a hostile file produces a message. Keep a hostile-input test corpus per parser. | Both | `xyn-model`, `xyn-script`, `xyn-protocol` |
| SCR-08 | P0 | **RT-safe logging.** The audio thread never formats or writes a log line; it keeps the first record without allocating, counts the rest, and a control thread writes them. Rotating log file that survives a crash, with a size cap. | SoundCraft `logging.rs` description | Engine adapter (patch upstream to Maolan if it lacks this) |
| SCR-09 | P1 | **Project media health check.** One command lists missing or unloaded media, sample-rate mismatches and clip bounds outside their source, with a suggested fix each. | SoundCraft Session Audio Health | RUNTIME-01 |
| SCR-10 | P1 | **Scoped agent/automation access.** Any agent-facing entry point (MCP or similar) refuses to start without explicit read and write roots and refuses file access outside them. | Craft rule 18 | 09-security-licensing.md, ADR 007 |
| SCR-11 | P1 | **Layering check.** A CI check that nothing below the shell crate depends on the GUI toolkit, so the TUI and graphical shell stay clients of one API. | SoundCraft `xtask layers` | ADR 005, 13-rust-tui.md |

### Audio and engine behaviour (to request or patch upstream in Maolan)

| ID | Pri | Proposal | Source | Note |
|---|---|---|---|---|
| SCR-12 | P0 | **Native JACK client path under PipeWire** with runtime-loaded libjack and the PipeWire quantum shown as the real buffer figure. Audio settings show buffer, period and quantum separately. | Transit ADR 0021 | Our stack is PipeWire (ADR 003); check what Maolan does first; if missing, an upstream patch |
| SCR-13 | P1 | **Low-latency monitoring mode:** while tracking, bypass the longest-latency inserts on armed/monitored paths up to a user limit; never affects export. | Transit | DAW-03; also fits the OS-04 audio presets |
| SCR-14 | P1 | **Monitor-only controls on the master:** mono, dim, reference level, and a live integrated LUFS readout; excluded from bounces. | Transit | Matches 03-daw.md "monitor chain separate" |
| SCR-15 | P1 | **Measured hardware inserts:** a measure button plays a click train and records the round trip for delay compensation. | Transit | After v1 unless cheap |
| SCR-16 | P0 | **Bounce report:** peak, true peak and integrated loudness after every export; warn on clipping, never auto-normalise. | SoundCraft | DAW-02; meters work in PR #25 |
| SCR-17 | P0 | **Loop timing in ticks, not accumulated samples.** A looped one-bar MIDI clip must not drift a fraction of a sample per repeat at tempos where a bar is not a whole number of samples. Add a fixture at, for example, 102.5 BPM / 48 kHz. | Transit ADR 0019 amendment (documented defect) | Shared fixture for the Dec 7–15 comparison |

## Design notes for the FL-style views

These are behaviours, not pixels. The design thread owns the visual system (`docs/design/`, PR #30);
these notes are input for it, written so they do not depend on that PR.

### Channel rack (Compose)

Neither project has one. From our own spec (03-daw.md) plus two transferable ideas:

- **Pads and slices as views of one sampler, not separate instruments** (Transit ADR 0041). Dragging a
  WAV onto the rack makes a sampler channel; the same channel can show a pad grid (per-pad tune,
  reverse, envelope, choke group) or a slice view (transient or grid markers mapped to pads and notes,
  "slice to pattern"). Switching view never changes the sound. This fits chopping loops and 808 kits.
- **Choke groups as a first-class pad property** (open and closed hats, 808 glide cut-offs).
- **Racks as groups with macros** (Transit ADR 0034): layering several instruments under one rack
  channel, with macro knobs mapped to member parameters, is a P1 route to layered 808s and leads
  without a new model object.

### Playlist (Arrange)

- **Adaptive grid with quick keys** for narrower, wider, triplet and snap on/off; modifier to bypass
  snap; Alt/Ctrl-drag copies. (Transit)
- **Clip-internal loops:** drag a handle at a clip's top right to repeat it; dividers show each
  cycle; edits inside apply to all cycles. This is the closest existing behaviour to dragging a
  pattern block out to repeat it. (Transit ADR 0019)
- **Marquee selection in empty lane space,** with add/toggle modifiers and Escape to cancel; move and
  copy drags preview every selected clip at its destination. (Transit)
- **Fades from the clip corners,** drawn as dimmed areas; drag across a junction to crossfade.
  (Both)
- **Loop region on the ruler in its own colour,** drag to create, drag edges to resize, double-click
  to toggle. (Transit)
- **Track heights from tiny to tall,** saved in the project. (Transit ADR 0044)

### Paint and cut tools

SoundCraft exposes a tool palette (smart, select, grab, trim, pencil, zoom, scrub) on function keys,
plus "separate at selection / on grid / at transients". For an FL feel, propose a smaller set with
the same command-registry backing:

| Tool | Behaviour proposal | Note |
|---|---|---|
| Select | marquee and click select | default |
| Paint | click-drag paints repeated notes, steps or pattern blocks at the grid; one undo step per stroke (SCR-06) | the FL-feel essential |
| Cut | click splits a clip or note at the pointer (snapped); drag cuts across several | maps to "separate on grid" |
| Slice at transients | command, not a tool: cut an audio clip at detected transients | from SoundCraft's separate-at-transients |
| Mute | click toggles a clip or note muted without deleting | |
| Erase | right-click as erase in Paint mode | common beat-maker expectation |

### Piano roll

Transit's piano roll is the strongest reference in either project:

- **Several clips open at once,** each in its colour, edited together in one undo step, with a focus
  toggle that dims the others. This is "ghost notes" from other channels, done generally. (DAW-06)
- **Scale mode:** pick root and scale, highlight in-scale rows, fold to scale, move by scale degree;
  live input is never snapped. Scale lists are music theory, not anyone's product. (P1)
- **Quantize with preview:** grid, strength, swing and note-end options, an outlined preview before
  applying, and "repeat last quantize" on one key. (P0 quantize already in 03-daw.md; preview and
  swing are the additions)
- **Velocity lane plus CC lanes** under the notes, each edit one undo step. (Both)
- **Step entry from a MIDI keyboard** at a cursor, with tie and rest keys. (Both)
- **Sub-grid edit modifiers:** a modifier to set length shorter than the grid, another to move without
  snap, a numeric length field in the inspector. (Transit)
- Still Xyn-owned and not shown in either: slides/portamento notes for 808s where the instrument
  supports them (03-daw.md P1), per-note probability and ratchets.

### Visual system process (for the design thread)

- **Tokens as the source of truth with a drift test both ways:** a `tokens.json` (colour, type, space,
  radii, component metrics) mirrored by a Rust tokens module, and a test that fails when a value or a
  name differs. Panel tests assert tokens, not literal colours. A visual migration commit carries no
  behaviour change. (Transit ADR 0045)
- **Accessibility as rules, not aspirations:** keyboard-only operation with no traps, real focus
  movement, every control exposing role, label, state and editability, 4.5:1 text contrast and 3:1
  controls, colour never the only signal. (Craft rule 21) Our 03-daw.md already asks for this; the
  rule list makes it testable.

## Naming

SoundCraft's rule (no other company's trademarked product or feature names; describe it in our own
words) is worth adopting. "Channel Rack", "Playlist" and "Piano roll" are FL Studio's names; "piano
roll" is generic, the other two are Image-Line's. Our docs already use Compose/Arrange and "step rack".
Suggest the shell keeps Xyn names in the UI and uses FL terms only in docs that explain the
inspiration. Final names belong to the design thread and the founder.

## Do not adopt

- SoundCraft's Pro Tools menu catalogue, parity scoring against an incumbent, or Avid vocabulary.
- Video tracks, surround/immersive, notation export, Atmos and AAF/OMF work: outside the music-only
  v1 scope or the April gate.
- SoundCraft's web/WASM build target and its multi-platform packaging matrix: XynOS ships as a NixOS
  image.
- A second engine. If a SoundCraft or Transit crate (for example a sampler or JACK backend) ever looks
  better than writing our own, raise it as a scoped ADR with a licence pin, not as an engine change.

## Upstream-first notes

The founder wants to contribute to open source. Where a proposal above is engine behaviour (SCR-08,
SCR-12, SCR-13, SCR-17), check Maolan first and send missing pieces as small upstream PRs to
`maolan/engine`, in line with the spike plan. Transit's ADRs are well-reasoned public write-ups;
citing them in an upstream Maolan issue is fine; copying their code into Maolan is a licence question
for that project (MIT/Apache into BSD needs the notices carried).

## Open questions for the founder

1. Should the `SCR-` items be folded into 01-product.md and 03-daw.md as new IDs, or kept here as a
   backlog until after the ADR 004 decision on 2026-12-15?
2. Which UI names do you want for the channel rack and playlist (Xyn names, or FL terms in the UI)?
3. Is the pad/slice sampler (Transit's model) the right shape for our drag-a-WAV flow, or do you want
   each dropped sample to stay a simple one-shot channel in v1?
