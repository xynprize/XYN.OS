# Recall library contract

Use `xyn_recall::policy` for user-facing capture. It wraps the bounded ring and
export APIs. A PipeWire adapter supplies stable source identities and classes,
block samples and monotonic grant ticks.

## Capture core

| Public item | Contract |
| --- | --- |
| `DEFAULT_CAP_BYTES`, `SourceConfig` | Default 512 MiB per pool. Sources default to stereo float at 48 kHz for 300 seconds, eight queue blocks and origin frame zero. Fields are `sample_rate`, `channels`, `seconds`, `queue_blocks` and `first_frame`. `SAMPLES` counts interleaved samples, while time positions count frames per channel. |
| `Allocation::total_bytes`, `CapturePool::new`, `allocation`, `reserved_bytes`, `add_source` | Compute and reserve the actual rounded ring and queue payload, metadata, reference-count headers and endpoints. Pool counters and allocator bookkeeping are excluded. `Allocation` separates `audio_bytes`, `bytes_per_second` and `overhead_bytes`. Sizing is O(1). Setup allocates the ring and pre-touches queue slots. Budget includes managed export copies. |
| `BudgetError` | Reports `ZeroSampleRate`, `ZeroDuration`, `ZeroQueueCapacity`, `InvalidChannelCount`, `InvalidBlockSize`, `SizeOverflow`, `ExceedsCap` with requested/reserved/cap bytes, or `AllocationFailed`. |
| `CaptureProducer::push`, `set_paused`, `disconnect`, `PushOutcome` | Push copies O(block samples) through a preallocated SPSC queue. It returns Queued, QueueFull, Paused, Disconnected, ClockExhausted or PermissionDenied. Pause and disconnect are O(1). Pause freezes the clock. No callback allocation, locks or syscalls. Drop endpoints off-thread. |
| `CaptureWorker::config`, `stats`, `disconnect_marker`, `drain` | Drain one publication snapshot in O(evicted blocks + drained samples + 1). `CaptureStats` reports `dropped_blocks`, `dropped_frames` and `overwritten_frames`. `Disconnect` marks an exact sequence/frame boundary and occupies zero frames. |
| `CaptureWorker::clear`, `WrongProducer` | Scrubs ring and queue without reallocation and resets sequence and counters in O(allocated samples). Requires the matching quiescent producer. |
| `CaptureWorker::read_frames`, `read_sequences`, `CaptureRead`, `Segment`, `RangeError` | Half-open ranges, borrowed samples, O(log ring blocks + returned segments). Invalid reads return `Reversed` or `ClockOverflow`. `CaptureRead::disconnect` may be present at either boundary. A segment is audio or a gap. |
| `GapKind` | Expired, Dropped, PermissionDenied or Unavailable. An expired interval can include old queue losses. The cumulative counters distinguish those losses from overwritten audio. |

## Registry and policy

- `registry::SourceRegistry::new`, `register`, `enable`, `is_capturing`,
  `capture`, `captures`, `disable` and `logout` manage low-level per-source
  endpoints. Registration starts disabled. `SourceKind` identifies System,
  Instrument, Microphone, Call or Unknown. `Consent` is per source and sensitive
  kinds require `AllowSensitiveSource`. Use `Consent::Enable` for ordinary
  sources. `RegistryError` reports `Duplicate`, `Missing`, `Disabled`,
  `ConsentRequired` or `Budget`. Lookups are O(log sources).
  Iterate in O(sources). Disable, logout and drop scrub audio off-thread.
- `Capture` borrows the producer, worker and `ExportAccess`. Its `indicator`
  gives a weak `CaptureIndicator` whose `is_capturing` call is O(1).
- `policy::SourceId`, `Descriptor` and `SourceClass` represent a stable adapter `id`
  and a `class` of `BrowserOutput`, `SystemOutput`, `Instrument`,
  `InterfaceInput`, `MidiPort`, `Microphone`, `Communication` or `Unknown`. All sources
  require an explicit start. Microphone, communication and unknown also require a grant.
- `PolicyRegistry::new`, `register`, `start`, `session` and `audit` construct
  and start authorized sessions and expose a bounded audit snapshot. Lookups
  are O(log sources). `PolicyError` reports `Missing`, `Duplicate`,
  `PermissionDenied`, `InvalidExpiry` or a wrapped `Capture` error.
  `GrantHandle::grant`, `revoke` and `advance_clock` operate in the adapter's monotonic tick units. Expiry is
  exclusive. Gate changes take effect on the next callback boundary.
- `Session::push`, `indicator`, `pause`, `clear`, `worker` and `export`
  bind the policy to the ring and export paths. `Session::split` returns a
  `PolicyProducer` and a `PolicyWorker` with independently usable `worker` and
  export `access`. `PolicyProducer::push` checks the grant using atomics and
  copies O(block samples) on the real-time path. Pause and clear are control operations and must be coordinated with the callback.
  `Indicator` gives Off, Capturing, Paused or Cleared from the same producer state.
  `AuditEntry` stores a `source`, `tick` and `kind` (`AuditKind`) for `Started`,
  `Paused`, `Resumed`, `Cleared`, `Grant` with expiry, `Revoked` and
  `PublicationWithdrawn`. It stores no audio. Denied callbacks yield permission gaps, or queue-loss gaps if the metadata cannot be queued.

## Export

`ExportAccess::begin` accepts `Selection::LastSeconds`, `Sequences` or exact `Frames`.
It validates the range and returns an O(1) ExportPlan without keeping the
worker borrowed. ExportPlan::allocate reserves and zeroes sample-copy
storage off the worker. It rejects empty, reversed, overflow or future
ranges. `Export::copy_next` copies up to 4,096 frames between drains
without allocating. `Export::seal` rechecks the retained window and clears
the usable portion of any earlier copied segment that expired. Send the
`SealedExport` to an I/O thread for `write`. It writes `WavFormat::Float32`
or `Pcm24` with silence for lost frames. `ExportReport` includes sample rate,
frame count, `Gap` ranges and disconnect marker. `Gap` holds a `kind` and
`frames` range. The directory is pinned on
Linux and the destination must be one filename. A synced temporary WAV is
published atomically in the same directory, followed by a directory sync.
Managed writes use a hard link and require a new filename. Unmanaged writes
use rename. An abrupt process kill can leave a private temporary file.

`ExportError` covers `PermissionDenied`, `InvalidRange`, `FutureAudio`,
`TooLarge`, `WrongSource`, `Cleared`, `Incomplete`, `PathEscape`,
`Budget`, `Io` and `InvalidSamplerRate`.
A managed save checks the grant at start, copy and seal. The grant active
when WAV writing starts must remain valid through publication. Revocation
closes the deadline before taking the audit lock, so the next callback stops
capturing without waiting for file I/O. The post-publication consent check
runs even when the directory sync fails. If consent has ended, the writer
removes its published file, syncs the directory, records
`AuditKind::PublicationWithdrawn` and returns `ExportError::PermissionDenied`.
A later grant permits a new save of retained authorized frames. Frames
withheld during revocation remain gaps. Writing is O(selected samples + gaps)
on an I/O thread.

Open decisions for the architect include the Control API and indicator
subscription, adapter identity and tick authority, PipeWire tap consent
presentation, and MIDI encoding. The tests use synthetic blocks. Live
PipeWire taps, real devices and native real-time deadlines remain unverified.

## Timeline and sampler

`PolicyRegistry::timeline` reads the requested source IDs and viewport
without copying audio. The result is a `timeline::Timeline` with one
`Stream` per selected source: `descriptor`, `config`, `authorized`,
`started`, `retained` window, `buffered_frames` in the viewport, `gaps` and
`disconnect` marker. Unauthorized
sources expose permission gaps and zero buffered audio. The snapshot costs
O(selected sources × log sources + displayed segments), including iteration
over intersected blocks, and takes space proportional to streams and gaps.
Capture remains off at registration.

`Timeline::streams` yields source-ID order. `Timeline::select` takes a stable
source ID and a nonempty half-open frame range inside the viewport. `Snap::Blocks`
rounds the range outward at the source's block boundaries. `Snap::Exact` keeps
partial blocks. `Timeline::selection` provides a `FrameSelection` for the UI to
audition. `Timeline::trim` changes that selection to a subrange in O(1).
`Timeline::export_offer` is an advisory view of an authorized, started source
and a range with no known permission gaps. It checks O(log streams + gaps).

`PolicyWorker::prepare_timeline_export` rechecks source identity, live consent,
clear generation and withheld frames in O(log ring blocks + selected segments).
It returns the usual split worker and `ExportPlan`. `timeline::Error`
distinguishes `UnknownSource`, `InvalidRange`, `Unauthorized`,
`Unavailable`, `StaleSelection` and a wrapped `Export` error. Retention loss and queue drops stay visible in the
report and become silence in the WAV.

`SealedExport::write_for_sampler` publishes PCM24 through the same export path
and hashes the encoded bytes on the I/O thread. `SamplerAsset` contains the
lowercase `sha256` and the `ExportReport` with `sample_rate`, `frames` and `gaps`.
The sampler method enforces 8,000–384,000 Hz and a 1 GiB encoded WAV limit.
The caller supplies a separate project-relative path when registering the asset.
[asset.register contract](control-api.md#assets-audio-clips-and-tempo-map)

## Live PipeWire tap

`live::Tap` explicitly starts `pw-record` for a previously started and
authorized policy session. The adapter binds that session to the exact
nonzero PipeWire node serial and selects sink monitoring when appropriate.
The command requests raw native-endian f32, configured rate and channel
count, and disables fallback and reconnection. The tap pump belongs on
the control plane. It reads up to 8 KiB per poll, preserves split samples
and blocks in bounded staging memory, and sends complete blocks through
the same policy-managed capture producer.

Revoke signals the capture child before clearing the grant and recording
the audit entry. Advancing the grant clock to expiry also signals the
child. The next poll reaps it and refuses any buffered audio, even after
a new grant. The fake-child regression observed termination and reap
within 500 ms. Child exit, pipe failure and deliberate stop end the
source with the existing disconnect marker. A fresh capture needs a new
source, so a crash cannot silently stitch recordings.


VM checks for Claude

- Bind each authorized source to its observed PipeWire node serial.
  Verify sink monitoring, the configured rate and channels, and no
  capture fallback when the selected node disappears.
- Capture a known signal through real `pw-record` and compare the ring
  samples. Measure revoke and expiry from control request through child
  termination. Check that a regrant excludes old pipe data.
- Stop and disconnect the real recorder during capture. Verify that
  both the ring and its timeline disclose the discontinuity.
