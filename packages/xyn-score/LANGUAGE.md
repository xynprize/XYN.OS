# `xyn-score` Language Specification

`xyn-score` is a small, statically checked pattern and score DSL that compiles plain-text musical programs to timed note-event lists and Standard MIDI Files (SMF Type 1). It is designed as a declarative front-end for Xyn OS: the Haskell compiler parses, validates, and evaluates musical structure into deterministic event data, leaving real-time audio synthesis and playback to a Rust engine.

---

## Lexical Conventions

- **Comments**: Line comments begin with `--` and run to the end of the line.
- **Whitespace**: Spaces, tabs, and newlines separate tokens.
- **Identifiers**: Pattern names match `[A-Za-z_][A-Za-z0-9_]*` and cannot be reserved keywords (`tempo`, `pattern`, `track`, `channel`, `program`, `par`, `repeat`, `transpose`, `reverse`, `every`, `velocity`).
- **Strings**: Double-quoted text literals (`"lead"`), supporting `\"`, `\\`, `\n`, `\r`, `\t`, and `\u{...}` escapes.
- **Integers**: Optional `+` or `-` sign followed by decimal digits (e.g. `120`, `+7`, `-12`).

---

## Program Structure

A `.xyn` file consists of zero or more top-level declarations in any order:

```text
tempo <bpm>
pattern <name> = <expr>
track "<label>" [channel <1..16>] [program <0..127>] <expr>
```

- **`tempo <bpm>`**: Sets the global tempo in quarter-note beats per minute (must be `> 0`; defaults to `120` BPM if omitted; at most one `tempo` declaration is permitted).
- **`pattern <name> = <expr>`**: Defines a reusable named pattern. Pattern names must be unique and non-cyclic (mutually recursive references are rejected by the semantic checker). Forward references are allowed.
- **`track "<label>" ... <expr>`**: Declares an independent parallel MIDI track. Optional `channel` selects MIDI channel `1..16` (defaults to `1`, specify `10` for GM percussion); optional `program` emits a General MIDI Program Change (`0..127`).

---

## Musical Primitives & Expressions

All durations are expressed as exact **rational fractions of a whole note**:
- `1` or `1/1` — whole note (4 quarter-note beats)
- `1/2` — half note (2 beats)
- `1/4` — quarter note (1 beat)
- `1/8` — eighth note (1/2 beat)
- `3/8` — dotted quarter note (1.5 beats)
- `1/12` — eighth-note triplet (1/3 beat)

### 1. Notes
```text
<Letter>[#|b]<Octave>:<num>[/<den>]
```
- `<Letter>` is `A`..`G`.
- Optional accidental `#` (sharp) or `b` (flat).
- `<Octave>` follows scientific pitch notation (`C4` = MIDI note `60`, `A4` = `69`). Checker requires MIDI note numbers in `0..127`.
- Duration numerator and denominator must both be positive integers.

Examples: `C4:1/4`, `F#3:1/8`, `Bb4:3/8`, `C-1:1`.

### 2. Rests
```text
~:<num>[/<den>]
```
Advances time by the given duration without emitting note events.

Example: `~:1/4`, `~:1/8`.

### 3. Chords
```text
[<pitch> ...]:<num>[/<den>]
```
Plays one or more pitches simultaneously for the specified duration.

Example: `[C4 E4 G4]:1/2`, `[A3 C4 E4 G4]:1/4`.

### 4. Named Pattern References
```text
@<name>
```
Expands the named pattern in place. Undefined or cyclic pattern references are caught by the checker.

### 5. Sequential Blocks
```text
{ <expr> ... }
```
Evaluates enclosed expressions one after another in time. Total duration is the sum of the constituent durations.

### 6. Parallel Layering (`par`)
```text
par { <expr>* | <expr>* | ... }
```
Layers multiple sequential branches simultaneously starting at the same time offset. The total duration of `par` is the maximum duration of its branches.

### 7. Repeats
```text
repeat <count> <expr>
```
Repeats `<expr>` sequentially `<count>` times (`count >= 1`). Tracks a 1-based iteration index (`1..count`) for nested `every` transforms.

### 8. Transforms
- **`transpose <semitones> <expr>`**: Shifts all pitches inside `<expr>` by `<semitones>` (e.g. `+12`, `-7`). Preserves timing and total duration; `transpose 0` is the identity.
- **`reverse <expr>`**: Reverses `<expr>` in time across its total duration `[0, D)`. Each event `[s, s + d)` maps to `[D - (s + d), D - s)`. Applying `reverse` twice is the identity.
- **`every <N> (<transform>) <expr>`**: Applies `<transform>` (either `transpose <k>` or `reverse`) whenever the current enclosing `repeat` iteration `i` satisfies `i mod N == 0` (`N >= 1`). Outside any `repeat`, `i = 1`.
- **`velocity <0..127> <expr>`**: Sets the MIDI velocity for notes inside `<expr>` (default velocity is `96`).

---

## Semantic Checks

After parsing, a dedicated checker pass validates:
1. At most one `tempo` declaration, with `bpm > 0`.
2. At least one `track` declaration.
3. No duplicate `pattern` names, no undefined `@name` references, and no cyclic pattern definitions.
4. Positive rational durations (`num > 0`, `den > 0`).
5. Literal note pitches map to valid MIDI notes `0..127`.
6. Positive `repeat` counts (`>= 1`) and positive `every` periods (`>= 1`).
7. Valid MIDI channel (`1..16`), program (`0..127`), and velocity (`0..127`) values.

---

## Example Programs

### Example 1: Arpeggio & Walking Bass (`examples/01-arpeggio.xyn`)

```xyn
-- Example 1: Arpeggio & Bassline
tempo 120

pattern motif = {
  C4:1/8 E4:1/8 G4:1/8 B4:1/8
  C5:1/8 B4:1/8 G4:1/8 E4:1/8
}

pattern bass = {
  C2:1/2 G2:1/2
}

track "lead" channel 1 program 81 {
  repeat 4 {
    every 4 (transpose +12) { @motif }
  }
}

track "bass" channel 2 program 38 {
  repeat 2 {
    @bass
    transpose -2 { @bass }
  }
}
```

### Example 2: Jazz Chords, Layering & Retrograde (`examples/02-chords-and-layers.xyn`)

```xyn
-- Example 2: Layered Chords & Reversed Echo
tempo 96

pattern progression = {
  [C4 E4 G4 B4]:1/2
  [A3 C4 E4 G4]:1/2
  [F3 A3 C4 E4]:1/2
  [G3 B3 D4 F4]:1/2
}

pattern fill = {
  E5:1/8 D5:1/8 C5:1/8 B4:1/8
  ~:1/8 G4:1/8 A4:1/8 B4:1/8
}

track "keys" channel 1 program 4 {
  par {
    velocity 72 {
      repeat 2 { @progression }
    }
    |
    velocity 104 {
      repeat 4 {
        every 2 (reverse) { @fill }
      }
    }
  }
}

track "sub" channel 2 program 33 {
  velocity 88 {
    repeat 2 {
      C2:1/2 A1:1/2 F1:1/2 G1:1/2
    }
  }
}
```

### Example 3: Polyrhythmic Triplets & Drums (`examples/03-polyrhythm.xyn`)

```xyn
-- Example 3: Triplets vs Sixteenths & GM Percussion
tempo 132

pattern bell = {
  C5:1/12 E5:1/12 G5:1/12
}

pattern groove = {
  repeat 4 {
    every 4 (transpose +7) { @bell }
  }
}

track "bells" channel 1 program 14 {
  par {
    velocity 96 { repeat 2 { @groove } }
    |
    velocity 70 {
      reverse { transpose -12 { repeat 2 { @groove } } }
    }
  }
}

track "drums" channel 10 {
  par {
    velocity 110 {
      repeat 4 {
        C2:1/4 ~:1/4
      }
    }
    |
    velocity 100 {
      repeat 4 {
        ~:1/4 D2:1/4
      }
    }
    |
    velocity 80 {
      repeat 8 {
        F#2:1/16 F#2:1/16 Bb2:1/8
      }
    }
  }
}
```
