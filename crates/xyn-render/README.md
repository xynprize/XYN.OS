# Offline reference renderer

Build a `RenderPlan` with decoded mono or stereo `Arc<[f32]>` sources at
the plan's sample rate. Add tracks and buses, call `prepare`, then pull
stereo frames with `Renderer::next_block` until it returns an empty slice.
The final block can be short. The configured length includes initial
delay and cuts the render at that exact frame count. Read the compensated
master delay from `latency_samples`.

Track and clip gains are linear amplitude multipliers. Mono sources
feed both channels. Audio tracks default to constant-power pan with a
−3.0103 dB centre, and stereo sources use those same gains as a balance.
A custom centre setting retains the unity pan endpoints. Buses and the
master default to unity on both channels. Gain and pan lanes replace their
static values, interpolate linearly, and hold the first and last values
outside the lane. Their frame coordinates follow the program even after
insert and routing delays.

Clips use half-open timeline ranges. A fade spans its first and last
included samples. Equal-power fades use the square root of progress.
Exponential fades use `(2^(4 * progress) - 1) / 15`. A one-sample fade
silences that endpoint. Overlapping clips transition at equal power from
the earlier mix to the newer clip. A clip contained in earlier material
also fades back to the underlying mix. Clips with the same start follow
plan order. One-sample overlaps use the equal-power midpoint.

A track's main output is post-fader and defaults to the master. Sends
can tap after the inserts and before fader and pan, or after fader and
pan. At each node the renderer mixes the local clips first, then sums
receives by source track ID. Routes from the same track sum its main
output first, followed by sends in plan order. A muted node silences
both taps. Solo preserves the buses along audible paths. Soloing a bus
includes its upstream mix while excluding unrelated routes from those
upstream tracks.

Use the built-in gain, polarity and fixed delay inserts for reference
fixtures. Custom `Processor` implementations must keep latency constant
through a render and do their allocation in `prepare`. They must process
frames without I/O, locks, allocations or syscalls. Run the renderer
offline with in-memory sources and test processors. Its input model is independent
of the Control API.

The generated fixtures for the T08 length and headroom reference and the
T10 alignment reference run with `cargo test -p xyn-render --locked`. The
three-path impulse test requires zero samples of alignment error. The
allocation test uses the workspace's already-locked MIT-compatible
`allocation-counter` dev dependency. The core renderer uses the Rust standard library.

## Render a plan file

```sh
xyn-render plan.json out.wav --format 24 --rate 44100
```

The version-1 JSON below shows one audio track. Replace the example digest
with the lowercase SHA-256 of the encoded source. Assets resolve relative
to the plan file, and the decoded sample rate must match the plan.

```json
{
  "schemaVersion": 1,
  "sampleRate": 48000,
  "lengthFrames": 48000,
  "blockSize": 1024,
  "sources": {
    "sample": {
      "path": "samples/tone.wav",
      "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
    }
  },
  "tracks": [
    {
      "id": "audio",
      "clips": [{"source": "sample", "timelineStart": 0, "length": 48000}]
    }
  ]
}
```

Tracks default to kind `audio`. The optional `bus` kind starts with unity
balance. The optional top-level `master` uses the same properties as a
track and defaults to ID `master`. Track fields include `output`, `sends`,
`gain`, `pan`, `mute`, `solo`, `gainAutomation`, `panAutomation` and
`inserts`. Sends specify `target`, `tap` (`preFader` or `postFader`) and
optional linear `gain`. Automation points use `frame` and `value`.
Insert kinds are `gain` with `gain`, `polarity`, and `delay` with `samples`.
Clips can set `sourceOffset`, linear `gain` and `fadeIn` or `fadeOut`.
A fade takes `frames` and `curve` (`linear`, `equalPower` or `exponential`).
Use `centrePanDb` to override the pan law.

Output is stereo at 44.1, 48 or 96 kHz. `--format 16` and `--format 24`
write dithered integers, and `--format 32` writes float. The default format
is 24-bit and the default rate is the plan rate. Rate conversion stages
the output while streaming rendered float PCM through the resampler.

The report is written to `out.wav.json`. It measures the output-rate
signal before quantization. Silent or unavailable loudness is JSON
`null`. Samples at full scale or a true peak above full scale mark the
render as clipped. A clipping rejection writes `out.wav.rejected.json` and exits with an
error, preserving the last successful `out.wav` and `out.wav.json`.
Its ownership marker is `"kind": "xyn-render.rejected"` with
`"schemaVersion": 1` and `"clipped": true`. The renderer checks regular
files up to 4 KiB under the directory lock. A rejection can replace an
owned report, and the next successful render clears it, including a
render accepted with `--allow-clip`. Other files at the rejected report
path are preserved and cause a path conflict for rejected renders.
The successful report and WAV each use atomic rename, with the WAV
published last.
Concurrent CLI publications in one output directory are serialized.

### Sampler instrument tracks

Schema v1 accepts `kind: "instrument"` tracks. The track uses the same
inserts, sends, solo, mute, pan, gain automation and delay compensation
as audio tracks. An instrument track has an `instrument` object in place
of `clips`. For example, a track entry can be

```json
{
  "id": "kick",
  "kind": "instrument",
  "instrument": {
    "zones": [{"source": "kickSample", "rootKey": 60, "keyRange": [60, 60]}],
    "events": [
      {"kind": "noteOn", "tick": 0, "channel": 0, "key": 60, "velocity": 127},
      {"kind": "noteOff", "tick": 240, "channel": 0, "key": 60}
    ]
  }
}
```

`kickSample` refers to the usual hashed `sources` entry. Assets used
only by instruments may use their native sample rate. The optional
top-level `tempoMap` uses 960 PPQ. Each entry has `tick`,
`microsPerQuarter`, `numerator` and `denominator`. The default is
120 BPM in 4/4. Tick positions round once to the nearest frame, ties
up. Events are sorted by tick and ties use document order. Available
events are `noteOn`, `noteOff`, and `sustain` (with a boolean `down`).
MIDI channels are zero-based.

Zone options include `velocityRange`, `gain`, `pan`,
`coarseSemitones`, `fineCents`, `trim`, `reverse`, `mode`
(`oneShot` or `gated`), `loopPoints`, `chokeGroup` and `envelope`.
Key and velocity ranges are inclusive. Trim and loop ranges are half
open in source frames. Envelope fields are `attackMs`, `holdMs`,
`decayMs`, `sustain` and `releaseMs`. Instrument options are
`voiceCount`, `interpolation` (`cubicHermite` or `linear`),
`declickMs`, and `fadeIn` and `fadeOut`. The latter use ordinary
clip fade settings at the programme boundaries. With compensated
latency the audible programme is `lengthFrames` less the master
latency, so a fade-out reaches silence on the last exported frame and
both fades must fit that span.

### Range, tail and stems

```sh
xyn-render plan.json loop.wav --format 32 --range 48000:96000
xyn-render plan.json export --format 32 --stems drums,bass \
  --range 48000:96000 --tail until-silent --tail-hold-frames 2400
```

`--range START:END` selects a half-open range of render frames at the
plan rate, including the renderer's existing latency alignment.
Processing starts at frame zero so automation, inserts and compensation
have the same state as a full render. At the plan rate, a cut float
export contains the same samples as the corresponding full render.
Resampling and integer quantization operate on the selected material.

The default `--tail cut` stops at the end of the range.
`--tail until-silent` stops feeding local sources at the corresponding
programme boundary and drains the graph. It includes the frame on
which both master channels have stayed strictly below the threshold
for the full hold, or stops at the cap. Defaults are -60 dBFS, 250 ms
hold and a ten-second cap. Override them with
`--tail-threshold-db`, `--tail-hold-frames` and `--tail-max-frames`.
Tail decisions use the plan-rate mix. Each report gives `tailFrames`
in output-rate frames.

With `--stems`, the output is a directory containing `mix.wav`,
one WAV per selected track or bus, and a metering report for each.
Use `--stem ID` to select a literal ID containing a comma. File names
percent-encode bytes outside ASCII letters, digits, underscores and
hyphens. `mix.wav` is reserved.

A stem taps the track after inserts, fader and pan, aligns it to the
master PDC and applies the linear master inserts, fader and pan.
Complete selections of independent direct post-fader master inputs
sum to the mix within floating-point rounding. Selecting a bus and
its upstream track includes both taps. Pre-fader sends and partial
selections contribute to the mix separately. Float export preserves
that summation most closely. Integer outputs are dithered independently.

The renderer stages a stem set privately and renames the complete
directory under the publication lock. A failed encode, clipping
rejection or path conflict leaves any existing bundle intact.
Successful reports carry an `ownership` marker with
`kind: "xyn-render.output"` (single exports) or `"xyn-render.stem"`
(bundle members), `schemaVersion: 1` and the WAV's `wavSha256`.
Replacement requires matching markers and hashes for every existing
file, and every WAV in a bundle must carry the stem kind. This
preserves unmarked legacy pairs, unrelated files, edited WAVs and a
separate single export saved inside a bundle. A bundle written before
stem markers is refused the same way, with an error that asks for a new
directory. A single export that replaces a WAV records its
`previousWavSha256` while the replacement is in flight and drops it
once the new WAV is in place. A run killed between the report and WAV
renames leaves the new report beside that WAV, or a first report
alone; the next run accepts either state as its own and completes the
pair. A copy of an earlier WAV restored after a completed export is
not the run's to replace. Only input collisions stop a render
before it starts. A clipping rejection writes its sidecar even beside
an unmarked legacy pair, which it leaves untouched. The rejection sidecar retains its
separate `xyn-render.rejected` marker. Ordinary one-WAV exports keep
their adjacent report and WAV-last publication under the lock. Stem
bundle publication is atomic as a directory.

## Compare an engine bounce

```sh
xyn-render compare reference.wav engine.wav --profile float --max-offset-frames 1024
```

The command prints a JSON residual report. The exit status is 0 within
tolerance, 1 outside tolerance, or 2 on an error. Use the reported offset
to gate timing separately from sample agreement. The two-operand form
`xyn-render compare out.wav` renders the plan file named `compare`.

[Profiles, alignment and report schema](../../contracts/render.md#engine-bounce-comparison).
