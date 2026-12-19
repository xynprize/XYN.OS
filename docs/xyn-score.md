# xyn-score — songs and patterns

Write a finite score in a text file, inspect its notes and export a MIDI file.
Run these commands from the repository root.

```sh
nix build .#xyn-score
song=packages/xyn-score/examples/01-arpeggio.xyn
result/bin/xyn-score events "$song"
result/bin/xyn-score build "$song" -o /tmp/arpeggio.mid
```

See the [language reference](../packages/xyn-score/LANGUAGE.md) and
[three scores](../packages/xyn-score/examples/). XynScript files can also use
`.xyn`. Choose the compiler explicitly. [XynScript](04-xynscript.md) handles
studio commands, macros and key bindings. Running the score compiler never changes a project.

## Compiler and playback

[ADR 019](adr/019-xyn-score.md) keeps the compiler in Haskell. Megaparsec builds a
typed syntax tree with source locations. A separate checker resolves references,
rejects cycles and validates ranges. The pure evaluator computes note times as
rational fractions of a whole note. The `events` command prints them as text.
For `build`, zmidi-core writes a Type 1 Standard MIDI File at 480 ticks per quarter note.

Rust owns input, the daemon, scheduling and real-time audio. A proposed next step
is a JSON event stream with numerator and denominator pairs for times, tempo and
track metadata. OSC could carry live events later. Any daemon consumer needs a
reviewed contract and validation outside the audio callback. There is no new IPC here.

## Packaging

The Nix build runs the Cabal tests, including MIDI round trips and golden event lists
for all three examples. The development shell includes GHC and Cabal.
The VirtualBox development image enables `xyn.apps.score` by default. Set it to
`false` to omit the compiler. Other hosts leave it off.

## Decisions for v1

| Question | Recommended default |
|---|---|
| Finite songs or endless live loops? | Keep finite scores so each export has a defined end. |
| MIDI or a richer event stream? | Export MIDI now. Add JSON next to preserve exact time. |
| Tempo changes? | Keep one global tempo, 120 BPM when omitted. |
| How does `every N` count? | Keep the nearest enclosing repeat's one-based iteration. Outside a repeat the index is 1. |
| How does `reverse` treat unequal parallel parts? | Reflect all events over the longest branch. A quarter note against a whole note starts at 3/4 after reversal. |
| Native instruments, automation and microtonality? | Keep MIDI notes, velocities, channels and programs for v1. Revisit richer controls with the event contract. |
