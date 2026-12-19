# Reference rendering and export contract

## In-memory renderer

| Public item | Contract |
|---|---|
| `Frame`, `Source` | Stereo output is `[f32; 2]` in left/right order. A source supplies `channels` (1 or 2) and shared interleaved `samples: Arc<[f32]>`. Audio clips read at the plan rate. Samples must be finite. |
| `Clip`, `Clip::new(source, timeline_start, length)` | Half-open source and timeline ranges. Fields are source ID, `source_offset`, `timeline_start`, positive `length`, nonnegative linear `gain`, optional `fade_in` and `fade_out`. Defaults are source offset zero, unity gain and absent fades. |
| `Fade`, `FadeCurve::level(progress)` | A fade has positive `frames` within clip length and a `curve` of `Linear`, `EqualPower` or `Exponential`. The curve clamps progress to [0, 1]. Equal power uses sqrt(progress) and exponential uses (2^(4 × progress) − 1) / 15. Endpoints are included and a one-frame fade silences that endpoint. |
| `Point`, `PanLaw` | A point is `frame` and `value`. Gain and pan lanes use ascending frames, linear interpolation and held endpoints. Pan is in [−1, 1]. `PanLaw.centre_db` defaults to −3.0103 dB, with unity hard-pan endpoints and the same gains used as stereo balance. |
| `Track::audio(id)`, `Track::bus(id)` | A track has `id`, `clips`, optional `output`, `sends`, `gain`, optional `pan`, `gain_automation`, `pan_automation`, `mute`, `solo` and `inserts`. IDs are unique and nonempty. Constructors give unity gain, empty clips/lanes/sends/inserts, and mute/solo false. Audio starts with centre pan and buses pass at unity unless panned. Non-master output defaults to master. |
| `Send`, `Tap` | A send has `target`, `tap` and nonnegative finite `gain`. `PreFader` takes the post-insert signal before fader and pan, and `PostFader` takes the final track signal. |
| `Processor` | A `Debug` trait with `prepare(sample_rate)` (default success), `latency_samples()` (default zero), and `process(input: Frame) -> Frame`. Reported latency must stay constant through the render. Prepare owns allocation and delaying inserts start with silence. A linear insert can implement `stem_copy()` to supply a fresh equivalent instance for a stem. The stock inserts support it. Test: `aligned_post_fader_stems_sum_to_the_mix_with_master_processing`. |
| `Gain(pub f32)`, `Polarity`, `Delay::new(samples)` | Reference inserts multiply by finite gain, invert polarity, or delay by N samples. Gain and polarity take O(1) per frame. Delay takes O(N) preparation and storage and O(1) per frame. |
| `RenderPlan::new(sample_rate, length_frames, block_size)`, `prepare(self)` | Public inputs are these three dimensions plus `pan_law`, `sources`, `tracks`, `master`, `instruments` and `tempo_map`. The constructor sets the default pan law, empty assets/tracks/instruments, a master named `master` with bus defaults and a 120 BPM 4/4 tempo map. The rate is positive, blocks are 1–8,192 frames and the master has no outgoing routes. Prepare consumes the plan and validates graph and source bounds. |
| `Renderer::sample_rate()`, `length_frames()`, `latency_samples()`, `next_block()` | Metadata accessors are O(1). `next_block` returns a borrowed block, possibly short at the end, then an empty slice. Length includes the compensated leading latency and cuts output at exactly the chosen count. |

The graph aligns local and received paths to the longest input latency
at each node and includes insert latency up to the master. Automation
uses program frames. Summing uses local audio first, then receives in
source track ID order, with the main route ahead of that track's sends.
Mute closes both taps. Solo preserves required buses, and soloed buses
include the upstream mix. Overlaps crossfade at equal power into the
later clip and back out for contained clips. Simultaneous clip starts
follow plan order. The one-sample overlap uses the midpoint.

`Error` is `InvalidPlan`, `DuplicateTrack`, `InvalidSource { id, reason }`,
`InvalidTrack { id, reason }`, `InvalidClip { track, source, reason }`,
`InvalidInstrument { id, reason }`, `MissingTrack { from, target }`,
`Cycle` with the closed path,
`LatencyOverflow`, or `Allocation`.

## Version 1 file plan and output

Run `xyn-render plan.json out.wav [--format 16|24|32] [--rate HZ] [--allow-clip]`.
The JSON uses `schemaVersion: 1`, `sampleRate`, `lengthFrames`, optional
`blockSize` (1,024), optional `centrePanDb`, `sources`, `tracks` and optional
`master`. Each source maps its ID to `{path, sha256}`. Paths are relative
to the plan directory, with `..` and escaping symlinks rejected.
The SHA-256 is checked on the opened regular file. Sources used by audio clips must match the plan rate. Sources used
only by instruments may use their native rates. Tests:
`validates_source_containment_and_hash_on_the_opened_file`,
`renders_four_sampler_steps_at_exact_tempo_mapped_frames_in_every_tested_block`.

Track fields mirror the in-memory model in camelCase, with optional
`kind` of `audio` (default), `bus` or `instrument`. A clip uses `source`,
`sourceOffset`, `timelineStart`, `length`, `gain`, `fadeIn` and `fadeOut`.
Each fade uses `frames` and `curve` (`linear`, `equalPower`,
`exponential`). A send taps `preFader` or `postFader`. Automation points use
`frame` and `value`. Inserts have `kind` of `gain` with `gain`,
`polarity`, or `delay` with `samples`. Sources, tracks and track arrays
default empty. Master defaults to unity bus behavior.

Output is stereo, defaults to 24-bit and uses the plan rate by default.
Metered export accepts 44,100, 48,000 and 96,000 Hz. Integer WAV uses
TPDF. Rate conversion streams float PCM into the resampler. The sidecar `out.wav.json`
contains `schemaVersion`, `sampleRate`, `lengthFrames`, `tailFrames`, linear
`samplePeak` and `truePeak`, `integratedLufs`, `maxShortTermLufs`,
`clippedSamples` and `clipped`. Measurements use the output-rate samples
before quantization. Unavailable loudness is null. Full-scale samples
or true peak above 1.0 mark clipping. The report is published first
with an atomic rename, and the WAV is published last with its own
atomic rename. Writers targeting the same directory serialize publication.
A clipping rejection publishes `out.wav.rejected.json`, preserves the
last successful WAV and report, and exits nonzero. Rejection reports include
`kind: "xyn-render.rejected"` alongside `schemaVersion: 1` and `clipped: true`.
Under the publication lock, the renderer reads at most 4 KiB plus one byte to
identify an existing rejection report. A clipping rejection can replace a
verified report and returns a path conflict for any unrelated file at that
path. A successful export, including one accepted with `--allow-clip`, removes
only a verified rejection report. All output paths are checked for collisions
with the plan or any opened source. CLI parsing, source and output errors also
exit nonzero.

## Instrument tracks, ranges, tails and stems

| Operation | Behavior and evidence |
|---|---|
| `Instrument`, `MidiEvent`, `tempo_map` | Attach an instrument to a non-master track ID in `RenderPlan.instruments`. Pass sampler configuration, zones, ordered MIDI events and optional programme-boundary fades. The renderer uses the plan output rate. Events use the plan tempo map in 960 PPQ and round once to the nearest frame, ties up. Same-frame messages preserve input order. Tests: `renders_four_sampler_steps_at_exact_tempo_mapped_frames_in_every_tested_block`, `sampler_insert_latency_compensates_an_ordinary_audio_track`. |
| Instrument JSON | Schema v1 accepts a track with `kind: "instrument"` and an `instrument` object, with zones referencing the usual hashed assets. A track uses instrument input or audio clips. `tempoMap` supplies ordered `tick`, `microsPerQuarter`, `numerator` and `denominator` points. Track automation, fades, inserts and sends use the same render graph. The [render README](../crates/xyn-render/README.md#sampler-instrument-tracks) has the complete shape. Tests: `old_v1_plan_still_renders_the_same_float_samples`, `instrument_fades_automation_and_pre_fader_sends_use_the_render_graph`. |
| `--range START:END` | Selects half-open plan-rate render frames, including compensated leading latency. The graph runs from frame zero to preserve state. A float cut at the plan rate matches that slice of the full render. Resampling and integer quantization work on the selected material. Test: `loop_region_matches_full_float_render_and_reports_its_tail`. |
| `--tail cut\|until-silent` | Cut is default. Until-silent stops local sources at the compensated programme boundary and drains existing graph state, using `extend_with_silence` before the first block. The first hold span with both master channels strictly below the threshold ends the tail after its last frame, capped at the maximum. Defaults are −60 dBFS, 250 ms and 10 seconds. Controls are `--tail-threshold-db`, `--tail-hold-frames` and `--tail-max-frames`. The report counts the tail in output-rate frames. Tests: `decaying_tone_tail_stops_on_the_hold_frame_or_cap`, `until_silent_defaults_are_rate_relative`, `loop_region_matches_full_float_render_and_reports_its_tail`. |
| `prepare_stems(ids)`, `current_block()`, `stem_block(index)` | Prepare selected post-fader track or bus taps in the same graph and align them to the master using PDC and the linear master inserts, fader and pan. Advance with `next_block` and read the matching views. Complete independent direct post-fader master branches can be summed. Overlapping taps or omitted sends are separate contributions. The generated float mix matched the sum within `1e-6` at the same sample alignment. Test: `aligned_post_fader_stems_sum_to_the_mix_with_master_processing`. |
| `--stems ID,ID` and `--stem ID` | The output path names a directory. It contains `mix.wav`, a percent-encoded WAV per selected track or bus, and matching reports. A literal `--stem ID` can include commas. The renderer stages the bundle and publishes the complete set atomically under the directory lock. Tests: `aligned_post_fader_stems_sum_to_the_mix_with_master_processing`, `clipping_a_stem_after_rendering_the_mix_preserves_the_prior_bundle`. |
| Destination ownership | Success reports add `ownership` with `kind: "xyn-render.output"` (single export) or `"xyn-render.stem"` (bundle member), schema version and `wavSha256`; a single export that replaces a WAV adds `previousWavSha256` while the replacement is in flight and drops it once the WAV is in place. Hash and bounded marker validation protect existing output. An input collision, unmarked file, changed WAV or a single-export pair inside a bundle prevents replacement. A rerun completes a publication killed between its report and WAV renames, but a copy of an earlier WAV restored after a completed export is refused. A bundle from before stem markers is refused with an error that asks for a new directory. A clipping rejection still writes its sidecar beside an unmarked pair. Tests: `stem_replacement_refuses_a_separate_export_saved_inside_the_bundle`, `a_rerun_finishes_a_publication_interrupted_between_renames`, `a_restored_earlier_wav_is_not_replaced_after_a_completed_export`, `a_bundle_from_before_stem_markers_is_kept_and_named`, `a_clipping_render_reports_beside_an_unmarked_legacy_pair`. The complete prior bundle stays intact when a stem clips. Ordinary single-WAV exports retain an adjacent report and WAV-last publication. Tests: `any_unrelated_bundle_file_or_tampered_wav_refuses_the_whole_export`, `a_bundle_name_that_contains_an_input_or_collides_with_mix_is_refused`, `unrelated_single_output_is_preserved_without_creating_a_report`, `concurrent_publications_keep_wav_and_report_together`. |
| Monitor click | The metronome writes its own monitor buffer. The default arrangement bounce excludes monitor sources. Test: `monitor_click_is_separate_from_bounce`. |

## Complexity and verification

Prepare visits source samples, sorts nodes and clips, resolves routes and
sources and allocates block and delay storage. Its cost is O(source samples
+ source count + nodes log(nodes + 1) + routes log(nodes + 1) + clips
log(source count + 1) + sum of per-track clip sort costs + automation
points + inserts + total delay storage + block size), plus custom setup.
Each block costs O(frames × (nodes + routes + inserts) + active clip
visits and starts + reached automation points), plus sampler and custom
DSP. Instrument setup converts E events in O(E log(tempo points + 1)).
Stem capture adds O(stems + copied master DSP) per frame and O(stems ×
block size) block storage plus compensation delay. Stem export spools
PCM with disk space linear in selected frames times outputs.
Core `next_block` uses prepared memory without heap allocation, locks
or syscalls if the inserts meet the trait contract. Plan loading, asset
decode, meter finishing, file export and publication are worker-side
operations. The file adapter holds decoded assets in memory and adds
encoded-byte hashing/decoding, rendering and output frame processing.

Generated fixtures verify exact length, deterministic block sizes,
path alignment, and render-to-WAV metrics. Engine and plugin parity,
device timing and subjective listening await separate tests.

**Architect questions.** Which adapter owns the model-to-plan mapping,
and how should the export job publish progress, cancellation and clipping
results? What timing convention should the live engine use for reported
latency and render tails?

## Engine bounce comparison

`xyn-render compare REFERENCE CANDIDATE [--profile bit-exact|float|resampled]
[--max-offset-frames N]` prints one JSON object to stdout. Exit 0 means the
aligned audio meets the profile, 1 means it differs, and 2 means invalid
arguments, files, or incompatible geometry. The latter prints an error to
stderr. Use `xyn-render compare --help` for subcommand usage. Two operands
in `xyn-render compare out.wav` invoke the plan renderer with the plan
file named `compare`. Use `./` before a compare operand whose filename
starts with a dash. The library entry point is
`xyn_render::compare::compare_files`.

Profiles apply to decoded audio samples in full-scale units:

- `bit-exact` requires equal f32 bits at every aligned sample, including
  signed zero. Its peak and RMS limits are both zero.
- `float` (default) permits peak difference ≤ 0.00001 and RMS difference
  ≤ 0.000001. Sample rates must agree for this profile and `bit-exact`.
- `resampled` permits peak difference ≤ 0.002 and RMS difference ≤ 0.0002.
  If the rates differ, the existing offline resampler converts only the
  candidate to the reference rate before alignment.

Channel counts must match. The search is ±1024 reference-rate frames by
default (0 disables it, 8192 maximum). It takes the most energetic reference
window of up to 4096 frames from block-spaced windows (including the final
full window) and maximizes absolute normalized correlation within the bound.
Ties prefer the smaller absolute shift, then positive. An alignment can be
ambiguous for silent or periodic inputs. The residual is measured at the
selected offset without gain or polarity correction. Alignment never crops
nonoverlapping audio. Both sides are zero-padded over the union of their
aligned extents.

JSON schema version 1:

- `schemaVersion` is 1. `profile` is a profile name.
- `sampleRate`, `candidateSampleRate` and `channels` describe the inputs.
  `referenceFrames` and `candidateFrames` are the original lengths.
  `candidateFramesAtReferenceRate` is the candidate length after any
  rate conversion. `comparedFrames` is the zero-padded union length.
- `offsetFrames` is signed. Positive means the candidate was late, so
  reference frame n is compared with candidate frame n + offset.
  `maxOffsetFrames` is the search bound. `alignmentScore` is the absolute
  normalized correlation (or null when the anchor has no usable energy).
- `bitExact` requires equal rates, lengths and decoded PCM bits before
  alignment. `alignedBitExact` compares the bits after alignment and zero
  padding. Use `offsetFrames` and the lengths to gate timing independently.
- `peakTolerance`, `rmsTolerance`, `peakDifference` and `rmsDifference`
  are nonnegative full-scale amplitudes. RMS averages all union frames and
  channels. `nullDepthDb` is 20 log10(residual RMS / reference RMS), or null
  for a perfect null or a silent reference.
- `firstFrameOverTolerance` is null or an object with signed
  `referenceFrame`, zero-based `channel`, and the `reference` and
  `candidate` sample values. A candidate lead-in may have a negative frame.
  This field reports the first sample above the peak limit (or the first bit
  difference for `bit-exact`). A failure due only to the RMS limit can leave
  it null. `withinTolerance` applies both gates.

The comparison is O(decoded samples + search width × anchor frames ×
channels), plus any resampling. Working storage is linear in decoded input
size, bounded to 256 MiB of samples per input or converted candidate. CI
fixtures check identical audio, positive and negative shift, gain, polarity,
one-sample glitch location, a non-silent tail and JSON and exit status.
