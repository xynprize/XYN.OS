# Trace snapshot identity

Trace identifies a node by the tuple of `node.name`, `object.path`
and the node's own `application.name`. At least a name or path is required.
Each property retains its own field, so different tuples cannot collide due
to punctuation. The optional application name is included even
when a name and path are unique. Adding another stream does not rename an
existing key. Changing an identity property does change the key. The current media name
is an observation and changing it does not change port or link identity.

A port is keyed by its node key, direction, and `port.alias`, `object.path`
or `port.name` in that order. A link is keyed by its two port keys. Dump-local
IDs only resolve references. In particular `client.id` can provide an owner
label from the Client object, with no effect on identity.

If multiple nodes have the same tuple, Trace retains their node and port
observations under that key in the typed ambiguity map. Links touching those
nodes are also retained as ambiguous observations. They cannot be addressed
as ordinary ports or links. Identical observations retain their multiplicity.

## Patch plans

The planner evaluates a complete batch against a Trace snapshot. It emits
deduplicated removals first, then additions in stable-key order. Adding an
existing link is a no-op. Remove and add the same link in a batch to replace
its route parameters. Apply only to the snapshot used for planning. An
adapter must enforce the same precondition and apply the validated operations
in order.

Audio layouts use active Format positions when present, then the port's
declared positions or single channel. Equal layouts map by position. A mono
channel is duplicated to FL and FR. A stereo pair is averaged into mono
only with explicit downmix permission. Unknown layouts and unsupported
mappings are refused. MIDI and control use matching typed ports.

Every observed edge is treated as instantaneous. A validated plan can add
an edge with a positive explicit frame delay to the in-memory graph. Patch
returns a port-to-port cycle path on rejection. A deployment adapter must
provide the requested delay and the protection, metering and escape mute
described in the audio specification before enabling delayed feedback.
Ambiguous observed links carry separate snapshot-local endpoints for cycle
checks. Canonical member observations and their connections drive diffs.

Trace recognizes Recall via `xyn.recall.capture` or the `xyn.recall` node
namespace. Source classification uses stream roles, device properties,
stable names and the adapter's `xyn.source.kind`. Sensitive classifications
take precedence. A direct Recall connection from a microphone, communication
stream or unclassified source requires consent bound to the full source key.

## Graph API

- `Graph::parse` reads up to `MAX_DUMP_BYTES` (1 MiB), with 512 bytes per
  stable identity property. Unknown object types and properties are
  ignored. `DumpError` reports `TooLarge`, `Json` line/column or `Object`
  index and field. `ObjectError` distinguishes Invalid, Duplicate and
  MissingReference. Parse costs O(input bytes + objects log objects).
- `NodeKey::named` and `NodeKey::at_path` construct single-property keys from
  `name` or `object_path`. The full key also has `application_name`.
  `PortKey` adds `Direction` (Input or Output) and the stable port name.
  `LinkKey` holds one output and one input. `Graph::nodes`, `ports`,
  `links`, `ambiguous_nodes` and `ambiguous_links` borrow ordered maps.
  `Node` holds `description`, `media_class`, `media_name`, `sample_rate`,
  `owner`, `source_kind` and `recall_capture`. `Port` holds `Media` (Audio,
  Midi, Control, Unknown), `channel`, `positions`, `channels`, `sample_rate`
  and `monitor` from `port.monitor`. Rates use the active `Format`, then a
  nonzero `audio.rate`, then the parent rate for ports. `Link` holds state,
  `delay_frames` and `channel_map`. `AmbiguousNode` holds a node, its ports
  and `connections`. `AmbiguousLink` holds the link and canonical
  `output_member` and `input_member` indices if ambiguous. Duplicate
  observations preserve multiplicity.
- `Graph::diff` produces `GraphDiff` with `Changes<K>` for nodes, ports,
  links, ambiguous nodes and ambiguous links. Each has added, removed
  and changed key lists. Cost is O((old + new) log(old + new)) comparisons.
- `Graph::validate_link` is the single-link structural check. `LinkError`
  distinguishes UnknownPort, AmbiguousNode, WrongDirection, UnknownMedia,
  MediaMismatch, AlreadyLinked and FeedbackCycle. Its reachability check
  takes expected O(nodes + links).

## Patch API

The `patch` module implements batch and destination validation.
`Graph::plan_patch` consumes a batch of `Edit::Remove` and `Edit::Add`.
`LinkOptions` carries downmix permission, frame delay and consent. A
`Plan` exposes `operations`, a list of `Operation` removals and additions.
`apply_to` updates a matching in-memory snapshot and returns `StaleSnapshot`
if the base changed. It costs O(snapshot size + operations log links).
When ambiguous member edges exist, it also revalidates the target topology
before applying any operation, including for snapshots with equal observations.

`ChannelMap` describes `Direct` indices, `DuplicateMono` or
`AverageStereo`. `ChannelError` identifies `UnknownOutputLayout`,
`UnknownInputLayout`, `CountMismatch`, `PositionMismatch` or
`DownmixRequired`. `SourceKind`
is Known, Microphone, Communication or Unknown. `PlanError` identifies
`Route` or `Channels` rejections, `ConsentRequired`, `ConflictingAdd`
or an `InstantaneousCycle` with its port path. Cycle work is O(nodes +
links) to build the initial order. A forward edge needs O(1) cycle work.
A backward edge searches and updates only the affected interval, at worst
O(nodes + links + batch size). Input order does not change the plan.

## Registry events

`events::Event` supports Add, Remove, Info and Param for registry objects.
An Info event replaces the full info object, and a Param event replaces
one parameter. Nodes, ports and links use strong references. Client and
device observations are optional references. `Registry::new` takes the
pending object limit. `apply` returns an `Update` with activated, changed
and removed IDs plus `warnings`: `Warning::PendingFull`, `ParentRemoved`
or `DiscardedUpdate`. Removing a parent cascades through strong references.
`pending` reports occupancy. `dropped` sums `overflowed` and
`parent_removed`. A bounded discarded-ID index ignores subsequent Info and
Param for deliberately discarded IDs until removal, fresh Add or eviction.
`object`, `node_key` and `objects` read active entries.

Raw application uses amortized O(1) work per indexed object, plus work for
activated or removed descendants. Exact stable notifications from
`apply_with_diff` project and diff only connected affected components.
This costs O(component objects log component objects + metadata bytes).
It can approach full-snapshot cost in a fully connected graph.
`snapshot` projects all active entries. `replay` starts a fresh registry
from bounded JSON-lines input. `apply_log` overlays it on an existing
registry. `EventError` exposes `TooLarge`, positioned `Json` or `Shape`
errors, `Duplicate` or `Missing` IDs and underlying `DumpError`s. Replay convergence
assumes valid dependency ordering for updates and removals, and enough
pending capacity for the add order. Overflow can discard different events
when the order changes.

## Device policy

`device::DeviceKey` uses a `hardware` field of type `HardwareId` with `Serial` or `BusPath`, plus
vendor, product and profile. `DevicePolicy::observe` compares the latest
registry and graph to its prior observations, returning decisions about
affected streams and routes. Output holds are immediate policy decisions,
including during recording. `set_auto_restore` stores an opt-in per
device in memory. While a device is present, the union of seen routes
survives link-first and node-first teardown. `forget_route` removes an
explicit user disconnect from remembered routes. Use `apply_user_patch`
to apply a user plan and forget its deleted routes together. Reappearing devices wait
for their ports and matching hardware endpoints before a restore can be
offered. An offer is emitted at most once per route for the return.

`Transport` is Idle, Playing or Recording. `DevicePolicy::configure`
returns Configure or Deferred with `Reason::Recording` for a
`DisruptiveChange` (SampleRate, BufferFrames or ReconfigureRoutes).
Other `Decision` variants are HoldOutput, Restore and ConsentRequired.
Configure is O(1). Observe uses O((objects + routes + remembered routes)
log total) ordered index work. These decisions have no device side effects.

## Diagnostic CLI and verification

`xyn-trace-dump <dump> [--events log] [--plan edits] [--json]` uses local
node and port aliases and whitelisted categories, channel counts and
rates. It reports ambiguous links and ports with aliases and counts, and
marks ambiguous endpoints as unpatchable. It warns about missing input
links, differing linked rates, parent removals, and objects still pending
at log end. Pending overflow fails the overlay.
`--diff <first> <second> [--json]` uses shared aliases within the report.
The edits file is a JSON array of operations with `op`, `output` and
`input`. Additions may include `allow_downmix`, positive `delay_frames`
and a `consent` source alias. A plan preview leaves the graph unchanged.
The report omits raw identifiers, names, host/user metadata and audio.

These operations belong on the control plane. Tests include synthetic
fixtures, an independent graph check and the recordings from `daos-smoke`. Run an extended
bounded-input suite with `PROPTEST_CASES=4096 cargo test --workspace --locked`.
The architect still needs to decide Control API exposure, authoritative
adapter IDs and events, user consent handoff, and verification of live
hotplug, PipeWire application and delayed-feedback protection.

## Recorded timing and xruns

`stats::parse_top` reads repeated headers from `pw-top -b`; `stats::parse_profiler`
reads the comma-terminated `pw-profiler --json` stream or an array of its objects.
Both apply `MAX_DUMP_BYTES` before parsing and return a series of `Sample`
observations. `stats::Error` covers `TooLarge`, `Utf8`, unsupported
`Shape` and `Json` line/column. Parsing takes linear time and space in the input size. The batch parser understands the fixed-width FORMAT column, synchronous
and asynchronous followers, and wait/busy units. Its ERR column can follow the driver
counter for a follower, depending on the source version and available measurements.
Batch time values accept either a decimal point or decimal comma.
The profiler groups driver and follower observations and treats the unsigned
invalid-counter sentinel as missing. Some versions, including 1.6.11, emit
unescaped node names. Invalid JSON is rejected with its position and guidance
to re-record with a producer that escapes node names. [pw-top source](https://github.com/PipeWire/pipewire/blob/master/src/tools/pw-top.c) · [pw-profiler source](https://github.com/PipeWire/pipewire/blob/master/src/tools/pw-profiler.c)

`History::record` resolves a name only when the sample and graph each identify one
node, then retains its full stable `NodeKey`. Unmatched and ambiguous names are
omitted. It performs a linear number of map operations in graph keys and sample rows,
with `MAX_TRACKED_NODES` of 256 and `HISTORY_SAMPLES` of 64 per node. `History::readings`
iterates from oldest to newest. `Reading` holds `quantum_frames`,
`sample_rate_hz`, `wait_ns`, `busy_ns`, `latency_seconds`, `driver`, `cycle`
and a `Source` (Top or Profiler).
Missing fields remain unset. A profiler driver's sample rate comes from
a valid clock rate even if the clock duration is missing. Its quantum
requires both fields. Its latency remains a separate observation.
Wait and busy require ordered timestamps from the corresponding activation
phases.

A counter decrease sets `counter_reset` and leaves `xrun_delta` unknown. Source or driver
changes and missing previous counters also leave the delta unknown. `SameCycle`
requires adjacent profiler cycles for the same resolved driver and an observed
increase in its xrun counter. `nodes_in_same_cycle` lists observed execution
in that cycle.
Batch refreshes provide no cycle attribution. Timing tests use synthetic
fixtures and VM recordings. The results describe the captured VM observations.

## Patch destination queries

`Graph::patch_destinations` classifies every port key for a stable output
and supplied `LinkOptions` without applying an edit. `Destination` contains
the `port` and its `status`. `DestinationStatus` is `Allowed`,
`NeedsConsent` for the classified source, `NeedsDelay` for instantaneous
feedback or `Refused`. `DestinationRefusal` wraps `Route` or `Channels`,
including wrong direction, media mismatch, existing links and downmix
requirements. Ambiguous port keys are refused once per key.
`DestinationError` reports a bad `Source` or an `ExistingCycle` with its
path.

One traversal of the graph checks existing cycles and finds every
destination that can reach the source through instantaneous edges.
Ambiguous members stay separate in the traversal. Candidate validation
shares the planner's port, consent and layout checks. For V vertices,
E instantaneous links and P port observations the query takes expected
O(V + E + P log(V + E + P + 2)) time and O(V + E + P) space. Results are
in stable port-key order. The applying adapter still validates the full
batch and enforces the requested delay and policy.

## Live monitor

`live::Monitor` starts an installed `pw-dump --monitor` with a private output
pipe. Poll it on the control plane. Complete JSON arrays update the same
registry and stable graph used by saved dumps. `Snapshot::source` identifies
live and file observations. `Replay::push` and `Monitor::poll` yield an
ordered diff for each completed batch. `Monitor::poll_with` passes each
batch's complete graph and diff to its callback before processing the next
batch. Read chunk boundaries do not change the publication sequence.
A read or format failure or a child exit marks
the last graph stale and schedules a fresh connection with bounded backoff.
A new connection rebuilds its registry so removed objects cannot survive a
restart. The stream bounds each line to 64 KiB, each batch and registry
payload to 1 MiB, and the registry to 4,096 objects and pending identities.

Replay tests use the PipeWire 1.6.11 recording from `daos-smoke`. Whole
and seven-byte reads produce the same sequence of diffs and the same
final graph, with the Maolan playback node linked to both channels of
the test sink. [Fixture provenance](../tests/fixtures/pipewire/README.md)

## Live Patch application

`patch_apply::Applier` accepts a validated `Plan` and a fresh live monitor.
Dry-run returns exact argv and the expected graph. Before each invocation
and rollback, the applier reads the monitor to an idle batch boundary
within the configured wait budget and at most 128 reads. An unfinished
or continuously queued stream that exhausts either bound yields
`MonitorBusy`. Connection changes or a stale graph yield `Stale`.

Apply checks the expected link prefix, current port identities and the
inputs that determine valid routes. Observed sample rates and display
metadata can change while the planned routes remain valid. A replacement
expects the old link identity before removal, confirms its absence,
and then confirms the identity reported for the re-added route. Each
command waits for monitor confirmation before advancing.

On failure the applier reverses confirmed changes in reverse order and
reports the observed graph and any unresolved rollback. Removals target
individual link IDs. Successful explicit removals that remain absent
are removed from device hotplug history. Recording defers live route
changes. Delay, downmix and other channel transforms require a different
adapter. PipeWire CLI commands have no atomic comparison against external
changes between the observation and command.

## Live Trace helper and VM verification

`xyn-trace --once` prints the first complete live graph and exits.
`xyn-trace --follow` prints one JSON line for each complete monitor batch
and marks the last graph stale on interruption. Each line includes
`source`, `stale` and `graph`. The graph carries stable node and port
keys with links and ambiguity observations. Ambiguous nodes include each
member's node, ports and connections. Connection endpoints always use signal
direction for `output` and `input`. Ambiguous links include their state and
member indices into the respective node observations, or null for unique
endpoints. Observations follow canonical graph order.
On Linux, follow mode also exits and reaps the monitor when the stdout
reader closes while the graph is idle. On other platforms, a closed
reader is detected when the helper next writes. This local interface includes
graph identities. The diagnostic dump helper provides sanitized reports.
`--help` exits 0. An invalid invocation or unavailable initial graph exits 2.

VM checks for Claude

- Compare live monitor observations with a contemporaneous `pw-dump`.
  Exercise hotplug, rate changes, process restart, stale observations
  and ordered follow output.
- List recording inputs from real PipeWire capture sources. Check mono
  and stereo selection and stable identities after reconnecting an interface.
- Apply and remove real links through `pw-link`, including replacement,
  an interrupted plan and rollback. Verify that busy and conflicting
  graphs refuse further dispatch and recording defers route changes.

## Recording inputs

`input::input_sources(&graph)` returns `InputSource` values in stable
node and port order from a saved or live graph. It selects audio output
ports on `Audio/Source`, its subclasses and `Audio/Duplex`. Sink monitors,
playback streams and ambiguous node members are excluded. A unique
`FL`/`FR` pair on a node is grouped left then right. A two-channel port
is a stereo input on its own. Unpaired single-channel ports are mono.
Ports with no channel metadata are treated as mono, matching PipeWire
DSP ports.

`InputSourceId` is `Mono(PortKey)`, `StereoPair { left, right }` or
`StereoPort(PortKey)`. It uses the same stable keys as Trace, so
a reconnect or replug with new global IDs preserves the input identity
while those keys and the channel grouping match. `device_name` uses the
node description or its stable name or path. `recall_consent` is
`OptIn` for a known source and `ExplicitGrant` for microphones,
communications and unclassified sources. This is a policy requirement.
The caller must still use Recall's normal consent and capture controls.
