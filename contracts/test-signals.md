# Generated test fixture contract

## Public API and version 1 recipes

- `LICENSE = "CC0-1.0"` applies to generated fixtures. `SCHEMA_VERSION = 1` identifies the manifest and `MIDI_PPQ = 960` identifies the MIDI timebase.
- `Spec::Wav` has `sample_rate`, `channels`, `frames`, finite nonpositive `level_dbfs`, `seed` and an `Audio` generator. A recipe uses `format: "wav"` with camelCase fields. JSON seed defaults to zero.
- `Audio` supports `Sine { hz }`, `LogSweep { start_hz, end_hz }`, `Impulse { at_frame }`, `ClickTrain { micros_per_quarter }`, `WhiteNoise`, `PinkNoise` and `Silence`. JSON uses `generator.kind` in camelCase. Frequencies are positive and below Nyquist. Sweep requires at least two frames, impulse positions are zero-based and inside the fixture, and clicks begin at frame zero with nearest-sample beat timing. The click interval must be at least one sample.
- `Spec::Midi` has `ticks`, `micros_per_quarter`, zero-based `channel`, `velocity`, `seed` and a `Midi` generator, with JSON `format: "midi"`. The seed is recorded and MIDI recipes are deterministic for all seeds. MIDI level is velocity (1–127) and MIDI time is ticks and tempo. Audio rate and dBFS depend on the receiving instrument.
- `Midi::Chord { pitches }` plays distinct pitches across the given length. `Midi::NoteSweep { first_pitch, last_pitch }` plays an inclusive ascending or descending run, using at least one tick per note. The length must be positive, tempo fit a positive 24-bit period, channels be 0–15, and pitches be 0–127. The output is type 1 SMF with the declared end tick. SMF VLQ limits still apply.
- `Manifest` contains `schema_version`, lowercase encoded-file `sha256`, `license` and complete `spec`. `manifest_path(fixture)` appends `.json` to the full filename.
- `generate(path, spec)` returns and publishes the fixture manifest. `regenerate(path, manifest)` accepts the supported schema and license and verifies the expected hash before replacement. Both stage and sync before publication and rename the fixture after the sidecar. Publication by cooperating generators to a directory is serialized.

WAV uses 32-bit floating point, positive rate, 1–8 interleaved channels and
a positive frame count within the 32-bit RIFF extent. Channels duplicate
one signal. Peak scale is 10^(level dBFS / 20), with sine RMS 3.01 dB below
that level and peak bounds for noise. White noise is seeded SplitMix64
and pink noise uses a 16-row Voss sum plus an independent white term.

The CLI accepts `xyn-signal recipe.json output.wav|output.mid` or
`xyn-signal --regenerate output.wav.json copy.wav`. Both forms accept
`/dev/stdin` as the input path for piped JSON. The recipe format determines
the bytes. A regular input file must be distinct from the fixture output.
When generating, it must also be distinct from the manifest output.
Regeneration accepts its own sidecar as input. JSON parsing preserves
the full floating-point round trip. `Error` is `Invalid`, `HashMismatch`, `Io`,
`Media`, `Midi` or `Json`. A mismatch preserves the previous fixture.

## Complexity and verification

WAV generation takes O(frames × channels + encoded bytes), with fixed
PCM staging, finite FIR-free per-frame signal math and constant noise
state. MIDI generation takes O(notes log notes + encoded bytes),
including SMF writing, plus the chord input validation. It allocates
note and encoded data. Hashing is a streaming encoded-byte pass.
Manifest path construction is linear in path length, and manifest
serialization is linear in recipe size. Both writers are worker-side
operations and perform I/O and allocations.

Golden hashes and regeneration are verified in debug and release on
the current cloud architecture. Tests check generated frequency, timing,
RMS and pink slope. Other architectures, playback through a device,
Plugin Lab routing and subjective listening need their own checks.

**Architect question.** Which fixture recipes, toolchain and hash
manifests should become the shared baseline for engine comparisons and
hardware checks?
