# Draft contract — Xyn Control API v0

Status: design draft to ratify in December before parallel integration. Transport local Unix socket with framed JSON-RPC candidate, or protobuf if team chooses. Version handshake, max message size, peer credentials, structured errors, per-user authorization. Socket in `$XDG_RUNTIME_DIR/xyn/` mode 0600. No public TCP listener. Engine adapter is private; no UI or TUI directly calls the selected engine or Sushi RPC.

## Objects

Project {id, schemaVersion, revision, tempoMap, tracks[], patterns[], clips[], scenes[], assets[], transport}; Track {id, name, source, fx[], outputId, sends[], gainDb, pan, mute, solo, arm, monitor}; FX {id, descriptorId, buildHash, stateRef, params, bypass, latencySamples}; Asset {hash, format, lengthSamples, sampleRate, path}; Event {sequence, revision, type, payload, timestampSamples?, tick?}. Stable IDs UUID, never display indexes; track aliases and slots resolve on control plane using current revision.

## Command envelope (illustrative)

```json
{"apiVersion":1,"requestId":"req-42","expectedRevision":17,"command":"fx.add","args":{"trackId":"5f845e90-2f87-4832-89ca-373045cfee01","instanceId":"5f845e90-2f87-4832-89ca-373045cfee02","pluginId":"registry:eggplant","slot":1}}
```

Result `{requestId, status: accepted|applied|failed, revision, result?, error?}`. Accepted async operations yield completion event; GUI must not show success until applied. Error codes: INVALID_ARGUMENT, NOT_FOUND, AMBIGUOUS, REVISION_CONFLICT, UNSUPPORTED, PERMISSION_DENIED, RT_BUSY, LOAD_FAILED, RESOURCE_LIMIT, IO_ERROR. Commands idempotent by request ID within bounded session; conflict returns latest revision; clients refresh rather than replay destructive actions blindly. Snapshot and delta events with monotonically increasing sequence; on reconnect fetch full snapshot or replay from last sequence if available. Coalesce meters/progress; never flood command queue. RT command completion reports actual sample boundary when known. Recording and export have job IDs, cancellation and explicit non-undoable side effects.

## Methods and tests

| Command | Expected behavior |
|---|---|
| project.get/save/open | validated state and atomic save; path trust checks |
| track.create/clone/remove/set | stable IDs; clone independent FX, assets shared; deletion undoable |
| fx.add/remove/move/setParam/bypass | validate descriptor, index, units; prepare off RT, atomic apply |
| route.connect/disconnect | typed ports, graph validation, no instantaneous cycles |
| transport.play/stop/record/seek | confirmed engine state; safe stop and recording journal |
| pattern.setSteps/setNotes; clip.place | deterministic musical timing, valid references |
| undo/redo | transaction-level mutation, new edit clears redo |
| recall.list/preview/export | only authorized streams, explicit save, bounded history |
| lab.register/validate/compare | isolated job, artifact hash, results and logs |
| audio.preset.set; trace.snapshot | optional audio-only settings preset; defer disruptive changes, preserve project; truthful device and graph stats |

Batch operations stage all reversible changes, validate and commit as one revision; if any validation/load fails, revert staged state and preserve live graph. Side effects (record, export, external file write) must not occur inside reversible atomic batch. `expectedRevision` handles concurrent GUI/terminal operations. Tests: duplicate ID, stale revision, plugin ambiguity, cancellation, graph cycles, undo/redo and save/reopen, engine restart, GUI/CLI parity, bounded message size and unauthorized access. Ratify engine capabilities and protocol schema before implementation. No implemented endpoint is implied by this file.

Rust typed command/event structures are the implementation default; wire schema stays language-neutral and versioned. All clients, including Ratatui TUI, use the same snapshot/delta, command IDs and undo semantics. No Rust ABI across process boundaries; use versioned IPC or narrow reviewed C ABI.

## Implemented v1 preview

`xyn-control` provides the single-writer session, Unix transport and MCP stdio bridge. The route set below is the implemented draft. The wider method table above describes the target contract.

| Route | Arguments and result |
|---|---|
| `project.get` | Empty arguments. Returns the in-memory tracks and routes keyed by ID, with the revision in the response envelope. Each track has an `effectChain` list of instance IDs in processing order. |
| `project.save` | `path`, relative to the configured project root. Atomically replaces the project file at the current revision. |
| `project.open` | Root-relative `path`, optional `readOnly` and `takeOverStaleLock` booleans. Validates the checkpoint and journal, restores the model and clears undo and redo. |
| `track.create` | `trackId`, `name`. Creates a track with unity gain and recording disarmed. |
| `track.set` | `trackId` and one or both of `arm`, `gainDb`. |
| `fx.add` | `trackId`, `instanceId`, `pluginId`. Creates one plugin instance owned by the named track. Optional zero-based `slot` inserts at that position. The default appends. |
| `fx.move` | `trackId`, `instanceId`, `slot`. Moves an instance to a zero-based position in the resulting chain. |
| `fx.bypass` | `trackId`, `instanceId`, `bypass`. Sets the bypass state and preserves the instance, parameters, order and routes. |
| `fx.remove` | `trackId`, `instanceId`. Disconnect all plugin input and sidechain routes targeting the instance first. |
| `fx.parameters` | `trackId`, `instanceId`. Returns the adapter's list of `parameterId` and `name` pairs for that instance. |
| `fx.setParam` | `trackId`, `instanceId`, `parameterId`, normalized `value` from 0 through 1. |
| `fx.setParamValue` | `trackId`, `instanceId`, `parameterId`, and display `value` as a string. Requires a matching registered plugin manifest. |
| `route.connect` | `routeId`, `source`, `destination`. A source is a `device` or `track` port. A destination is a `track`, `plugin`, or `sidechain` port. All carry `channel`; plugin and sidechain ports also carry `instanceId` and `bus`. |
| `route.disconnect` | `routeId`. Removes one connection. |

Clients supply canonical lowercase UUIDs for tracks, instances and routes. A plugin instance can accept multiple routes on distinct inputs. An instance on a different track has its own ID and parameter state. The engine adapter validates available devices, descriptors, parameter IDs and bus/channel bounds. The session validates ownership and rejects track cycles, including cycles through sidechains.

A mutation can supply `expectedRevision`. A stale revision returns `REVISION_CONFLICT` with the current revision. The session remembers the last 128 mutation receipts. A caller can retry a lost response using the same request ID and identical request; if a transient failure needs another execution, send a new request ID after refreshing state.

### Project files

The host enables both routes with `Session::with_project_store(RootedProjectStore::new(root)?)`. Without a configured store, both return `UNSUPPORTED`. Select an existing, host-managed project directory. Paths use slash-separated relative components. Empty components, `.`, `..`, absolute paths and symlinks are rejected. The rooted store resolves each directory without following links and performs file operations relative to the open directory descriptors. Checkpoint reads and writes allow 4 MiB plus 284 bytes.

Save serializes the project model, including tracks, effects, routes, sends and timeline, in a JSON envelope with `schemaVersion: 12` and the last applied `revision`. A mode 0600 temporary file in the destination directory is synced before rename, and the directory is synced afterward. Save leaves the revision and history unchanged. If the directory sync fails, the rename may already have published the new file. Save and open are unavailable inside transactions.

Open rejects corrupt files (including duplicate object fields or map keys), unsupported versions and invalid model state before asking `EngineControl::restore_project` to replace the engine state. A validation or engine error leaves the project, revision and history unchanged. Successful open replaces the model and clears history. Opening a version 1 file preserves tracks and routes and initializes empty pattern and clip maps. The next save writes schema 16. Undo history, request receipts and opaque plugin state stay outside the checkpoint.

### Snapshot and delta events

Send `events.subscribe` with optional `fromSequence` and `kinds`. The
first frame is the applied response with the current revision and
`result.sequence`. Later frames contain `{sequence, revision, type, payload}`.
The framing limit is 1 MiB. Session sequences start at one. Subscribers may
filter for `model`, `transport`, `history`, `project`, `engine`, `render`,
`meters`, `record.take` and `record.warning`. Each kind may appear at most
once. Resync markers are
always delivered. Daemon shutdown sends the terminal `shutdown` marker
regardless of the event filter. Subscription is available on read-only
projects.

The session keeps the last 1,024 events. A resume cursor is the last sequence
the client consumed. A retained cursor replays subsequent events once before
the live stream. A cursor older than the available history or ahead of the
session yields one `resync` at the current revision and sequence. Clients
should use `project.get` to refresh, using its paging rules when necessary.
A client can subscribe before fetching the snapshot and ignore queued model
events already represented by its revision.

Model payloads contain `commands`, the normalized reversible edit list.
Transport payloads contain the acknowledged state. History payloads identify
undo or redo and the new history depths. Project payloads identify save or
open. On open, the server discards pending deltas for the previous project,
sends the `project` and `resync` boundary frames to existing subscribers,
then closes those streams.

A session allows 16 subscriptions. Each gets a 256-event live queue
independent of the retained replay. On overflow, the subscriber discards its
pending backlog and next receives `resync`. Consecutive gain-only edits to
the same target under the same gesture ID replace the earlier delta if it is
still queued. The replay ring retains both. The control thread publishes in
O(subscribers) after preparing the payload. Replay capture is O(retained
events + subscribers). Disconnect drops pending references in O(backlog).
Socket writes run on independent workers and a stalled client cannot block
publication. Closing the client or shutting down the session ends delivery.

MCP `xyn_events_subscribe` uses the same filter. The bridge acknowledges the
tool call before forwarding events as `notifications/message` with level
`info` and logger `xyn.events`. Each bridge has one subscription. It forwards
one event at a time, so a blocked output uses the native queue and resync rule.
A native event read error ends the subscription and sends a terminal
notification with level `error` and data code `EVENT_STREAM_ERROR`. A
successful replacement closes the old feed before acknowledging the new
filter. Validation errors keep the old feed. At the native subscriber cap,
the bridge closes the old feed and retries for its slot. If that retry
fails, the tool error states that the previous subscription was closed.
Stdio writes have a one-second deadline per JSON line. A failed write stops further request dispatch and
wakes the stdio reader even when stdin remains open.

### Connection capabilities

The owning user's native socket admits ordinary full-access requests. A client
can send `session.restrict` as its first frame with a `capabilities` array. It
can send up to eight restriction frames. One three-second deadline covers
the restriction exchange and reading the application request. Each
restriction must be a subset of the connection's current authority. A request to
add a missing capability is rejected and the current scope stays in effect.
The normal request limit and event-stream behavior still apply. Scopes live
only on the connection and are available with read-only projects.

| Capability | Routes |
|---|---|
| `read` | Project snapshot, preview, bundle audit and snapshot listing, mixer latency, effect parameter discovery, event subscriptions |
| `edit` | Reversible edits, transactions, undo and redo |
| `transport` | Play, stop, record, seek and transport tempo |
| `project` | Open, save, save-as, named snapshot creation and restoration, and start an empty unsaved project |

The server checks permission before dispatch or receipt lookup. Denials return
`PERMISSION_DENIED` with the missing capability and current revision. Recording
also requires an armed track and a writable project. Stop a pending
recording before opening another project, starting a new project, or
restoring a snapshot. Every successful Stop collects any completed takes.
`project.new` restores the
empty model before dropping the old file handle and clearing history, and ends
subscriptions with the same boundary as open. Its work is bounded by the old
model and history released on success.

The MCP bridge defaults to `read,edit`. The user may set an explicit scope with
`xyn-control-mcp --scope read,edit,transport`. The bridge narrows each native
connection before using it, including event subscriptions. Tool discovery
lists allowed tools and direct calls are checked by the native server.

### Transaction preview

Send `project.preview` with the same transaction ID, 1–32 command entries
and optional `expectedRevision` as `project.transaction`. Preview requires
`read`. The result contains `wouldApply`, the proposed revision (current
revision on failure), and a `diff` with `added`, `removed` and `changed`
objects. Entries identify a collection and its stable ID where applicable,
and changes include the changed field names. The diff includes up to 128
entries and describes the full result with `total` and `truncated`.

Preview runs the real transaction's staging, normalization, validation and
size checks against a copy, including preparing the prospective journal
record when a project file is attached. Staging takes O(model bytes + input bytes + sum
of edit costs), and the diff takes O(model bytes + map lookups). Failed
validation returns the transaction's error inside the preview result. An
absent or empty `commands` array returns a forecast with `wouldApply: false`,
an empty diff and `INVALID_ARGUMENT`. Engine
acknowledgment and journal I/O take place only during application. Preview
leaves the active model, revision, history, journal and mutation receipts
untouched. Asset registration previews hash at most 16 MiB in total per
request. A larger verification returns `RESOURCE_LIMIT` in the forecast.
CLI examples include `xyn run --dry-run edit.xyn`,
`xyn --dry-run -c 'ch2 vol -6'` and `:preview ch2 vol -6` in the REPL.

### Transport and integration

The native service uses `LocalListener::bind` with a private runtime directory, normally `$XDG_RUNTIME_DIR/xyn`. It binds `control.sock` with mode 0600 inside the mode 0700 directory. Run the accept loop on the control side and call `serve_client` with the stream and a single `Session<Engine>`. An ordinary connection carries one request and one response. Event subscriptions keep the stream open. The native server replies with `RESOURCE_LIMIT` for oversized headers and `INVALID_ARGUMENT` for truncated or malformed frames when the peer can receive a response. Error messages are capped at 512 UTF-8 bytes. Each frame has a four-byte unsigned big-endian payload length followed by UTF-8 JSON, with a 1 MiB payload limit. Track names and other validated labels accept up to 128 Unicode scalar values, matching the MCP label schema.

The adapter implements `EngineControl`. Application must be atomic from the session's perspective. Only acknowledge a mutation after the adapter has applied it. An adapter error must guarantee the command cannot apply later. For callback-bound changes, prepare resources on the control side and pass fixed-size, `Copy` commands and acknowledgments through the preallocated `rt::channel`. The audio endpoint processes at most one command per call in O(1) queue work. A full command queue returns the unsent command to control. A full acknowledgment queue leaves the next command queued and skips the callback. An empty command queue returns immediately. The audio drain takes a borrowed callback so it cannot free captured resources when it returns. Prepare its state before the audio loop and transfer the endpoints and callback state back to control for teardown. The adapter owns any pool of prepared graph resources and reclaims them off the audio thread.

Run `xyn-control-mcp [/absolute/path/to/control.sock]` as a local MCP stdio subprocess after starting the native service. It speaks MCP 2025-06-18 and maps tool calls to the same native routes. An oversized input line yields JSON-RPC error `-32001` and is discarded through its newline. String JSON-RPC IDs are limited to 128 UTF-8 bytes. Invalid IDs receive an error with a null ID. Tool names prefix the route with `xyn_` and replace dots with underscores, for example `xyn_fx_setParam`. Mutating tools accept optional `expectedRevision` and `requestId`. Native and MCP clients share the same revision. This preview ships only Unix socket and stdio transports. A non-local transport would require explicit configuration and token authentication.

This branch tests against a mock adapter. A production engine or RXLA MCP adapter supplies device, plugin and audio behavior. Creating a track called “Dusty snare” and configuring an effect exercises the control workflow. Rendering or recording audio requires that adapter.

### Dependency provenance

`rtrb` 0.3.6 provides the bounded SPSC queue. Its crate manifest declares MIT OR Apache-2.0. The MIT option is compatible with AGPL-3.0-or-later. The registry checksum is pinned in `Cargo.lock`. [Upstream source](https://github.com/mgeier/rtrb)

`rustix` 1.1.6 provides safe descriptor-relative filesystem operations for project storage. The MIT option declared by `rustix` and each newly locked transitive crate is compatible with AGPL-3.0-or-later. [Upstream source](https://github.com/bytecodealliance/rustix)

### Atomic transactions

Send `project.transaction` with a nonblank envelope `transactionId` of up to 128 Unicode scalar values and an `args.commands` array of objects containing `command` and optional `args`. The MCP tool takes `transactionId` alongside `commands`. Transactions contain 1–32 reversible edits and remain subject to the 8192-byte mutation receipt limit. Queries and nested transactions are rejected. Malformed entries and failures tied to a specific edit include its zero-based index in the structured error's message as `command[index]`.

The session validates the entire batch on one staged project. The adapter receives it once through `EngineControl::apply_transaction` and must either apply the entire batch or leave its state unchanged. The revision advances once on success. Retries use the same request ID and identical envelope.

### Reversible history

`project.undo` and `project.redo` accept empty arguments. `project.get` reports `undoDepth` and `redoDepth`. History retains up to 16 revisions. Each applied edit or transaction stores one reversible record and a new edit clears redo. Consecutive gain-only `track.set` or `fx.setParam` edits with the same explicit `gestureId` and target share one undo record. With `gestureId`, `track.set` requires `gainDb` and forbids `arm`. Each acknowledgment still advances the revision. Undo and redo require the adapter to atomically restore the validated prior or next snapshot through `EngineControl::restore_project`.

`track.remove` accepts `trackId` and requires all incoming and outgoing routes, including plugin and sidechain inputs, to be disconnected first. Undo restores the removed track and effects under their original IDs.

`track.clone` accepts `sourceTrackId`, `newTrackId`, and an optional `name` (defaults to the source name). Supply `instanceIds` mapping each retained instance to a fresh UUID, and `routeIds` mapping each source outgoing route to a fresh UUID. Omit maps when empty. Optional `exceptInstanceIds` omits named source instances. The clone retains gain, effect order, bypass and parameters, starts disarmed, and copies outgoing connections to their current destinations. Incoming connections stay on the source. The adapter receives the clone request as one edit and is responsible for independent engine-owned plugin state.

### Patterns and clips

All timeline positions are integer ticks at 960 ticks per quarter note. A step is one sixteenth note (240 ticks) and a bar is four quarter notes (3840 ticks). Pattern and clip IDs are caller-supplied canonical UUIDs.

| Route | Arguments and behavior |
|---|---|
| `pattern.create` | `patternId`, `name`, optional `lengthSteps` (1–256, default 16). Creates a silent pattern. |
| `pattern.setSteps` | `patternId`, `steps`. Replaces the velocities and sets the pattern length to the array length (1–256). Velocity 0 is a rest, 1–127 is a hit. Changes that would truncate notes or overlap clips are rejected. |
| `pattern.setNotes` | `patternId`, `notes` (up to 64). Each note has `startTick`, positive `lengthTicks`, MIDI `pitch` (0–127) and `velocity` (1–127). Notes must fit within the pattern. Different pitches may overlap. |
| `clip.place` | `clipId`, `trackId`, `patternId`, and exactly one of `startTick` or zero-based `bar`. Clips cannot overlap on one track. Adjacent clips are allowed. |
| `instrument.set` | `trackId`, `sampler` (`null` clears). Replaces an instrument track's whole Xyn Sampler definition: `zones`, 1–128, in priority order. A zone is the Xyn Sampler plug-in's own state zone (`crates/xyn-plugin-wrap/src/state.rs`, snake_case), except that it names its sound by `sha256` (a registered asset hash) and has no `asset` path. Fields: `sha256`, and optional `root_key` (default 60), inclusive `keys` (default `[0,127]`) and `velocities` (default `[1,127]`), `gain` (linear), `pan` (-1–1), `coarse_semitones` (±48), `fine_cents` (±100), `trim` and `loop_points` (half-open source frames; loops need `gated`), `reverse`, `gated` (default false: one-shot), `choke_group`, `envelope` (`attack_ms`, `hold_ms`, `decay_ms`, `sustain` 0–1, `release_ms` required; `delay_ms` and the three `*_tension` optional), `start_offset` (0–1), `ping_pong`, `declick` (`generic`, `transient`, `smooth`, `off`), and the objects `effects`, `modulation` and `filter`, which the plug-in validates when the engine loads it. Until the sampler plug-in that reads them ships (#127), the Maolan adapter refuses `start_offset`, `ping_pong`, `declick`, `effects`, `modulation`, `filter` and envelope delay or tension with `Unsupported`, as the export does. `NotFound` for an unknown track or unregistered asset, `Unsupported` for a non-instrument track or one whose `pluginId` is not `org.xynos.sampler`. One undo step. |
| `instrument.setSample` | `trackId`, `asset`. Shortcut for `instrument.set` with one gated zone over the whole sample (`{"sha256": asset, "gated": true}`). XynScript: `instrument.setSample(track, "hash")`. |

Snapshots and checkpoints contain `patterns` and `clips` maps keyed by ID, and an instrument track's definition as `tracks.<id>.sampler` (schema 15). Clips store canonical `startTick` and refer to the pattern's current length. These edits can be used in a transaction and undone. Removing a track removes its clips while retaining the shared patterns. The Maolan engine adapter plays pattern clips on instrument tracks through the track's Xyn Sampler, and plays the enabled `loop`.

### Transport

`transport.play`, `transport.stop` and `transport.record` take empty arguments. Record requires at least one armed track. `transport.seek` takes an integer `tick` from 0 through 4294967295 at 960 PPQ. `transport.setTempo` takes a finite `bpm` from 20 through 400, inclusive.

`transport.setPlayMode` is FL Studio's pattern/song switch. `{"mode":"song"}` plays the playlist. `{"mode":"pattern","patternId","trackId"}` loops that pattern from tick 0 on that instrument track, over the pattern's length, ignoring the playlist and the loop region. Pattern edits are heard at once; other edits keep the mode. The switch moves the playhead to 0, and the response's transport event reports the engine's acknowledged position. When an edit, undo, restore or open removes the pattern or the instrument track, both the session and the engine fall back to song mode and a transport event reports `playMode` song. `NotFound` for an unknown pattern or track, `InvalidArgument` for a track that is not an instrument track; an engine without pattern mode answers `Unsupported`. The mode is outside undo and the saved project, and `project.get` and transport events report it as `playMode`.

`EngineControl::transport` returns the acknowledged `mode`, `positionTicks` and `bpm`. The response and `project.get` expose the state the engine actually applied, including a potentially adjusted seek position. Until the first acknowledgment, `project.get` reports `transport: null`. This is the last acknowledged position, not a live playhead feed. A refusal preserves the previous state and revision. Successful actions advance the revision once and use normal request ID receipts. Transport is outside undo/redo, transactions and project checkpoints. The adapter's graph restore must preserve transport and may refuse a graph replacement it cannot safely perform. Engine implementation and audio capture are outside the mock preview.

### Robustness checks

A stable Rust property test runs 96 generated edit sequences, with up to 13 random edits after three seed tracks so every edit fits within the undo window. It checks atomic rejection, acyclic routes, monotonic revisions and undo back to the initial model. The framing tests run seven malformed Unix cases and nine malformed MCP cases, including oversized input, truncation, invalid JSON, type errors, unknown routes and recursion limits. They check bounded errors and successful requests after bad messages where the stream remains open.

### Real-time boundary checks

The queue tests count allocations and frees on the measured thread. They cover successful handoffs, full and empty queues with no peer making progress, and control-thread teardown of both queue storage and callback state. A watchdog bounds the liveness test. The pinned queue uses bounded cached-index and atomic operations. The adapter is responsible for ensuring its callback does bounded work without allocation, locks or syscalls.

Run the mock benchmark with `cargo bench -p xyn-control --bench control_latency --locked`. It measures JSON request parsing through acknowledged gain apply on a 16-track model with prefilled history and receipts. Criterion estimates throughput timing, and the benchmark separately prints p50, p95 and p99 across 10,000 individual requests. The mock drains and acknowledges inline. These measurements omit socket I/O, thread scheduling, audio-block waits, devices and plugins.

### Plugin parameter manifests

A version 1 manifest describes a descriptor ID, display name, role, exact compatible plugin versions, track ownership, MCP parameter-control support, input buses and parameters keyed by stable ID. The host registers a manifest with `Session::register_plugin_manifest(manifest, installed_version)`. Registration rejects unknown schema versions, version mismatches and invalid descriptors. Main and auxiliary bus numbers share an input namespace. Sidechains have their own namespace. Bus metadata describes the plugin's declared capabilities. The engine adapter remains responsible for actual port negotiation.

`fx.setParamValue` accepts examples such as `-24 dB`, `5:1`, `100 %`, `2 kHz`, `0.01 s`, `6 st`, and a bare number for a unitless parameter. Suffixes are case-insensitive and may immediately follow the number. Frequencies normalize from Hz and times from ms. Ratios divide two positive finite terms. The manifest gives the display range, continuous or integer type, and linear or positive logarithmic mapping. The session rejects wrong units, invalid ratios, non-finite numbers, wrong types and out-of-range values before converting to normalized values. The engine receives the existing `fx.setParam` command. The display route participates in undo, gesture coalescing and transactions. Unmanifested plugins continue to use normalized `fx.setParam`.

Saved projects store normalized values. The host associates manifests with installed versions at runtime. The CC0-1.0 compressor and EQ fixtures model these declarations for tests. They do not contain plugin binaries.

### XynScript request planning

`xyn_script::lower` takes source, an applied `project.get` response, host-provided channel and descriptor bindings, a request ID, and a fresh UUID provider. It returns one revision-checked request. The caller dispatches it through the Control API. Planning performs no file, network or OS operations on behalf of the script.

The supported subset includes insert, FX add/remove/replace, track routing, manifested compression, channel clone with optional exclusions, and the quick forms `ch2 vol -6`, `ch2 add egg` and `bpm 140`. Model edits become one `project.transaction` with one undo record. The planner limits scripts to 32 statements and 32 emitted edits and checks a cooperative 250 ms planning deadline. The native transaction retains its existing byte limit. `bpm` is a standalone `transport.setTempo` request because transport actions are outside transaction history. Channel slots and plugin aliases are supplied by the host, and channels cloned within a script are available to its later statements.

The parser records half-open UTF-8 byte spans. It treats compact fractions as durations in named `duration` and `length` arguments (and quick `recall` syntax). Elsewhere fractions follow division precedence and associativity. Spaced slash always divides. Parsing a construct does not imply an executable Control API operation.

### Xyn CLI

The `xyn` client uses the native socket and the current `project.get`
snapshot. `xyn run` and `xyn -c` dispatch the planner's revision-checked
request once. REPL undo and redo use `project.undo` and `project.redo` on the
same live session. Quoted track references resolve by ID first, then by unique case-sensitive snapshot name.
For socket selection and the host-supplied bindings format, see the
[Xyn CLI guide](../crates/xyn-cli/README.md).

### Mixer buses, sends and latency

| Route | Arguments and result |
|---|---|
| `track.create` | `trackId`, `name`, optional `kind` of `audio` (default) or `instrument`. |
| `bus.create` | `trackId`, `name`. Creates a bus with the usual insert chain and fader. |
| `send.add` | `sendId`, `sourceTrackId`, `targetBusId`, `tap` (`preFader` or `postFader`), `gainDb` (−144 through +24 dB). |
| `send.set` | `sendId` plus one or more of `targetBusId`, `tap`, and `gainDb`. |
| `send.remove` | `sendId`. |

Every project has one master. Its ID is in `project.get.result.masterTrackId`. The master is the final output and cannot be removed, cloned or used as a route or send source. Buses and master cannot be record-armed. A track or bus without an explicit normal output routes to master. Sends and sidechains leave that main output intact. Both send taps are after the source inserts. The adapter uses the tap to take the signal before or after the fader. Remove a track's incoming and outgoing sends before removing it. Clones retain the source track kind and copy explicit output routes under fresh IDs. Sends stay with the source.

All mixer edits are reversible and can be batched. Normal track routes, plugin input routes, sidechains and sends share one directed graph. A rejected cycle returns `INVALID_ARGUMENT` with `error.cyclePath`, a closed sequence of track UUIDs beginning with the proposed edge's source. Batch errors retain this field with an indexed message. Cycle checking is O((tracks + edges) log tracks), with linear temporary space.

`EngineControl::plugin_latency_samples` supplies current instance latency off the audio thread. Adapters report current samples after an acknowledged edit and after a runtime latency change. The model treats bypassed instances as zero-delay. The dedicated `mixer.latency` query recomputes the estimate on each read. Its result contains `pluginLatencySamples` by instance ID, `routeDelaySamples` and `sendDelaySamples` by edge ID, and `tracks` by track ID. Each track reports `pathLatencySamples` (longest uncompensated path from its input to master output), `outputLatencySamples` (compensated arrival at its output), `inputDelaySamples` (delay for local input), and `masterDelaySamples` (delay on its implicit master edge, or null). Routes into a plugin align at that insert's input, including sidechains. Device sources enter the model at sample zero. The pass uses topological order in O((tracks + edges) log tracks + (effects + edges) log effects), with linear temporary space. This is control-plane alignment data for the adapter.

Schema 3 stores track kinds and sends. Opening schema 1 or 2 preserves existing IDs and assigns legacy tracks the audio kind, finds an unused ID for the master, and starts with no sends. Graph latency is derived from the engine and stays out of checkpoints.


### Project journal and writer lock

A successful writable open or save attaches the session to the selected checkpoint. The first save starts journaling an unnamed project. While attached, each acknowledged model edit or transaction gets one record. Transactions contain the normalized reversible routes. Undo and redo record their validated model replacement, including when the history entry predates the checkpoint. Transport and queries have no journal records. A project's journal stays at `.xyn-journals/<checkpoint filename>` beside the checkpoint. The directory and file are private, and sidecar access uses the same descriptor-relative path rules as the checkpoint.

Each line contains an eight-digit hexadecimal CRC-32/ISO-HDLC, one space, and compact JSON followed by a newline. The checksum covers the exact JSON bytes. Each record names its base checkpoint revision and checksum, preceding durable revision, applied revision, and edit. The service prepares and bounds the record before asking the engine to apply an edit. After application it appends and fsyncs on the control thread before returning `applied`. If the process dies before the sync and reply, the in-flight edit can be missing or present on recovery. The journal is limited to 32 MiB and 4096 records between saves. Preparation and append take O(record bytes) plus a synchronous storage flush.

Open checks the record and checkpoint checksums, revision chain, allowed routes and model invariants. Recovery stops at the first torn, corrupt or invalid record and applies the valid prefix to the saved data. The engine receives one restore, after validation. A writable open trims the tail after the engine restores successfully. A read-only open leaves the files untouched. The response reports `recoveredEdits`, `readOnly` and any `journalWarning` when there are records, a warning or read-only access. The revision becomes the greater of the recovered revision and the next local revision. Legacy schemas 1 through 3 use a saved revision of zero. Open clears history as before. Recovery takes O(checkpoint bytes + journal bytes + sum of model validation costs).

Checkpoint save syncs the temporary file, atomically renames it, syncs the directory, then clears and syncs the journal. Save includes optional `journalCoverage` in the same atomic checkpoint. It records the replaced checkpoint's revision and CRC-32, the last included journal revision, and the byte length and CRC-32 of the included journal prefix. If a crash occurs after rename, open discards the old journal only if it matches that coverage and revision chain exactly. A higher checkpoint revision alone provides no coverage, and checkpoints written without this metadata cannot prove coverage. If a journal belongs to a different checkpoint and has unaccounted-for records, open reports and preserves it and blocks further edits. Save on the attached project explicitly replaces that recovery data. Save to another path refuses to overwrite a pending destination journal. If an append fails after the engine applied an edit, the response stays `applied` with `result.journalWarning`. The live revision advances and later edits are refused until a successful save. A failed journal clear after checkpoint publication returns a durability warning and blocks further edits until cleanup succeeds. A retry clears the covered journal against the published checkpoint.

A writer holds a nonblocking exclusive filesystem lock on `.xyn-locks/<checkpoint filename>`. A clean close clears the marker before releasing the lock. A live lock returns `PROJECT_LOCKED`, including when takeover was requested. An unlocked but nonempty marker from an interrupted process or previous boot returns `STALE_PROJECT_LOCK`. Set `takeOverStaleLock: true` on a writable open to acquire the file and recover it. Read-only open acquires no writer lock and refuses model edits, undo, redo, save and record. Locks apply to cooperating sessions on a local filesystem that supports advisory locks. A host implementing `ProjectStore` must supply journal-aware file handles through `attach` for session open and save.

`project.get` normally returns the entire model plus `masterTrackId`, transport and history depths.
When the snapshot is too large for one response, or with an explicit `cursor`, the result
contains `projectChunks` and `nextCursor`. Concatenate the UTF-8 strings in page order,
then parse the assembled snapshot JSON.
Pass the first page's revision as `expectedRevision` on every continuation. A null cursor ends the
snapshot. Clients can start with cursor zero and an explicit revision. Each page contains up to
128 KiB of JSON before string escaping. Changes during paging produce a revision conflict.

The bare XynScript selector `master` resolves the mixer master. Ordinary names, including quoted
`"Master"`, resolve only user tracks. Duplicate user labels still produce an ambiguity error.
Native graph commands address the master by `masterTrackId` like other UUID endpoints.

### Checkpoint and history size

The checkpoint file limit is 4 MiB plus 284 bytes. The 256 bytes cover the
schema version, revision and full journal coverage metadata, including their
largest encoded values. Reads, encoding and atomic writes use this file
limit. A file above the limit fails open with `LOAD_FAILED`. Reading and
writing take O(file bytes).
Checkpoint parsing requires object-shaped envelopes and project payloads at
each schema version. It rejects duplicate keys at every depth before migration
or engine restore. Parsing takes O(file bytes + object-key lookups) and linear
space within the input bound.

Open, single edits, transactions, undo, redo and journal replay share a
2 MiB limit on canonical project content, with a 28-byte allowance for the
empty scene fields. The physical file budget also covers the 48 fixed bytes
per stable note ID. The O(model bytes) check runs after migration and
validation, before engine restore or journal repair. Read-only open follows the same rule.
An oversized migrated model returns `RESOURCE_LIMIT` and leaves its checkpoint
and journal untouched. A staged edit that exceeds the limit returns
`RESOURCE_LIMIT` before changing the engine, model or journal.

A model at the 2 MiB limit can be saved at the attached path or a new path.
When the journal reaches its cap, save publishes a checkpoint and clears the
journal so edits can resume. If recovery preserved an incompatible journal
suffix, save to the attached path returns `IO_ERROR` and preserves both
files. Save to a fresh path can keep a copy of the recovered prefix.

A journal record can hold a full model plus 1024 bytes of record envelope.
The native frame limit is 1 MiB. Larger snapshots use revision-checked
`project.get` pages, and mixer latency is read through `mixer.latency`.

XynScript reserves `master`, `mixer` and numbered `channel` selectors in
alias declarations. A conflicting declaration fails at its source span before
the request is sent.

A checksummed record that exceeds the replay budget or uses an unsupported
format leaves the journal tail intact and blocks subsequent appends. Recovery
reports the reason and restores the valid prefix.

Journal recovery verifies framing and CRC-32 before classifying an oversized
record as incompatible. Checksum work is O(line bytes) up to twice the record
limit, which covers two records joined by a damaged newline. A checksum
mismatch or a line beyond that bound is corrupt. JSON parsing still uses the
single-record limit. A checksummed oversized record within the checksum bound
is preserved for recovery.

### Assets, audio clips and tempo map

- `asset.register` takes canonical lowercase `sha256`, a root-relative `path`, `sampleRate` (8000–384000 Hz) and positive source `frames`. The control layer checks the actual SHA-256 of a regular file opened without symlinks or traversal under the configured project root. The path limit is 4096 bytes and file limit 1 GiB. This model preview takes audio format metadata from the host and hashes the file without decoding it. Recovery validates registry metadata and references without reading source files. An adapter must check availability and integrity before using an asset.
- `audioClip.place` takes `clipId`, `trackId`, `assetSha256`, `startSample`, `offsetSamples` and positive `lengthSamples`. All three sample fields are in the asset's sample rate. Placement is absolute elapsed time. An optional `fades` object carries the
  existing source anchors `startSample` and `endSample` and their `fadeIn`
  and `fadeOut` curves. Trim replaces offset and length and optionally `startSample`. Split takes `atSample` relative to the clip start and two fresh IDs (`leftClipId`, `rightClipId`). It partitions the timeline and source ranges without dropping or duplicating samples.
- `audioClip.fade` replaces both fades (`fadeIn`, `fadeOut`). Supply length and `linear` or `equalPower` curve for each selected fade. The model anchors the envelope to the source bounds at the time of the edit, so trim and split preserve fades at the same source samples. No audio edit writes the asset.
- `tempoMap.set` replaces the 1–128 ordered `points` starting at tick zero. Each point has `tick`, integer `microsPerQuarter` (150000–3000000) and meter `numerator` (1–32) and `denominator` (power of two up to 32). Default tempo is 120 BPM in 4/4. Tick-to-sample conversion sums exact elapsed time across segments and floors once. Sample-to-tick returns the greatest tick whose mapped sample is at or below the input. Supported sample rates guarantee distinct sample positions per tick. Meter changes do not alter conversion. The existing `clip.place.bar` shorthand retains its fixed 4/4 interpretation. `transport.setTempo` changes only acknowledged transport tempo. The model tempo map is persistent and reversible.
- Audio clips and tick-based pattern clips share one overlap check per track. Exact rational times let adjacent clips meet without rounding gaps. A tempo edit is refused if it would create an overlap. The check takes O(clips × tempo points + clips log clips), plus map lookups. Split is O(log clips). Both model registries cap their size at 1024 entries.

Schema 5 adds `assets`, `audioClips` and `tempoMap`. Schema 4 migration initializes empty registries and the default tempo map. Historical journal undo and redo records without a model version use schema 4.

Save refuses registered asset paths and existing files that do not decode as
valid XynOS checkpoints. The destination check reads through the same anchored
project handle used for the atomic write. Save can replace a valid older
checkpoint whose model grows past the open limit during migration.

### Automation lanes

`automation.setPoints` replaces one lane. Its `target` is
`{kind:"trackGain",trackId}` or `{kind:"pluginParameter",trackId,instanceId,parameterId}`.
Supply `curve` (`linear` or `step`) and 1–256 `points` with strictly increasing unsigned
`tick` positions and normalized numeric `value` in 0–1. Track gain also accepts dB strings
and normalizes across the −144 to +24 dB fader range. Plugin display strings use the registered
parameter manifest and its unit conversion. Normalization happens before engine application and
journaling. `automation.clear` removes a lane by target. All edits work inside transactions and undo.
Removing a plugin or track removes its lanes in the same edit. Undo restores them.

Snapshots and schema 6 checkpoints store normalized `automationLanes` by target key
(`gain:<trackId>` or `fx:<instanceId>:<parameterId>`). Schema 5 opens with empty lanes.
The project supports up to 256 lanes, subject to the snapshot byte limit. Insertion is O(points +
target lookup), and removal of a track or effect scans the lanes once.

`AutomationCurve::evaluate` holds endpoint values outside the lane, holds the previous value for
step interpolation, and interpolates normalized values for linear curves. Evaluation takes
O(log points). `render` evaluates a caller-supplied tick for each block into an equally sized
buffer in O(blocks log points), with O(1) scratch space and no allocation, locks or syscalls.
An engine adapter can use this function with its scheduled block ticks.

Track clone copies gain automation and remaps plugin lanes to the new
instance IDs. It skips excluded effects. The copied points are independent.
The staged clone uses normal lane validation and capacity checks. A failure
leaves the original project intact.

### Untrusted input bounds

Native messages and MCP input lines are capped at 1 MiB. Before JSON
deserialization, the raw structure scan limits nesting to 64 containers, each array or
object to 4096 items, and each encoded string to 24 KiB excluding quotes. The scan is
O(input bytes), uses a 64-entry stack, and leaves syntax validation to the JSON parser.
Native structural violations return `RESOURCE_LIMIT`. MCP returns `-32001` and can
resume at the next line. Native frame reads and writes have independent three-second
deadlines. The native service keeps mutation receipts only for requests that fit the
8192-byte mutation cap. Direct tempo-map and automation point replacement use a
16 KiB cap so the full supported numeric point arrays fit. Transactions retain
their 8192-byte cap. Paths are root-relative and limited to 4096 bytes.

Project open reads at most 4 MiB plus 285 bytes for the checkpoint, and 32 MiB plus one
byte for the journal. These bounds include one extra byte to detect an oversized file.
A journal accepts at most 4096 records, each at most the checkpoint file
limit plus 1024 bytes with checksum and metadata. It applies the same structural JSON limits per
record. Recovery stops at the first bad record, including a resource-limit violation.
Checkpoint arrangement validation builds the clip ranges once, then sorts and checks
them in O(clips × tempo points + clips log clips), plus map lookups. Overall recovery
work is proportional to input bytes plus the sum of bounded model validation costs.
Filesystem operations do not have a portable wall-clock deadline.

XynScript lexing stops at 64 KiB and 1024 tokens including the end marker. Parsing
applies the same token cap after compact fractions expand, and allows 32 recursive
expression levels. Planning retains its 32-statement and 32-edit limits and cooperative
250 ms deadline. Errors include UTF-8 byte spans.

Normal workspace tests include three control input properties with 96 cases each,
and one XynScript pipeline property with 96 cases using both arbitrary Unicode
and grammar fragments. These four properties use fixed seed `0x58594e19`.
They exercise native request framing, the mixer, project open, asset, clip, tempo
and automation routes, checkpoint and journal decoding, and XynScript
lexing, parsing and lowering. Deterministic tests cover resource-limit edges and
load the regression corpus from `tests/fixtures/hardening/`.

Native response parsing allows up to 4,128 entries per array or object to
cover 32 plugin inserts on each of 128 tracks and the master. Requests and
stored files retain the 4,096-entry cap. Both scans remain O(bytes) with
a fixed 64-entry stack, and the native 1 MiB frame limit is unchanged.

### XynScript arrangement and mixer commands

```text
bus "Room"
let plate = bus("Plate")
ch2 send "Room"
channel2.send(plate, -6db, preFader)
send("<send UUID>").sendSet(-12db, postFader)
send("<send UUID>").sendRemove()
sample("kick.raw").place(channel2, 0samples, 0samples, 240samples)
clip("<clip UUID>").trim(10samples, 200samples)
clip("<clip UUID>").fade(30samples, 10samples, equalPower)
clip("<clip UUID>").split(80samples)
channel2.automate(step, [[0, -12db], [960, 1]])
channel2.fx[1].automate(threshold, linear, [[0, -24db], [960, 0.75]])
channel2.fx[1].clearAutomation(threshold)
channel2.clearAutomation()
```

`sample` resolves an already registered path or SHA-256 from the snapshot. The planner
performs no filesystem access. Clip and send selectors use IDs from the snapshot.
A zero fade length clears that edge. Quick sends are post-fader at 0 dB. An alias
cannot shadow `master`, `mixer`, or a numbered `channel` selector. Scripts emit one
revision-checked transaction. The REPL's `:latency` query displays track path and
delay values and route/send compensation in samples. Tab offers bus targets in
send calls and plugin parameter IDs from the configured manifests. Send names
resolve among buses, while explicit IDs and aliases must identify a bus.
`mixer[n]` selects a track gain lane for automation.


### Keyboard mixer

`xyn-tui` uses the same revision-aware native client as `xyn`. The view reads
track gain, mute, arm and insert order from `project.get`. Gain nudges, mute,
arm, insert and remove use the corresponding control edits with the displayed
revision. Undo and redo use the service history. The mixer refreshes after an
acknowledgment or conflict and owns no transport state.

`track.set` accepts optional boolean `muted` alongside `arm` and `gainDb`.
A gain gesture may change only gain. The service applies mute through the
engine's existing command interface and journals it as a reversible edit.
The keyboard mixer pages inserts with PgUp/PgDn and keeps their absolute slot
numbers. A gain nudge that clamps to the current value leaves history intact.
Schema 7 stores muted tracks. Omitted mute is false, including in schema 6
checkpoints and older journals. Clone retains mute and starts disarmed.

### Piano-roll edits

Schema 8 gives every note a canonical lowercase UUID. For old models,
including historical journal replacements, migration derives UUIDv8 from
SHA-256 of `xyn.note:<pattern UUID>:<zero-based original index>`, taking the
first 16 bytes and setting UUID version and variant bits. Legacy
`pattern.setNotes` replaces a pattern's notes using the same derivation.
Step routes remain available.

`note.add` accepts `patternId` and `notes` with `noteId`, `startTick`,
`lengthTicks`, `pitch` and `velocity`. The other edits accept `patternId`
and `noteIds`. `note.move` takes signed `tickDelta` and `pitchDelta`,
`note.resize` takes `lengthTicks` and optional `anchor` of `start` or `end`,
and `note.setVelocity` takes `velocity`. `note.quantize` takes positive
`gridTicks`, `strength` from 0–100 and optional `mode` of `start` or
`startAndEnd`. `note.transpose` takes signed `semitones`. `note.duplicate`
takes `tickDelta` and one fresh ID per input ID in `newNoteIds`.
`note.remove` needs only the selection. Edit batches allow up to 512 notes
and are reversible, including in transactions. Failed bounds and overlap
checks identify the affected notes. Edits do not clamp pitches or crop notes.

Patterns hold at most 4,096 notes. The project limit is 65,536 notes and
the existing canonical model byte limit also applies. Edits maintain
`(startTick, pitch, noteId)` order in O((n+k) log(n+k) + patterns) with
O(n+k) staging space for n existing and k edited notes.
`pattern.notesInRange` selects starting ticks in `[startTick, endTick)` and
optionally filters inclusive `minPitch` and `maxPitch`. Pages contain up to
256 notes. Continue with `nextCursor` and the same revision. The query costs
O(log n + k) for k candidate starting ticks read in the interval.

`pattern.duplicate` takes the source `clipId`, a fresh `newClipId`,
`startTick`, optional `trackId` and a `mode`. A `linked` copy points to
the same pattern. An `independent` copy requires `newPatternId` and generates
fresh note IDs from that pattern ID. Clip `patternId` values show sharing in
snapshots. Clip overlap rules still apply. Independent copies default to
`<source> Copy`, with a numeric suffix to avoid existing names even under
case-insensitive selectors.

XynScript quick forms emit revision-checked transactions, for example
`notes Verse add("<note UUID>", 0, 120, 60, 96)`,
`notes Verse move("<note UUID>", 120, -1)`,
`notes Verse quantize("<note UUID>", 120, 75, startAndEnd)` and
`notes Verse transpose(["<note UUID>"], 2)`. The pattern reference can
be a name or UUID. Note commands and transactions using them allow up to
384 KiB of request data within the native frame limit.

### Session scenes and launch plans

Schema 9 stores ordered `scenes` and `sceneOrder`. Opening schema 8 adds
empty scene collections. `scene.create`, `scene.rename`, `scene.remove`
and `scene.reorder` manage up to 128 rows. Reorder takes a zero-based
`index`. `slot.set` takes `sceneId`, `trackId` and `content` containing
`kind: pattern`, `audioClip`, `stop` or `noChange`. Source cells take a
`patternId` or `clipId`. `slot.clear` removes a cell. Empty cells preserve
the current track state. Scenes and slot edits participate in transactions,
history and journal replay.

`session.launchSlot`, `session.launchScene`, `session.stopTrack` and
`session.stopAll` resolve a `quantum` of `none`, `beat` or `bar` and
optional `atTick` against the acknowledged transport position. A meter
change begins a new beat and bar. Tempo-only points affect sample time
without moving musical boundaries. Plans include the exact tick, elapsed
sample at the adapter's rate and one atomic source transition per track.
For the same track and boundary the later acknowledged plan supersedes
the earlier one. Stop and `session.backToArrangement` cancel later plans
on affected tracks. A full planning history reserves room for immediate
stops. The mock acknowledges intent. The engine callback is a control-thread
boundary and does not select a production playback engine.

`session.get` returns acknowledged overrides effective at `atTick` or the
last acknowledged transport tick. Launches, stops and return to arrangement
use the transport capability and writable sessions. They remain outside
undo and checkpoints. A project switch clears them. Track removal discards
its launches, including removal through undo or redo. The transport event
payload for an acknowledged launch includes its plan in `session`.
Planning takes O(tracks + tempo points) plus scheduling, and looking up
the overrides takes O(tracks × log transitions).

`session.capture` takes a `sinceTick`, optional `untilTick` within the
acknowledged timeline, and one fresh ID in `clipIds` per nonempty captured
segment, in track UUID then time order. It copies the elapsed one-shot portion
of each source into arrangement clips while preserving source offsets.
Audio uses the asset, source bounds and anchored fades acknowledged at
launch. Capture rounds the audio start up and the end down to whole
source-rate samples. The source offset advances by whole source-rate
samples elapsed since launch. Pattern clips accept optional `offsetTicks` and
`lengthTicks` within the pattern. Capture is one reversible edit, subject
to normal arrangement overlap rules, and journal replay stores its resolved
placement commands. Work is O(transitions + captured clips × model validation).

### Project bundles and named snapshots

`project.saveAs` takes a new root-relative directory ending in `.xyn`.
It creates a portable copy while leaving the current working project open.
The bundle contains `project.json`, `environment.lock.json`, content-addressed
`assets/<sha256>`, and `history/`. Save-as verifies asset bytes as it copies
them and atomically publishes the completed directory. Existing destinations
are refused. `project.open` accepts a bundle path or a bare checkpoint,
including schema 7. A regular file with a `.xyn` suffix is a bare
checkpoint. A bundle is a directory with that suffix and the required
contents. Its writer lock is inside the bundle and its journal is
`history/journal`. Bare checkpoints retain their original sidecars.
Use the bundle path to open or save; its checkpoint and snapshot internals
have no direct project route. Saving into an existing bundle requires
its active writer handle acquired by opening that bundle.

The environment lock records the checkpoint revision, schema version,
adapter sample rate, asset hashes, and every referenced plugin descriptor.
Build hashes and manifest versions come from the host registry. Unknown
metadata is written as null. The host can register a manifest with its
installed SHA-256 build digest. Ordinary bundle saves refresh this metadata
and atomically replace the checkpoint using the journal protocol. Register
assets relative to the configured project root, including with a bundle open.
Schema 11 marks these links with `rootRelative: true`. Existing bundle
assets without a marker keep their bundle-relative paths. A save-as copies
both types of asset into its new bundle. The asset retains its earliest
known `originalPath` across exports so XynScript can select it by that
path, the stored path or SHA-256.

`project.snapshot.create` takes a plain `name` and stores the checkpoint,
revision and Unix timestamp in an immutable named copy. `project.snapshot.list`
returns up to 256 snapshots ordered by name. `project.snapshot.restore`
opens the selected snapshot as an unsaved project with fresh history and
retains its asset source. Use `project.saveAs` to publish it elsewhere. The
original checkpoint, journal and snapshot stay intact. Snapshot publication
is atomic and takes O(checkpoint bytes + snapshot count).

On open, unregistered plugin descriptors become placeholders. Snapshots
include `missing: true` on those instances and the mock restore receives
them bypassed. Parameter changes and enabling the unavailable instance are
refused. Removing or replacing a placeholder uses the normal FX routes.
Schema 10 can store an opaque `stateRef`. Checkpoint serialization retains
the descriptor, parameters, bypass setting and state reference. The missing
marker belongs to the current host and does not enter the checkpoint.

`project.audit` reports missing, changed or moved registered assets and
`missingPlugins`. A missing instrument includes `trackId` and `pluginId`.
A missing effect additionally includes `instanceId`. Moved files are located
by SHA-256 among regular
siblings, inspecting at most 4,096 directory entries. Audit returns up to
16 inspected entries per page. Continue with `nextCursor` and the same
revision. Healthy inspected assets are omitted, so a page may be empty.
Each page has a shared 16 MiB verification budget. If a file or a moved
candidate cannot be checked within the budget, the asset can be reported
as `unverified` and the scan can continue on the next page.
Audit takes O(bytes hashed + entries scanned) and leaves project state
untouched. Bundle and snapshot paths stay descriptor-relative with no
symlink traversal. File replacements and directory publications use
atomic rename and directory sync.

### Action registry

The protocol registry supplies route IDs, labels, one-line help, argument
schemas and capability requirements. MCP uses those descriptions and
schemas. `xyn --help` lists the routes, and `xyn call ROUTE JSON` calls a
route with a JSON object. `requestId`, `expectedRevision` and
`transactionId` in that object move to the request envelope, as in MCP.
`xyn call events.subscribe JSON` prints the acknowledgment and then one
compact JSON event per line, replay first, until the service closes the
stream or the user interrupts it. Its `expectedRevision` is checked like
any other: a stale revision returns `REVISION_CONFLICT` and opens no
stream, and `transactionId` is refused. The REPL offers `:help` and route
completion after `:call`; it refuses `events.subscribe`, which would block
it. Tests: `call_events_subscribe_streams_events_and_keeps_caller_request_ids`,
`call_events_subscribe_checks_the_expected_revision`.

The terminal help overlay and key hints use the registry's terminal actions.
Set overrides in `$XDG_CONFIG_HOME/xyn/keys.json` or
`~/.config/xyn/keys.json` as an object keyed by action ID, for example
`{"mute":"M"}`. An override replaces that action's default bindings.
Keys are unmodified printable characters, named arrows, Tab, Space,
PageUp, PageDown or F5. Esc and Ctrl-C keep their usual terminal behavior. Conflicting keys
are refused with both action IDs in the error.
The graphical shell keeps its own overrides in `xyn/shell-keys.json`
beside it, an object of scopes (`global`, `playlist`, `piano-roll`,
`channel-rack`, `control`, `light`, `title`, `pattern-picker`), each mapping a chord or
mouse gesture to a target or `"none"`; it writes every default to
`xyn/shell-keys.default.json` and never reads `keys.json`. Its PAT and SONG
keys and `view:transport.mode` (L) send `transport.setPlayMode`; PAT loops
the picker's pattern on the instrument track whose earliest clip places it,
else the selected or first instrument track. `view:pattern.next` and
`view:pattern.previous` (period, comma, and the wheel over the picker) step
the picker, and in pattern mode the transport follows it.

### Timeline loop, markers and meter

`loop.set` replaces the loop with `startTick`, `endTick` and `enabled`.
The end must follow the start. `loop.clear` removes the region. The engine
receives these model commands through the ordinary edit acknowledgment.
Transport notifications include the committed `loop` and `nextMarker`,
including after undo or redo. Mode, position and BPM come from the most
recent transport acknowledgment and are absent before that acknowledgment.

Use `marker.add` with `markerId`, `name` and `tick`. Move and rename
take the ID and new field, and remove takes only the ID. Projects support
1024 markers sorted by tick and then UUID. `transport.seek` accepts exactly
one of an integer `tick` or a `markerId`. The next marker is the first
marker strictly after the acknowledged position.

`tempoMap.setMeter` replaces the numerator and denominator at an existing
tempo point selected by `tick`, preserving its tempo. `clip.place` accepts
one of `startTick`, `bar` or `barInMeter`. Both bar indices start at zero.
`bar` retains the fixed 4/4 grid. `barInMeter` counts from the actual meter
map in O(tempo points), and each meter change starts a bar even after a
partial bar. Tempo-only points retain the current bar grid.

Schema 12 adds the loop and marker model fields. Schema 11 and earlier
open with no loop or markers. These fields are omitted when empty.

The CLI forms are `xyn call loop.set '{"startTick":0,"endTick":3840,"enabled":true}'`
and `xyn call transport.seek '{"markerId":"…"}'`. All timeline routes also
work with REPL `:call`. XynScript supports `loop.set(start, end, enabled)`,
`loop.clear()`, `marker.add(id, tick, name)`, `marker.move(id, tick)`,
`marker.rename(id, name)`, `marker.remove(id)`, `tempoMap.setMeter(tick,
numerator, denominator)`, `pattern(id).placeInMeter(track, bar)`, and the
standalone transport call `transport.seekMarker(id)`.

### Terminal editors

Tab cycles through the mixer, step grid and note list. The registry help
shows the bindings, and comma and period change the selected pattern.
Step edits send `pattern.setSteps` with the snapshot revision. Note edits
use `note.move`, `note.resize`, `note.transpose` and `note.quantize` with
stable IDs. The note grid is one sixteenth note.

The terminal subscribes before reading its initial paged snapshot. The
transport bar uses the snapshot and acknowledged transport events.
On resync the terminal opens a new event feed and reads the paged snapshot
again. Model updates refresh the editors and preserve selected IDs when
possible. Losing the control connection restores the terminal and exits.

### Daemon

`xynd` binds `$XDG_RUNTIME_DIR/xyn/control.sock` in a mode 0700 runtime
directory with a mode 0600 socket. Its default project root is
`~/XynOS/Projects`. `--projects ABSOLUTE-DIR` selects a different root.
An adapter can call `xyn_daemon::run` with an engine and a `DaemonConfig`.
The standalone binary runs the silent `NullEngine`. It acknowledges
transport and model edits, and refuses audio recording and plug-in hosting
with `UNSUPPORTED`. An existing plug-in instance can still be removed
from the model.

`service.paths {}` requires read scope and returns the daemon's resolved
absolute `projectsRoot` and `sampleImportDir` (the `Samples` child). It
works without an open project and while the engine is offline. Use the
sample directory to stage imports and send `asset.register` a path such
as `Samples/<sha256>.wav`, including while editing a bundle. The service
marks the asset `rootRelative` in the project. The route reports paths without creating directories or
accepting writes over the socket. The client can reuse its local WAV
conversion and the ordinary asset registration and transaction routes.
An unconfigured store returns `UNSUPPORTED` with `project storage is not
configured`. A store without an absolute path or with a non-UTF-8 path
returns `project root is not available` or `project root is not valid
UTF-8`, respectively.

The default socket scope grants all four native capabilities. The host can
set a narrower profile in `DaemonConfig`. A connection can narrow it
further with the existing `session.restrict` handshake.

The acceptor caps concurrent readers at 64, including subscriptions. Each
reader applies the native three-second framing deadline and submits one
decoded request at a time to the 16-entry control queue. Queue admission
and per-request reply routing cost O(1) beyond O(frame bytes) framing
and the command's normal dispatch cost. A full queue replies `BUSY`
with the latest committed revision. The request did not execute and may
be retried. The session and engine belong to one control thread. Readers
write their own replies, and subscription writers keep the existing replay,
queue and resync semantics without delaying edits.

#### Daemon lifecycle

`DaemonConfig::new` puts daemon state in `.xyn-daemon` under the project
root. The project API reserves this path component. Hosts can set an
absolute `journal_dir` in `DaemonConfig`. Its parent directory must exist.
The daemon takes the writer lock in that directory and a listener lock in
the runtime directory. Project journals retain their existing loose-file
or bundle paths. Before binding, the daemon reopens the selected checkpoint
in its remembered access mode and replays that project's journal. Restart
retains the recovered revision. An unnamed project needs an explicit save
to become the restart selection.

An existing Unix socket is probed with a nonblocking connect. A live or
saturated listener causes startup to exit as already running. An owned
socket that refuses the connection can be reclaimed after an inode check.
Regular files and symlinks at the socket path are refused.

When `NOTIFY_SOCKET` is set, `xynd` sends `READY=1` after recovery and bind.
With `WATCHDOG_USEC` enabled for this process, it sends `WATCHDOG=1` from
the control thread at half that interval while able to dispatch. SIGTERM
and SIGINT stop accepting clients while the in-flight request finishes.
Queued requests can receive `BUSY`. The daemon sends `STOPPING=1`, saves a
writable attached project at the same revision, clears its journal and ends
subscriptions with a terminal `shutdown` event containing the final revision
and a `null` payload.

Exit code `0` indicates a clean shutdown or `--help`, `2` indicates an
argument or daemon configuration error, and `3` indicates a live writer
or listener. Other startup, recovery and shutdown errors exit `1`.

#### Engine health

`engine.status` requires read scope. It returns `status` as `running`,
`degraded` or `failed`. Degraded and failed states include `reason`.
The adapter can provide `sampleRate`, `blockSize` and `deviceName`.
The daemon polls `EngineControl::status(&mut self)` at up to 10 Hz on
the control thread and polls immediately after a failed engine call.
A changed status publishes an `engine` event with the same payload and
the current project revision. Clients can request this event kind.

A failed engine refuses edits, project switches, transport and other
operations that require the engine with `ENGINE_UNAVAILABLE`. The model,
revision and saves remain available. Live parameter discovery requires
the engine. `mixer.latency` marks `engineUnavailable` and uses zero live
insert latency in its result during a failure.

`engine.restart` requires project scope. The control thread calls
`EngineControl::restart(&mut self)`, which defaults to `UNSUPPORTED`,
then restores the committed snapshot through `restore_open_project`.
Restart clears runtime transport and session launches and preserves
the checkpoint and revision. A failed restore keeps edits blocked until
an explicit restart successfully restores the project, including when the
adapter reports that the device is running again. Existing adapters can
use the default running status.

#### Offline rendering

`render.export` and `render.stems` require project scope. Pass a new
relative output directory as `path`. The directory will contain
`mix.wav` and its renderer report. Stems additionally takes 1–16 unique
`trackIds` and adds one WAV and report per selected track or bus.
The worker gives the pinned `xyn-render` binary a private, verified
file plan and publishes the complete output directory by atomic rename.
An existing destination is preserved. Hosts add `xyn-render` to
`PATH` or set an absolute `XYN_RENDER_BIN`.

Use `range: "song"` for the arrangement or `"loop"` for the enabled
loop. `tailUntilSilent` uses the renderer's bounded tail. `sampleRate`
defaults to 48000 and also accepts 44100 and 96000. Clips with a different
source rate are refused. The plan preserves source ranges, matching fade
anchors, gains, mute, bus sends and tempo. For an instrument track with
pattern clips, the render plays the track's saved sampler (`instrument.set`).
`samplerAssets` (track ID to registered sample hash) overrides it for one
render with one gated zone at MIDI key 60. Pattern clips on an instrument
track with neither are refused and name `instrument.set`. A zone using a
field only the plug-in plays (`start_offset`, `ping_pong`, `declick`,
`effects`, `modulation`, `filter`, an envelope delay or tension) is
refused as `Unsupported` rather than rendered differently. Step velocities
trigger that key and note clips retain pitch, velocity and trimmed ticks.
Offline rendering requires an explicit `bypassPlugins: true` if inserts
exist. A missing mapping or unsupported audio behavior returns a typed
error with the affected track. `allowClip` opts in to clipped output.

There is one active job per session. The start response gives a `jobId`
and `snapshotRevision`. Subsequent `render` events report job phases and
the terminal `completed`, `failed` or `cancelled` result. Failures
include a typed error. `render.cancel` takes the job ID and can cancel
through output staging. Once the final publication begins, cancellation
returns `BUSY`. Jobs leave the live revision unchanged. Inputs share
a 512 MiB encoded-byte budget and mix and stems share a 115,200,000-frame
output budget.

#### Maolan live strip

On an audio or instrument track, Maolan plays pan with the export's
equal-power law. An unset pan is centred, about 3.01 dB down per channel
relative to the previous live level. Phase inversion, channel swap and
stereo separation are held across history, open, restart and crash recovery.
Solo adds a mute to other strips while preserving their own mute settings.
Armed tracks keep capturing live input while the strip is muted.
Solo-safe tracks keep their own mute, and solo leaves the master's mute alone.
The hardware master accepts gain and mute. Maolan refuses master pan and
non-neutral phase, swap or separation settings before changing the engine.

The live strip applies swap and width after Maolan's track plug-ins, then
level, balance and phase. Exports apply phase, swap and separation before
inserts. Live effect inserts remain unavailable. The adapter stores `fxOff`
for use when insert processing is wired. Buses, returns and custom output
routing remain unavailable. Existing device input monitoring uses the
adapter's capture source.

Maolan 0.4.29 exposes output peak snapshots in dB. The live MeterBus needs
per-tap per-channel sample peak, RMS, true peak and clip count together.
The adapter advertises no meter source until Maolan exposes those values
or a suitable off-thread audio view.

| Control route | Maolan daemon behavior |
| --- | --- |
| `track.create`, `track.remove`, `track.set` (`gainDb`, `muted`, `arm`, `inputMonitor`) | Applies the live strip or capture settings for the supported track type. Master gain and mute use hardware output. |
| `track.set` (`pan`, `phaseInvert`, `swapLR`, `stereoSeparation`, `solo`, `soloSafe`) | Plays on ordinary strips. Unsupported master fields report `the master field FIELD (hardware output has gain and mute only) is not supported by the Maolan engine adapter yet`. |
| `track.set` (`name`, `colour`, `displayOrder`, `rowHeight`, `folded`, `meterTap`, `fxOff`), `track.reorder`, `track.setInput` | Stores project state. Live audio uses the configured capture source. `fxOff` is held for live inserts. Meter subscriptions have no Maolan frames. |
| `track.set` (custom `mainOutput`, non-neutral `busKind`) | `UNSUPPORTED` with ``the track field `FIELD` is not supported by the Maolan engine adapter yet``. |
| `bus.create`, `send.add`, `send.set`, `send.remove`, `route.connect`, `route.disconnect` | `UNSUPPORTED` with `a bus`, `a send` or `custom routing` followed by `is not supported by the Maolan engine adapter yet`. |
| `fx.add`, `fx.move`, `fx.remove`, `fx.bypass`, `fx.setParam`, `fx.setParamValue`, `fx.setMix` | Live inserts are unavailable. The adapter returns `a plug-in insert is not supported by the Maolan engine adapter yet` for native insert edits and `this command is not supported by the Maolan engine adapter yet` for `fx.setMix`. Model or registry validation may refuse the edit earlier. |
| `transport.play`, `transport.stop`, `transport.seek`, `transport.setTempo`, `transport.setPlayMode`, `loop.set`, `loop.clear` | Drives the live transport or loop. `transport.record` requires an open capture source. With no input, the returned `UNSUPPORTED` message starts with `no audio input is open`. |
| `project.undo`, `project.redo`, `project.open`, `engine.restart` | Rebuilds the live graph where applicable under the existing project history, asset and queued-take rules. |
| `engine.status`, `project.audit`, `service.paths`, library routes, `render.export`, `render.stems`, `render.cancel` | Reads service state or runs service-side work. Offline export uses the renderer's own limits and refusals. |

#### Mixer fields

`project.get` returns every strip's mixer settings, including these neutral values.

| Track field | Neutral value |
|---|---|
| `pan`, `stereoSeparation` | `0` |
| `phaseInvert`, `swapLR`, `fxOff`, `solo`, `soloSafe` | `false` |
| `colour` | `null` |
| `displayOrder` | `0` |
| `meterTap` | `"postFader"` |
| `input` | `null` |

`track.create` accepts optional `colour` and `displayOrder` with the same
validation as `track.set`. Colour is a `#RRGGBB` string or `null`. Order is a
signed 32-bit integer. Both are part of the create's single undo step.

`track.reorder` takes `{"trackIds":[...]}` with every non-master track,
including buses and returns, exactly once. It sets dense `displayOrder` values
`0` through `n-1` in one reversible edit. A missing, unknown, repeated, or master
track ID returns `INVALID_ARGUMENT`. The master keeps its existing order.

`track.setInput` takes `{"trackId":"...","input":{"kind":"hardware","channels":[0,1]}}`
for an audio track. The two values are zero-based unsigned 16-bit hardware
channel indices in left-to-right order. An explicit `input: null` clears the
assignment. Schema 16 stores this assignment with journal and undo support.
It is stored and is not yet used by the live engine. An instrument, bus, or
master reports `input: null`. The pattern playback thread owns instrument input.

Effect instances in `project.get` include `displayName` from the registered
manifest, the plug-in registry's descriptor name if the manifest is absent, or
the descriptor ID if both names are unavailable.

The CLI exposes the routes through `xyn call ROUTE JSON` and `xyn --help`.
MCP uses the same action schemas. XynScript supports
`track.create("Vocals", colour="#BC5577", displayOrder=2)`,
`track.reorder(channel2, channel1)`, and `track.setInput(channel1, 0, 1)`
or `track.setInput(channel1, null)`. The TUI shows strip colour and order and
includes key actions for track creation, hardware input and reordering.

`track.set` accepts `solo`, `soloSafe`, `pan` (−1 to 1),
`inputMonitor` (`off`, `auto`, `on`), `colour` (`#RRGGBB` or
null), `displayOrder`, `rowHeight` (20–512, default 36), `folded`,
`busKind`, and `mainOutput`. Monitor applies to audio and instrument
tracks. Fold and solo-safe apply to buses and returns. The master
cannot be soloed. `bus.create` accepts `kind` (`bus` or `return`) and
`soloSafe`. Omitted display order is zero, with track ID as a stable
tie-breaker. `mainOutput` is `"master"` or a bus ID. It is a separate
edge from channel routes and participates in graph cycle validation.
Projects without an explicit choice keep their existing routing.

`track.set` also takes `phaseInvert`, `swapLR`, `stereoSeparation`
(−1 to 1) and `fxOff`. For stereo, the reference order is input selection,
phase inversion on both channels, channel swap, separation using
`side *= 1 - amount`, then the insert chain, pre-fader send tap,
fader and pan, and post-fader sends and main output. `fx.add` accepts
initial `mix`, and `fx.setMix` updates one insert by track and instance
ID. Wet mix is in [0, 1] and defaults to 1. At an active insert the
reference blend is dry × (1 − mix) + wet × mix. `fxOff` holds every
insert and preserves individual bypass settings and sends.

The control mock exposes the effective graph through `mixer.latency`.
It reports zero insert latency for held, bypassed, or zero-mix inserts.
In solo mode, `soloAudible` lists tracks on the open paths. A soloed
bus opens its contributing paths. A solo-safe bus keeps its downstream
path open without opening unrelated upstream sources. Muted tracks
stay closed. The offline renderer supports the main output, pan and
ordinary solo. It runs inserts before the pre-fader tap and the fader
and pan before the post-fader tap. It applies phase, swap and separation
in the reference order, before the inserts. The plan adapter refuses
active monitoring, solo-safe during solo, and phase, swap or separation
on the master (the live engine's hardware output has no such stage),
with the affected track ID.

The live engine (patched Maolan, `engine/maolan/vendor/maolan-engine`)
has the same stage on every two-output track: `TrackSwapChannels(name,
swap)` and `TrackStereoWidth(name, 1 - stereoSeparation)` are setters,
applied as swap, then `side *= width`, before the track's level,
balance and polarity. Width and polarity commute, so the order matches
the reference with no inserts. Maolan applies all three after a track's
plug-ins, so once inserts play live, these move ahead of them or the
export and the session differ. Offline plug-in bypass still requires an explicit
opt-in.

Schema 13 stores the non-default settings. Schema 12 opens with the
prior signal and routing defaults, wet mix at one, and neutral strip
controls. These settings use the ordinary transaction, journal, history
and model-event paths. Gain gestures remain gain-only.

#### Meter subscriptions

Opt in with `events.subscribe` using `kinds: ["meters"]` or combine
`meters` with reliable event kinds. Set `metersHz` to 1–60 (default 30).
A `meters` payload contains a `tracks` object keyed by track or bus ID.
Each value has the slot-local `sequence`, `tap`, `channelCount` and a
`channels` array with linear `samplePeak`, `rms`, `truePeak` and
`clipCount`. A new frame replaces the full prior view. A cleared slot
drops out of that view. Use reliable frames alone to advance
`fromSequence`. A meter frame's envelope sequence records the reliable
cursor as of sampling.

The daemon polls active meter slots no more often than every 8 ms on the
control thread. All readers share one overwrite snapshot, outside the
reliable queues and replay history. Each reader checks its own rate and
socket writability before taking the latest snapshot. A slow reader can
skip readings and the publisher uses nonblocking admission.

Adapters hand off the single consumer with `EngineControl::meter_bus`
and return one committed ID per occupied slot from `meter_track`. Prepare
the bus with capacity for the project's track limit (128). Clear a slot
when removing or reassigning a track, switching projects or changing
the tap, and pass the clear sequence as `MeterTrack::after_sequence`.
The audio producer stays in the adapter. An adapter using the default
methods has no meter source. `track.set` accepts `meterTap: "preFader"`
or `"postFader"`. Schema 14 persists it and older checkpoints default
to post-fader.

Daemon recovery can serve a recovered model with the engine offline.
Each first page of `project.get` includes `journalWarning` for a degraded
startup until the project is replaced. The engine event feed reports the
reason. Engine mutations and preview remain gated until restart restores the
graph. Restart publishes a transport event with `reset: true` before attempting
that restore. A
missing remembered checkpoint starts an empty session and reports a startup
warning. A healthy engine remains available, and the previous path stays
remembered until an explicit attachment change succeeds. The socket client
retains the warning when it reassembles project pages.

`project.get` includes `projectPath`, the attached path relative to the
project root, or `null` when detached. The daemon checkpoints a writable
attachment between requests after 256 journal records or five seconds
with pending edits. A successful checkpoint clears the covered journal
without changing the revision. A failed automatic checkpoint reports a
`project` event with `command: "project.checkpoint"`, `status: "failed"`
and `journalWarning`, and retries at most once every five seconds while
the attachment has pending records or a published checkpoint still needs journal cleanup.
`project.saveAs` exports a portable
copy and leaves the active attachment in `active.json` unchanged.

#### Library routes

`recall.status`, `recall.timeline`, `trace.graph`, `patch.destinations`
and `plugin.list` require read scope. Recall timeline takes up to 32
`sourceIds` and a half-open `startFrame` to `endFrame` viewport. The
other list routes return up to 32 entries and `nextCursor`. Restart
enumeration if the host updates its snapshot. Patch destination queries
take a stable output name and node identity and report consent or delay
requirements without applying a link.

`recall.export`, `recall.send_to_sampler` and `plugin.scan` require
project scope. Supply a Recall `sourceId`, frame range and new WAV
filename within the project root. Capture is host-configured and Recall
checks authorization through publication. Sampler exports return the
`asset.register` arguments. Scanning takes a host-approved
`candidateId`. The supervisor uses the host inventory and content hash.
The daemon renews a spent scan budget once the active child finishes, with
at least one second between budget renewals. Retry delays and quarantine
state carry across batches.

`plugin.scan` returns `status: "queued"` for an accepted candidate or
`"alreadyKnown"` for one already tracked by the queue. Both results and
`plugin.list` include `scanBudgetExhausted` when the scanner is configured.
When it is `true`, waiting candidates resume automatically on the next
batch. Use `plugin.list` to read the current `scanStatus` and budget state
without resubmitting. Without a configured supervisor, `plugin.scan`
returns `UNSUPPORTED` with `Plugin scanner is not configured`. No audio
engine operation is required for either route. The standard `xynd` and
`xynd-maolan` startup currently loads the installed plug-in registry. The
host still needs to provide the supervisor and approved candidate inventory
for live scan submission and progress.

`plugin.list` pages through `installed` descriptions, individual `labBuild`
records and `scanCandidate` entries. A Lab record includes `hash`, `format`,
`version` and `classUids`, even when no installed descriptor shares a UID.
Installed descriptors alone determine availability during checkpoint restore.

The daemon reads the scanner's version 1 installed registry at
$XDG_DATA_HOME/xyn/plugins.json or ~/.local/share/xyn/plugins.json.
See contracts/plugin-scan.md for ordered entries with Unix path bytes,
a 32-byte SHA-256 hash and a manifest. The first available installation
with a matching UID wins. Active scanner quarantine excludes an
installation. The older $XDG_STATE_HOME/xyn/plugin-registry.json
inventory remains a fallback.

#### Engine project context and plug-in resolution

EngineControl::restore_project_with_context receives the validated
graph and ProjectContext. Its asset_root is the bundle directory for a
bundle and the host project root otherwise. For an asset marked
rootRelative, use project_root, the absolute base of the host store.
Project paths keep their existing form in both engine and view snapshots.
The opening argument distinguishes project switches and restart from
history restore. project_context_changed reports a successful save that
attaches the current graph. project.saveAs leaves the attachment
unchanged. Default hooks delegate to existing adapters with their
original snapshot paths.

With an installed registry, fx.add and instrument track.create with
pluginId resolve before applying. Unknown UIDs return NOT_FOUND. A UID
with only quarantined installations returns PERMISSION_DENIED. The
resolve_plugin hook receives PluginLocation with plugin_id, format,
path, sha256 and quarantined. Adapters recheck the content identity
before loading. Missing effects restore as bypassed placeholders.
An unavailable instrument descriptor gets pluginMissing on reads.

audioClip.remove { clipId } is reversible and requires Edit. It removes
the clip, preserving its asset. An unknown ID returns NOT_FOUND. Clear
session slots that reference the clip before removing it. Undo restores
the exact ID, position, trim and fades. The engine gets the edit in apply.

#### Daemon client parity

All registered actions are listed by `xyn --help` and available as
`xyn ROUTE [JSON]` or `xyn call ROUTE JSON`. XynScript supports one
standalone `call("route.name", "JSON object")` with the current project
revision. For example, `xyn -c 'call("engine.status", "{}")'` reads
engine status. Escape embedded JSON quotes in XynScript strings.
The `track` namespace reserves only `create`, `reorder` and `setInput` as
methods. Other mixer methods still resolve a track alias, for example
`let track = channel2; track.route(channel8)`.
`events.subscribe` streams on the CLI when run directly, with
`xyn -c` or from a file using `xyn run`. Reversible multi-edit
XynScript programs continue to use transactions.
The CLI prints a `journalWarning` to stderr, including one received while
reading a snapshot for script planning or REPL completion. A printed JSON
response keeps the field on stdout. Startup recovery warnings remain in
snapshots across clients until a successful project open, new project or
snapshot restore.

The terminal mixer reads the initial engine status from `project.get`
and follows subsequent engine and transport events. Its help includes
solo, pan, phase inversion, channel swap, stereo separation and FX-off.
Edits use the current revision and displays refresh from acknowledged
state. The peak readout follows the latest metering snapshot when
available. Its meter feed is opt-in at 30 Hz.
The TUI subscribes to `record.take` and `record.warning` and reports take
imports in the status line. Open the mixer route prompt with `:` to call
`service.paths`, `plugin.scan {"candidateId":"…"}`, `plugin.list`, and
other native routes and read their JSON results. The mixer manages its own
event subscription and sets the envelope transaction ID for
`project.preview` and `project.transaction`. MCP clients use the same command and event schemas,
including `xyn_service_paths` and `xyn_plugin_scan`.

#### Recorded takes

After a failed Stop, completed takes remain queued for the project that
recorded them. An engine restart preserves that ownership. Project
replacement returns `BUSY` until a successful Stop collects the queue.
`project.saveAs` may copy the project while it is pending and leaves the
queue with the active project.

`project.open`, `project.new` and `project.snapshot.restore` return `BUSY`
while a recording is pending. Stop collects the takes in the current
project before a replacement can proceed.

An engine that acknowledges recording returns closed files after its
next successful stop, through EngineControl::recording_finished.
FinishedTake supplies track ID, path, capture start, channels, expected
sample rate, frame count and PCM encoding, plus optional measured
capture offset. The hook defaults to an empty list, and adapters can
continue to refuse recording.

The control thread verifies each WAV with xyn-take and writes its
waveform cache under the owner's project root. For each valid take,
asset.register and audioClip.place commit together as one undoable
transaction. An already registered and verified asset can be reused
by the new clip. Each committed take emits a record.take event with
trackId, clipId and lengthSamples. Import failures keep the source
file and emit record.warning with trackId, code and reason. The
transport stop result also reports those entries as takeWarnings.

At startup with the daemon writer lock held, the service runs xyn-take
external salvage in the project root's dedicated takes directory.
Adapters should write recoverable recordings there. Recovery preserves
the source and writes a separate repaired WAV for later inspection
or import. Reported takes and salvage run off the audio callback.
#### Timeline clip edits

Maolan plays `audioClip.move` and `audioClip.remove` through its native clip
change path, including cross-track moves. During bundle restore, it resolves
bundle-local assets against the bundle and root-relative assets against the
project store. It verifies a portable hash-named WAV before creating a
temporary `.wav` symlink in the engine's private cache. Project paths and
asset IDs retain their stored spelling.

Maolan plays `clip.place` with the supported Xyn Sampler. The live adapter
currently refuses `clip.move`, `clip.resize` and `clip.remove` with
`UNSUPPORTED` and `this command is not supported by the Maolan engine adapter yet`.
Those edits are available in the model and work with compatible engines.
`audioClip.place`, `audioClip.trim`, `audioClip.split`, `audioClip.move` and
`audioClip.remove` play live with verified WAVs at the device rate.
`audioClip.fade` returns `UNSUPPORTED` with
`an audio clip fade is not supported by the Maolan engine adapter yet`.

Pattern and audio clips retain separate edit routes. These Edit-scoped
commands each use the existing transaction, history and journal paths.
Unknown clips or tracks return NOT_FOUND. Positions cannot be negative.
An explicit clip length must be positive. The engine receives the
validated command before the model commits.

| Route | Arguments and behavior |
|---|---|
| clip.move | clipId, startTick and optional trackId. A move to a different track requires an instrument track. |
| clip.resize | clipId and at least one of offsetTicks or lengthTicks. Changing offset shifts the start by the same amount. With an omitted length, left trim preserves the right edge. Explicit null follows the remaining pattern length. |
| clip.remove | clipId. Keeps the pattern available to the project and session. |
| audioClip.move | clipId, startSample and optional trackId. Uses audio tracks and preserves the asset, source trim and fades. |

As with placement, clips on the same track may touch at their edges
and may not overlap in time. Bundle multiple moves in project.transaction
for one undo step. Commands validate in the supplied order.

The CLI supports xyn clip move CLIP TICK [TRACK], xyn clip resize CLIP
with --offset TICKS and/or --length TICKS|null, xyn clip remove CLIP,
and xyn audio-clip move CLIP SAMPLE [TRACK]. XynScript supports
clip.move(id, tick[, track]), clip.resize(id, offsetTicks=...,
lengthTicks=null), clip.remove(id), and audioClip.move(id, sample[, track]).
