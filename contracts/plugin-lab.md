# Plugin Lab library contract

`xyn-plugin-lab` runs on Linux and belongs off the audio callback. Registry
inspection and persistence do disk I/O. A/B sessions produce control-plane
plans. Measurement consumes supplied buffers. Validation supervises trusted,
host-installed executables. The caller owns the scheduling, project paths,
audio buffers and engine integration.

## Immutable build registry

| Public API | Contract |
| --- | --- |
| `BuildHash`, `BuildRecord` | The 32-byte SHA-256 identity includes relative paths and file contents across the bundle. The immutable record holds `hash`, `source_commit`, `format`, `architecture`, `class_uids`, `vendor_version`, `dependencies` and `registered_at`. Formats are `Format::Vst3`, `Clap` and `Lv2`. Registration currently accepts VST3 on `Architecture::X86_64`. |
| `Limits::default`, `Registry::new` | The defaults are `settle_ticks` 500, `max_pending` 256 and `max_records` 1024. The scanner's `inspection` limits are depth 10, 4096 entries, 256 MiB per file and 256 KiB of moduleinfo. Ticks belong to the caller's monotonic clock. |
| `Registry::register`, `Metadata`, `Registration` | Register by directory path, format and optional source commit/dependency labels. Require two matching inspections at least `settle_ticks` apart. Return `Pending`, `Registered` with an immutable record or `Existing` for known content. An incomplete or changing bundle resets the settle window. A VST3 requires an x86-64 Linux module and valid moduleinfo in `Contents/Resources` or the legacy location. Inspection takes O(bytes + entries log entries). |
| `Registry::poll_drop`, `PollResults` | Inspect entries in the caller's drop directory and return path/result pairs. Stage complete bundles elsewhere and publish by atomic rename. It takes O(directory entries log entries + inspected bundle work) and clears observations for removed entries. |
| `Registry::by_hash`, `by_uid`, `previous_build`, `duplicate_groups`, `DuplicateGroup` | Lookup by hash, iterate by class UID newest-first, or find the predecessor for a class UID. Index setup/lookups use ordered maps. Groups report `class_uid`, `vendor_version` and all member `builds` when different hashes make the same claim. Group iteration costs O(index size + emitted hashes). |

The root `Error` covers `UnsupportedFormat`, `FormatMismatch`, `Inspection`,
`DropDirectory`, `DropLimit`, `Metadata`, `PendingLimit`, `RecordLimit`,
`StorageCapacity` and `ClockReversed`. A terminal metadata rejection
frees its pending observation. The registry accounts for the exact encoded
record size before insertion within the 1 MiB persistence budget. Moduleinfo has a version label, 1–512 class entries and
32-digit hexadecimal class UIDs. Dependency labels are deduplicated and
capped at 512 entries. Labels are at most 512 bytes and exclude control
characters. A source commit is 7–64 hexadecimal digits supplied by the
caller. Content identity is independent of the metadata the caller supplies.
Registration can record a valid bundle above 512 MiB in total within its
inspection limits. The validator's staging size cap still applies when
running that build.

`Registry::save` and `Registry::load` use version 1 of `lab-builds.json`, capped
at 1 MiB. Save publishes immutable build records via a synced same-directory
replacement. Load returns `Load { registry, warning }` and reconstructs the
indexes and clock epoch. Corrupt, oversized or newer data is preserved in
a sibling file. `StoreWarning` contains `preserved_name` and `reason`
(`WarningReason::TooLarge`, `Malformed` or `Version`). `StoreError` covers
`Io`, `TooLarge`, `Encode` and `RecordCapacity`. A valid file above
the current record limit stays in place. Save takes O(serialized bytes). Load adds the
cost of inserting build and class indexes. Pending observations and
validation reports are session data.

## A/B swap planning

`session::Config` specifies `session_id`, an isolated `workspace`, fixture
list and two distinct registered hashes `a` and `b`. Each `Fixture` has a
unique `id` and a caller-supplied `hash`. `session::Session::new` resolves and
rejects overlapping production and test directories, validates both
builds and requires at least one fixture. It takes O(log builds + fixtures
log fixtures) plus path resolution. `Session::workspace` returns the
canonical test directory in O(1).

`Session::request` takes `Transport`, `SwapRequest` and a monotonic tick.
`SwapRequest` identifies the `Side` swapped `from`, the `loaded` and
`destination` parameter schemas, state `values`, `confirm_carry` and
`level_match`. `Schema` maps parameter IDs to `ParameterSpec` (`Float` or
`Integer` range/default, or `Toggle` default). `State` maps IDs to
`ParameterValue` of the corresponding type. `LevelMatch` defaults to
`enabled = false`, with no `measured_gain_db`. The caller supplies any
finite measured correction when enabled.

`Decision::Deferred` has `Deferral::Recording` or `NextBar` for
`Transport::Playing` between boundaries. `Decision::Ready` contains
a `Plan` with a `boundary` of `Boundary::Stopped` or the exact `Bar`. The adapter calls `Plan::valid_at` in O(1)
immediately before unloading. Its ordered `operations` are
`Operation::Unload` and `LoadFreshWorker` with the registered build and
validated parameters. The `transfer` (`StateTransfer`) is `Carried` only
after confirmation and exact agreement on parameter IDs, types and ranges.
Otherwise it is `Defaults`. `differences` gives a `ParameterDifference`
(`id`, `reason`) for each mismatch. `Difference` distinguishes
`MissingFromLoaded`, `MissingFromDestination`, `Type` and `Range`. Planning costs O(parameters log parameters), with
O(parameters) retained in an accepted plan. A deferral takes O(1) amortized.

`TimedDecision` stores a `tick` and `decision`. `Session::report` borrows a
`session::Report` containing session ID, hashes, fixtures, `decisions`
and `reported_at`. `Report::json` takes O(output bytes). The log grows
with decisions retained by the session. `session::Error` covers
`Workspace` I/O, `ProductionWorkspace` alias, `SameBuild`, `UnknownBuild`,
`InvalidFixture`, `InvalidSessionId`, `InvalidSchema`, `InvalidState`,
`InvalidGain`, `ClockReversed` and `BarOverflow`. The caller handles
engine command application and recovery.

## Captured-buffer measurements

`measure::measure` accepts nonempty interleaved input/output `f32` and
`Settings`. Geometry uses `sample_rate_hz`, `block_frames`, `channels`
(1–64) and the caller-declared `input_end_frame`. Settings also carry the
`fixture_hash`, `build_hash`, `kind` and optional `seed`.
The caller sets `FixtureKind` from the fixture's intended use. Use `Impulse`
for a single impulse, `Click` for click fixtures, `Random` for noise,
`Sweep` for sweeps, and `Other` or `Nonlinear` for custom aperiodic
timing fixtures. Classify the 1 kHz sine and other steady periodic tones
as `SteadyTone`. The report repeats the hashes, rate, block size, channels
and seed.

| Public result | Calculation and units |
| --- | --- |
| `Latency` | Impulse uses the dominant peak offset in frames. Correlation fixtures fit a delayed and gain-scaled copy of the full fixture over the inclusive range from zero to `max_lag_frames`. The report records the typed `LatencyOutcome`, optional `measured_frames`, `reported_frames` from `reported_latency_frames`, `tolerance_frames` and optional `mismatch`. A measured correlation also gives `polarity` (`normal` or `inverted`) and `confidence` (an absolute normalized dot product from 0 to 1). |
| `Sanity` | Counts `nan_samples`, `infinite_samples` and `denormal_samples_after_input`, records the zero-based interleaved `first_nonfinite_sample` and finite `dc_offset_per_channel` in full scale. |
| `Tail` | Looks after the input end for the last frame at or above positive finite `tail_threshold` in full scale. Nonfinite values prevent settling. `Settled` gives frames and seconds. `Truncated` gives observed frames when the recording ends before a below-threshold tail. |
| `Bypass`, `Null`, `NullDb` | Optional bypass `output` of the same length uses the level-match `gain_offset_db` before subtraction. `residual_rms` is full scale and `residual_dbfs` is `DbFs` or typed `NegativeInfinity`. Random or nonlinear fixtures require a seed to report a null. |

For `SteadyTone`, latency reports `NotApplicable` with the reason
`periodic fixture`. The status is `not_applicable` in JSON and CSV. JSON
includes `latency.reason` and CSV includes a `latency_reason` row. Sanity,
tail and optional bypass measurements still run.

Impulse, sanity, tail and bypass each take O(samples). For correlation,
render the entire fixture followed by at least `max_lag_frames` of silence.
Pass the original fixture as input and the full capture as output. Shorter
captures return `InsufficientCaptureCoverage`. Bypass null still takes a
separate output of the same length as the input.

The lag with the largest absolute fixture-to-capture dot product minimizes
the squared residual over the full capture. The dot product's sign gives
polarity. Capture energy includes every output sample and is used only to
compute confidence. Silent signals and confidence below 1e-6 yield
`NoMatch`. A relative tie within 1e-6 or nonfinite samples yield
`Inconclusive`. Polarity and confidence are null in JSON and blank in CSV
when no correlation fit is reported.

Correlation takes O(input samples + output samples + requested lags ×
nonzero input samples) time and O(nonzero input samples) scratch space.
Only nonzero input samples take part in each dot product. A search that
would exceed 16 Mi sample comparisons returns `WorkLimitExceeded` with
sanity, tail and bypass still available.

Output ending before `input_end_frame` still gives a report with a
truncated tail and zero observed tail frames. `measure::Error` covers
`InvalidGeometry`, `InvalidThreshold`, `InvalidBypass` and
`NonDeterministicNull`. `measure::Report`
exposes `latency`, `sanity`, `tail` and `bypass` via `json` and `csv`
in O(output bytes), with explicit unit labels in CSV.

## Validator runner

`validator::Validator` holds `kind`, the absolute host `executable` path
and the scanner `sandbox` policy. `Kind` is `Pluginval` or `Vst3`. The
host selects installed tools and configures their runtime paths. `Options`
accepts optional `strictness` (1–10), `sample_rates_hz` and
`block_sizes_frames` (at most 16 positive values each), and a nonzero
`timeout` per supervised process. Help and version probes run before
validation. The SDK usage banner may accompany exit 1, as in SDK 3.8.0.
Requested options must be advertised as exact flags.
SDK releases without those flags use their built-in matrix when the
caller leaves the options absent. The worker stages and verifies the
input against its registered hash before loading the read-only bundle
under the sandbox's available filesystem policy.

`Validator::validate` runs up to three supervised processes through the
scanner's launcher, applies its wall and kernel limits, and attaches the
latest `Report` by `build` and `kind`. Every invocation requires the
launcher PID namespace and seccomp policy. A refused setup reports
`Failure::SandboxStage { stage }` and starts no validator process. It uses
O(bundle bytes + entries log entries + captured output). `Registry::validation`
queries that report in O(log builds). Reports include `version`, `outcome`,
`tests`, `warnings`, `exit_code`, `signal`, `sandbox` and raw
`stdout`/`stderr` capped at 128 KiB each. Each `TestResult` has `name`,
`passed` and `message`. `Outcome::Pass` requires recognized individual results,
a success summary and exit zero. A failed or incomplete case remains
`Outcome::Fail`, `Unparsed`, `UnsupportedOption`, `ProbeFailed` or
`ExecutionFailed` with a scanner failure such as crash, timeout, output
overflow or changed input. `validator::Error` distinguishes
`UnknownBuild`, `InvalidOptions` and sandbox `Configuration` failures.
[pluginval CLI](https://github.com/Tracktion/pluginval/blob/286684f72062250fd2494681b7ebdcb721f09e0d/source/SettingsParser.cpp) · [VST3 SDK validator](https://github.com/steinbergmedia/vst3_public_sdk/blob/master/samples/vst-hosting/validator/source/validator.cpp)

## Verification and open decisions

Workspace fixtures cover immutable registration, A/B decisions, generated
buffer measurements and fake validator output. For package-only Lab tests,
build the scanner's `xyn-scan-sandbox` binary in the same Cargo target
directory first. Real plugin hosting,
release strictness, tool-version compatibility and Landlock isolation
require the target tools and kernel. The architect needs to decide which
engine hosts Lab workers, how worker state and delays are negotiated,
where persistent validation evidence lives and how build hashes reach
Codex 2's project bundle lock file. [Scanner sandbox](plugin-scan.md#sandbox)
