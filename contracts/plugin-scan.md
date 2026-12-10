# Plugin scanner library contract

`xyn-plugin-scan` is a Linux control-plane library. Discovery does disk I/O.
The queue is polled by its caller and the supervisor handles child I/O on
its own worker. These operations belong off the audio callback.

## Supervisor

- `Supervisor::new(scanner, Limits)` accepts a caller-configured absolute
  executable path. `Limits::default()` gives ten seconds and
  `output_bytes` set to `MAX_OUTPUT_BYTES` of 1 MiB per output stream.
  `ConfigError` identifies `ScannerPath`, `Timeout`,
  `OutputLimit` or `Sandbox` configuration errors. The supervisor
  locates the installed `xyn-scan-sandbox` binary alongside the calling
  executable. `new_with_sandbox` accepts a trusted launcher path and
  explicit runtime-library paths, including a scanner's closure on NixOS.
  Failure to start the launcher or complete mandatory setup fails the scan.
- `scan` and `retry` schedule one child with one absolute plugin path.
  `StartError` reports `PluginPath`, `Busy`, `Quarantined` or
  `WorkerStart`. `retry` is the explicit override for a quarantined path.
  `status`, `quarantine_reason` and `cancel` expose state without performing
  child I/O. Lookups are O(log paths). Cancelling an active scan wins against
  a pending result and leaves existing quarantine intact. At timeout,
  cancellation or process exit, the worker terminates the process group
  before reaping the direct child. `child_pid` exposes the active child ID
  for diagnostics.
- `Status` includes Running, Cancelling, Succeeded, Cancelled and
  Quarantined. Sandbox setup failures are `PreparationFailed`.
  `Failure` reports `Timeout`, `Crash`, `BadExit`, `OutputOverflow`
  (`Output::Stdout` or `Stderr`), `BadManifest`, `SandboxSetup`,
  `SandboxStage { stage }`,
  `Changed`, `Exec`, `StagingLimit`, `StagingInvalid`, `StagingIo`,
  `StagingDestinationIo`,
  `StartChild` or `ProcessIo`. The child prints exactly one
  JSON `Manifest` with `vendor`, `name`, `Format` (`Vst3`, `Clap`,
  `Lv2`), `uid`, `version`, `parameters` and optional `ports`. Each `Parameter` has a unique
  `id` and finite values with `min <= default <= max`. Parsing and collection
  are O(output bytes), subject to byte limits.

## Sandbox

The trusted launcher starts in a fresh mode-0700 private directory with
an empty environment. The mode is explicit under an ordinary umask. It closes inherited descriptors above the standard streams,
sets no-new-privileges and disables core dumps. The scanner receives null
stdin, the manifest pipe on stdout and a bounded diagnostics pipe on stderr.
Only fixed `LANG=C`, `LC_ALL=C` and `TMPDIR=.` values enter the scanner
environment. The outer launcher creates a user namespace mapped to the
calling account and a PID namespace for its children. A trusted PID 1
reaps the worker and adopted children. Its exit makes the kernel kill
and reap any remaining members before the outer launcher returns. The
supervisor stays outside the namespace and owns the launcher process group.
Deploy a matching `xyn-scan-sandbox` binary. The launcher and supervisor
exchange the version 3 authorization byte on a private socket before
starting a worker. If the socket closes early, the supervisor waits for
launcher exit and drains diagnostics before classifying missing
authorization. A parsed setup stage takes precedence over a generic
`SandboxSetup` result. The namespace worker has its own process group.

The private close-on-exec channel carries the worker's wait status.
A failed exec also carries its errno through `Failure::Exec` and
`Status::LaunchFailed`. The reported exit status belongs to the worker.
An exec failure leaves plugin quarantine alone. Ordinary plugin exits
126 and 127 remain `BadExit` results.

`sandbox::Config` holds the `launcher`, trusted `library_paths` and
`resources`. `Config::system` selects existing system library paths.
`ResourceLimits` defaults are `address_space_bytes` 2 GiB, `cpu_seconds`
5, `open_files` 64, `file_size_bytes` 32 MiB and `processes` 32 per
Linux user. `launcher_main` is the entrypoint of the bundled binary. Existing
lower limits take precedence. Linux may exempt privileged callers from
the per-user process cap. The separate supervisor wall timeout still applies.

Landlock probes the kernel before adding read-only access for the selected
plugin and read/execute access for the scanner and supplied library paths.
Write access is granted to the working directory. A partial policy is
reported for an older ABI lacking some requested rights. If Landlock is
unavailable, the scanner runs with the remaining safeguards and a clear
Unavailable filesystem status. The seccomp filter denies socket creation
and prevents the child from changing its process group or session. Worker
launch requires both user and PID namespaces and successful installation of
the seccomp filter. An unsupported deployment refuses scanner and validator
invocations before tool execution. Filesystem and network reports use
`Enforcement` states `Unverified`, `Applied`, `Partial` and `Unavailable`.

`Supervisor::result` returns a `Completion` with the terminal status and a
`sandbox::Report`. The report carries `AppliedLimits`, the `landlock_abi`
when known, `Enforcement` for `filesystem` and `network`, independent
`process_isolation` and `setup_error` for a failed `Stage`. Process isolation
is `Applied`, `Unavailable { errno }`, `Failed { errno }` or `Unverified`.
An unavailable namespace or a failure after namespace creation stops setup
at `Stage::ProcessIsolation`. Filter installation failure stops setup at
`Stage::Seccomp` and records `network: Unavailable`. The report also carries
`no_new_privileges`, `descriptors_closed`, `environment_scrubbed`,
`private_working_directory`, `core_dumps_disabled` and
`process_limit_enforced`. Setup `Stage` values are `Arguments`, `Paths`,
`Descriptors`, `NoNewPrivileges`, `CoreDumps`, `Resources`,
`Filesystem`, `ProcessIsolation`, `Seccomp` and `Protocol`. An early launch failure or
cancellation may leave capabilities Unverified. A sandbox stage failure
becomes `Failure::SandboxStage { stage }` and `Status::PreparationFailed`.
The queue exposes `StartFailed(StartError::Stage(...))`. The attempt leaves
the plug-in unscanned, with no known-good or quarantine snapshot entry.
`ScanQueue::scan_result` exposes live completions and `child_pid` exposes
the running child, when present. Previously persisted queue results have
no live sandbox report. Setup work scales with the descriptors and
configured paths. No sandbox work runs on the audio callback.

`run_sandboxed` gives trusted host components the same supervised execution
with host-constructed OS arguments. An optional path and hash cause a
verified artifact to be staged outside the working directory and appended
as one argv item. It returns `Execution` with bounded `stdout` and `stderr`,
exit `status`, `failure` and the `sandbox` report. A refused setup has no
worker exit status. This call blocks and
takes O(arguments + artifact inspection + captured output).

## Discovery and queue

- `discovery::discover(roots, Limits)` walks caller roots without following
  symlink entries. It returns `Candidate` records for `.clap` files and
  `Contents/x86_64-linux/*.so` modules in VST3 bundles. A candidate stores the
  module path, optional bundle path, format, `ContentHash` and optional
  moduleinfo. VST3 looks in `Contents/Resources/moduleinfo.json` first and
  falls back to `Contents/moduleinfo.json` when the first path is absent.
  The SHA-256 identity includes relative paths and file contents, including
  both metadata files when present. Discovery and queue staging skip
  symlinks. Strict Lab inspection rejects bundles containing them. CLAP identity uses the single file. Directory walking and hashing cost O(visited entries +
  bytes read + candidates log candidates). The caller supplies depth, entry,
  file-byte and manifest-byte bounds (`max_depth`, `max_entries`,
  `max_file_bytes` and `max_moduleinfo_bytes`). The default limits are
  depth 16, 4,096 entries, 256 MiB per file and 1 MiB for metadata.
  Scanner discovery and staging cap the total at 512 MiB.
  `discover_with_report` returns a `DiscoveryReport` with `candidates`
  and sorted `oversized_bundles` paths. `discover` returns the candidates.
  Strict Lab inspection uses the caller's inspection limits independently
  of the scanner's aggregate cap. `discovery::Error`
  reports `Depth`, `Entries`, `TooLarge`, `InvalidModuleInfo`, path-specific
  `Io`, `UnsafeEntry`, `Changed` or `IncompleteBundle`.
  `decode_moduleinfo` requires a JSON object and returns
  `ModuleInfoError::TooLarge` or Invalid. It rejects over-limit data before
  parsing in O(1), otherwise costs O(input bytes). `inspect_vst3` returns
  `BundleContents` with the module, bundle, hash, `total_bytes` and
  moduleinfo. `open_directory` opens an absolute directory without following
  symlinks, with work proportional to path components.
- `queue::ScanQueue::new` pairs the supervisor with queue `Limits`. Limits
  are supplied through `max_jobs`, `max_attempts`, `initial_backoff_ms`,
  `max_backoff_ms` and `batch_attempt_budget`. `submit` takes a path and
  content hash and returns
  `Submit` (Accepted, AlreadyKnown, Quarantined, Busy, Full or InvalidPath),
  and performs no disk I/O. A changed hash replaces the attempt state once
  the old scan is idle. `status` yields `QueueStatus` including Waiting,
  Running, Succeeded, Quarantined, Cancelled, Changed or StartFailed. Submission and
  status are O(log jobs). `poll` consumes an injected monotonic millisecond
  clock, harvests a result and starts at most one job in O(waiting jobs × log
  jobs). Crash and timeout retries use capped exponential backoff. Other
  scan failures quarantine immediately. `budget_exhausted` and `begin_batch`
  inspect and reset the start budget without resetting backoff or attempts.

## Persistence

`ScanQueue::snapshot` captures known-good manifests, quarantined failures and
waiting attempt counts with remaining wait time. `restore` loads a snapshot
into an empty queue against the supplied current tick. Pending waits resume
relative to that tick. An interrupted start retains its attempt count.
Queued entries are keyed by path and current content hash. Bare `Supervisor`
state remains in memory. Snapshot and restore cost O(manifest bytes + jobs)
and O(manifest bytes + jobs log jobs), respectively.

`state::Snapshot` contains `Entry` records with Unix path bytes, content hash
and `SavedStatus` (Waiting, KnownGood or Quarantined). `FILE_NAME` is
`scanner-state.json`, version 1. `MAX_STATE_BYTES` is 1 MiB.
`Snapshot::decode` validates version and record contents. `load` returns a
`Loaded` snapshot with an optional `warning` (`Warning`), including
the `reason` and `preserved_path`. Corrupt and future-version
files are renamed alongside the active file with a `.corrupt` suffix and
load as empty. `save` syncs a private same-directory temp file, renames it
and syncs the directory. `Invalid` identifies `TooLarge`, `Malformed`,
`Version` or `InvalidEntry`. `state::Error` separates invalid data from
`Io` errors. Encoding and decoding cost O(bytes + entries log entries).
Rare platform-specific I/O kinds serialize as Other.

Tests use a fake scanner and empty or tiny fixture bundles. The cloud
runner verified resource limits, descriptor cleanup and network denial.
It reported Landlock unavailable, so actual filesystem-denial assertions
require a Linux runner with Landlock support. Real VST3, CLAP and LV2
loading, launcher packaging and the Control API for scanner status remain
open.

`Supervisor::retry_verified` and verified queue dispatch stage the exact
module and bundle bytes read for hashing in a private artifact directory.
The sandbox scans that staged input. Supply the discovery configuration
to `retry_verified_with_limits` or `ScanQueue::with_inspection_limits`.
`run_sandboxed` likewise takes inspection limits with its optional artifact.
A fingerprint mismatch reports `Changed`. Limit, invalid input and
I/O failures appear as `PreparationFailed` or queue `StartFailed` with
`StartError::Stage`. None of these outcomes inserts a plugin quarantine
record. `Completion::launched` records whether the supervisor created a
launcher child, which is when the batch start budget is charged.
`ScanQueue::reconcile` removes missing non-running entries and their
supervisor completion and quarantine history in
O((candidates + jobs) log(candidates + jobs + 2)) time. Queue snapshots
retain pending order, consult completed children before saving, and spend the
state file budget on waiting and quarantined entries before known-good caches.

## Installed plug-ins and daemon registry

`paths::SearchPaths::resolve` uses explicit `VST3_PATH`, `LV2_PATH` and
`CLAP_PATH` entries first, then `~/.vst3`, `~/.lv2` and `~/.clap`,
then each whitespace-separated `NIX_PROFILES` profile in order. Within a
profile it tries `lib/vst3`, `lib/lv2` and `lib/clap`. Missing paths and
relative entries are ignored. Canonical directory aliases are visited once.
`discover_installation` follows entry symlinks only to canonical targets
under the configured Nix store. It keeps no-follow bundle inspection and
default traversal limits. An LV2 bundle is a directory containing a regular
`manifest.ttl`. Its staged identity covers the bundle, and its members count
against the installation's depth and entry limits.

The discovery report lists healthy candidates and ordered exclusions.
Independent exclusions cover incomplete or unsupported LV2 bundles, VST3
bundles with invalid module info or a missing Linux module, unreadable
artifacts, artifacts that change during inspection, and size limits.
I/O errors while opening or walking search roots and exhaustion of the
shared depth or entry limits refuse the run.

The scan registry lives at `$XDG_DATA_HOME/xyn/plugins.json`, or
`$HOME/.local/share/xyn/plugins.json` if the XDG base is unset or relative.
Version 1 is an object with `version: 1` and ordered `entries`. Each entry
has `path` as an array of Unix path bytes, `hash` as 32 unsigned content
hash bytes, and the validated scanner `manifest` object. Paths must be
absolute and unique. Duplicate plug-in identifiers at distinct paths
remain visible to the daemon in search precedence order. Only successful
verified scans are published. The parser enforces a 1 MiB limit and
refuses unknown versions. Publication syncs a private sibling file,
atomically replaces the registry, then syncs the directory. A failure
before replacement preserves the previous complete registry.


## Scanner helper and VM verification

`xyn-plugin-scan --scanner ABSOLUTE [--launcher ABSOLUTE] [--library ABSOLUTE]...`
discovers installed plug-ins, dispatches verified staged scans and
publishes the registry. It locates `xyn-scan-sandbox` beside the helper
unless a launcher is supplied. Pass explicit read/execute library paths
for a scanner's Nix closure. `--help` exits 0. A complete scan exits 0.
A partial scan exits 1 and publishes only the successful entries. A missing
VST3 Linux module, an unreadable artifact or an artifact that changes during
inspection is reported as an exclusion. An error opening or walking a
search root or exhausting the traversal budget refuses the scan.
Configuration, staging-destination, launcher and publication refusals also
exit 2 and leave the previous registry in place.

VM checks for Claude

- Verify unprivileged user and PID namespace creation, orphan reaping,
  timeout and cancellation with the deployed scanner and validator.
  Confirm that old launchers and failed setup leave the plug-in unscanned.
- Verify the real kernel's seccomp network and process-group enforcement
  and report Landlock enforcement and ABI separately.
- Scan sanctioned VST3, LV2 and CLAP fixtures from real Nix profiles,
  verify canonical targets and inspect the published registry. Exercise
  the daemon reader when its registry wiring is available.
- Load a real CLAP in Maolan through the verified load plan. Check the
  adapter uses the returned class and path, and validates saved state
  before passing its payload to the host.

## Pre-load verification

The engine adapter calls `load::load_selected(&registry, selected)` on its
control thread before creating a plug-in instance. Pass the Control API
location's UID, format, path, hash and quarantine flag as a `SelectedPlugin`.
The current registry must still have that exact installation. The
UID-only `load_plan` entry point requires a unique installation. Construct the
`LoadRegistry` view from the installed `Registry`, resolved `SearchPaths`,
and the scanner's current `state::Snapshot`. For profile links whose
canonical targets lie outside the search roots, supply
`with_discovery` using the latest installation discovery of those same
roots. A Nix store path needs an exact CLAP candidate from that report.
Refresh the report when the configured roots or profiles change. Supply
`with_inspection_limits` if the scanner used nondefault limits.

CLAP is the only admitted format. The verifier resolves the path, enforces
the search boundary, and checks quarantine for the path and hash. It copies
the regular module into a private directory from the same no-follow read
used to calculate the digest. The scanner's file limit defaults to 256 MiB.
The digest must match the scanner's SHA-256 of the SHA-256 of the file bytes.
A successful `LoadPlan` carries the staged path, format, CLAP class ID and
declared ports. Give the host `plan.path()` and retain the plan until the
module is unloaded. Create a fresh plan for each load.

The staging policy copies a single CLAP file. Plug-ins must be self-contained
or resolve their dependencies independently of siblings in the installed
directory. A plug-in that requires module-relative siblings may fail to load
under this policy.

The optional scanner JSON `ports` array defaults to empty for existing
manifests. Each port carries `id`, `name`, `direction` (`input` or
`output`), and a `kind` object with `type` (`audio` or `note`).
Audio ports also carry `channels` from 1 through 256. There are at most
256 ports, and IDs are unique within a direction and port kind. The
plan preserves the scanner's declared port order.

Before supplying saved state to the host, the adapter calls
`load::validate_state(&plan, bytes)`. The blob holds the eight ASCII
bytes `XYNSTATE`, a one-byte version (1), a little-endian two-byte
UTF-8 class ID length (1–4096), the class ID bytes, and the opaque
host payload. The full blob is capped at 16 MiB. The adapter passes
the payload after successful validation. Both functions return typed
refusals for the Control API.
