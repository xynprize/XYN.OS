# xyn-sampler

The sampler is a stereo processor for DAW-01. Prepare it with shared
decoded PCM on a control thread. The audio callback or offline renderer
then passes a stereo output slice and a sorted slice of MIDI events.
The processor overwrites the output. An event's zero-based offset is
relative to the block and takes effect before that frame is rendered.
Events with the same offset are applied in input order. Invalid MIDI
values or offsets leave the output and the sampler state unchanged.

```rust
use std::sync::Arc;
use xyn_sampler::{Channels, Event, Message, Sampler, SamplerConfig, SamplerZone};

let pcm: Arc<[f32]> = vec![0.125; 256].into();
let zone = SamplerZone::new(pcm, Channels::Mono, 48_000);
let mut sampler = Sampler::new(SamplerConfig::default(), vec![zone])?;
let mut output = [[0.0; 2]; 64];
sampler.process(&mut output, &[Event {
    offset: 16,
    message: Message::NoteOn { channel: 0, key: 60, velocity: 127 },
}])?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

A zone shares an `Arc<[f32]>` of mono or interleaved stereo samples.
Trims and loop points use half-open source-frame ranges. Reverse maps
the same range backwards without copying PCM. At each matching MIDI
key and velocity, the zone applies linear gain, squared velocity gain
`(velocity / 127)²`, and stereo balance with unity at center. A mono
source is duplicated at center. Pitch advances by

```text
source rate / output rate × 2^((key − root + coarse semitones + fine cents / 100) / 12)
```

The default cubic Hermite uses Catmull–Rom slopes from four neighboring
frames. Linear interpolation uses two. Exact frame positions read the
stored value directly. Interpolation clamps at trim boundaries and
wraps the loop's neighbors at the seam. Non-finite source samples are
treated as silence. Sum gain is left available above full scale.
Only the representable `f32` range limits the output.

## Note lifetime

The default voice pool holds 32 voices. Each note starts matching zones
in configuration order, up to the pool size. When full, the sampler
steals the voice released earliest, then the oldest started voice if
none are releasing. Ties follow note order and pool slot order.

A MIDI note-on with velocity zero acts as note-off. Gated note-off
releases the oldest still-held gated layers for that key on the same
MIDI channel. Sustain holds those layers until pedal-up on that channel.
One-shots ignore note-off and the pedal. A new note chokes older voices
on its MIDI channel in the choke groups matched by its zones. Layers
started together do not choke each other.

Gated zones can loop in playback order, including reverse. The loop
continues through release and the envelope fades it out. Loop seams
follow the configured source points. Tune the loop points for smooth
repetition. The linear AHDSR envelope is evaluated in output frames.
Release begins at the current envelope level.

Start, natural stop, release, choke and replacement use declick ramps.
The default ramp is one millisecond, rounded to at least two output
frames. Starts and natural stops ramp over the boundaries of the
audible range. Choke and steal ramp from the slot's last audible
contribution as the replacement ramps in. Repeated steals reuse the
same per-slot state. Unity-pitch reversal is exact outside the
boundary ramps at unity gain. The regression tests use zero-padded
boundaries for a bit-exact comparison of the entire trimmed output,
measure octave-up frequency within 0.05 Hz of 880 Hz, and bound the
largest adjacent-sample step in a generated ±1 steal test to 0.032
with a 64-frame ramp.

Setup uses O(zones × 128 + voices) time and memory plus shared source
PCM. Each voice uses O(1) state and O(1) work per output frame. A block
of F frames uses O(F × V + E + E_off × V + E_on × (Z + V + M × V)) time
for V voices, Z zones, M matching layers capped by V, E events, E_on
note-ons and E_off note-offs and pedal events. Processing uses O(1)
auxiliary space and does not allocate, lock, access files or perform
syscalls. Drop the sampler on the control thread.

`slices_to_zones` maps contiguous slices to consecutive gated MIDI
keys. The default starts at MIDI note 24 (C1). Every zone shares the
original sample allocation.

## Monitor metronome and count-in

Use `click::Metronome` as a separate stereo monitor source during
playback or a recording count-in. Send its output to the monitor path.
The arrangement renderer excludes the click from bounces by default.

Prepare with zero-based `BarTempo` points in ascending bar order,
starting at bar zero. Each point sets beats per bar and BPM in
metronome beats per minute until the next point. BPM converts once
to the nearest whole microsecond per beat. The shared tempo map
rounds each beat's accumulated time once to the nearest frame, ties
up. Downbeats use an accented generated tone. Other beats use a
distinct generated tone at half the configured peak level.

`Start::Playback` starts at a chosen bar. `Start::Record` starts the
requested count-in bars earlier, using the first tempo and meter for
any bars before zero. `process` overwrites only the monitor buffer
and returns the record start's block-relative offset once. The host
can split its capture block at that offset. The click continues
through the boundary. The process path uses preallocated state.

[Sampler and click contract and regression tests](../../contracts/sampler.md).

## Channel settings

Each zone also carries the controls of a channel sampler. All of them are
off or neutral by default, and a default zone renders bit for bit as before.

- **Playback:** `start_offset` (fraction of the trimmed region in playback
  order), `loop_mode` (`Forward` or `PingPong`), and `declick` per zone:
  `Generic` uses the configured fade, `Transient` skips the fade-in so attacks
  stay sharp, `Smooth` fades at least 10 ms, `Off` does not fade.
- **Precomputed effects** (`SourceEffects`), baked into a new buffer when the
  sampler is prepared, in this order: remove DC offset, swap stereo, reverse
  polarity, time stretch, normalize, fade in, fade out, loop crossfade.
  `trim_silence` and `length` move the trim range. `TimeStretch` takes a
  pitch in cents, a length multiplier and an optional target time.
  `Resample` mode is tape-style; `Stretch` mode keeps pitch and length apart
  with WSOLA (overlap-add aligned by cross-correlation) and resampling.
  Stretching scales the trim and loop points with the audio.
- **Envelopes** have a delay and a tension per segment (`-1..=1`, 0 linear;
  positive starts slowly). The volume envelope is `envelope`.
- **Modulation** (`Modulation`): a volume LFO (tremolo), and pan, pitch,
  mod X and mod Y targets, each an envelope and an LFO summed. Pitch is
  scaled by `pitch_range_semitones`. LFOs restart with each note; tempo sync
  is not there yet.
- **Filter** (`Filter`): a trapezoidal state-variable filter per voice,
  12 or 24 dB low-pass, high-pass, band-pass or notch. Mod X adds to the
  cutoff (0 to 1, 20 Hz to 20 kHz exponentially), mod Y to the resonance.
- **Loop tuning:** `tune_loop` keeps a loop's start and moves its end, within
  a search distance, to where the audio after the end best continues from
  the start, with a matching level and slope at the seam.

Precomputed effects allocate while preparing, on the control thread. Voices
allocate nothing while playing, modulated or not.
