# CC0 signal fixtures

Generate an audio or MIDI fixture from JSON, then share the output with
its adjoining `.json` manifest. CC0-1.0 applies to the generated fixtures.

```sh
xyn-signal recipe.json tone.wav
xyn-signal --regenerate tone.wav.json copy.wav
```

```json
{
  "format": "wav",
  "sampleRate": 48000,
  "channels": 2,
  "frames": 48000,
  "levelDbfs": -18,
  "seed": 42,
  "generator": { "kind": "sine", "hz": 1000 }
}
```

WAV output is float32 and duplicates the signal across channels. Level
scales the unit-peak signal, so a sine's RMS is about 3.01 dB below its
configured peak. Pink and white noise use the level as a peak bound.
The fixture generator uses SplitMix64 and a 16-row Voss sum for pink noise.

MIDI recipes use `format: "midi"`, `ticks`, `microsPerQuarter`, `channel`
(zero-based), `velocity`, `seed`, and a `generator` of kind `chord` with
`pitches` or `noteSweep` with `firstPitch` and `lastPitch`. Their timebase
is 960 PPQ. Tempo and channel describe MIDI events, while audio sample
rate and dBFS depend on the instrument that plays them.
