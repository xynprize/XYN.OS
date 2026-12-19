# xyn-take

Engine-independent recording for DAW-03. Start a writer in an existing
project takes directory, send interleaved blocks through its input, then
finish the writer to obtain a `TakeRecord` for clip registration. The caller
owns device selection, monitoring and clip registration.

```rust
use xyn_take::{PushStatus, TakeOptions, TakeWriter};

fn take(dir: &std::path::Path) -> std::io::Result<()> {
    let (mut input, writer) = TakeWriter::start(dir, "take-001.wav", TakeOptions::default())?;
    // The audio callback owns input and submits the current interleaved block.
    assert_eq!(input.push(&[0.0, 0.0]), PushStatus::Accepted);
    // The control thread finishes the take.
    let record = writer.finish()?;
    assert_eq!(record.frames, 1);
    Ok(())
}
```

The default is 48 kHz stereo, 32-bit IEEE float, a 16,384-entry SPSC queue
and a two-second checkpoint interval. Up to eight interleaved channels
are supported. Float samples keep their exact bits. Optional PCM24
rounds to nearest with ties away from zero, clamps to the signed 24-bit
range and encodes NaN as zero. The writer uses RIFF/WAVE for files that fit
and RF64 with a `ds64` chunk for longer takes. RF64 reading depends on the
consumer. The current `xyn-media` decoder handles the small RIFF takes.

Only the input methods run on the callback. Start, finish, salvage and
dropping handles belong off-thread. Push copies a complete block or
drops it. A drop advances the timeline and may be represented with
neighboring drops as a single gap. Positions are absolute in the original
take rate and missing frames are counted separately from the compact
PCM. An xrun can advance the timeline by the specified lost frames. An
xrun or rate-change event that would fill an already full queue returns
`Full` without advancing the timeline and can be retried in order. A rate
change preserves the file rate. The caller can continue with original-rate
audio or start a new take. Disconnect ends admission and drains the
queued audio, even when the queue is full. Dropping the input also ends
admission. Dropping a running writer abandons it for salvage.

## Durability and recovery

The worker checkpoints after the configured time or that duration of
drained audio, whichever first triggers. It flushes encoded PCM and the
event journal, backpatches the WAV sizes, and calls `sync_data` on both
files. On a filesystem that honors the sync, a crash preserves every
frame and event in the last completed checkpoint. Salvage can also
recover later whole frames that made it to disk. The worker can have up
to one checkpoint interval of newly written frames between syncs. Audio
still queued or being submitted is also at risk. Wall time since the
last successful sync can grow if the writer is stalled, the disk cannot
keep up or a sync fails.

In-progress takes use a private staging directory. The WAV contains an
`xYst` chunk with an eight-byte little-endian start position. The worker
journals events with their preceding PCM frame count. Before appending
metadata it durably seals the PCM length in the journal. Finalized WAVs
include an `xYdi` chunk containing UTF-8 JSON with `schema_version` (1),
`start_position`, `salvaged` and `discontinuities`. Each discontinuity
includes `position`, `missing_frames` and `reason` (`ring_overflow`,
`xrun`, `device_disconnect` or `rate_change`, with `new_rate` on a
rate change). The RIFF chunk pad is outside the declared payload length.

Finish syncs the complete file, hashes its bytes with SHA-256, renames
under the directory lock with no replacement, and syncs the directory
before returning. A name collision leaves the original and the staged
take available. Salvage skips locked live takes, uses actual PCM length
with the journal seal as an upper bound, truncates torn final frames,
and publishes recovered files under unique names. Invalid stages are
reported individually and preserved for inspection.

Push is O(frames × channels), or O(1) for an overflowing block, with
O(queue capacity) preallocated storage. The worker is O(samples + events),
plus a linear pass over final bytes for hashing. It uses fixed encoding
buffers and O(discontinuities) metadata. Salvage is linear in directory
entries, parsed events and recovered file bytes.

`TakeWriter::start_with_waveform` also returns a live waveform reader.
The disk worker supplies the written samples, including quantization
for PCM24. After publishing the take it writes the standard cache under
the take's SHA-256. `TakeRecord::waveform` carries the cache path or the
cache error. A cache failure leaves the recording available.

## Import an engine take

After the engine closes its WAV, pass the expected recording geometry to
`xyn_take::import_take`. The hash keys the waveform cache and the project
asset. Use the registry from the expected project revision to get the
transaction commands. New assets register and place atomically, and an
existing hash only needs placement. At startup, `external::salvage` can
write a separate recovered copy of a torn RIFF WAV.

[Recording take contract and regression tests](../../contracts/take.md).
