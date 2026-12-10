Effort: high (block B, prompts 02 to 04)

# 04: Plugin scanner supervisor (T04 model half)

Branch: `codex/c3-plugin-scan`, from 03's branch. New crate `crates/xyn-plugin-scan`.

The host never loads an unscanned plugin in its own process (docs/06-plugin-lab.md). Build the supervisor side:

- Run one scanner child process per plugin path with a timeout. Kill and reap it on timeout. Bound its stdout and stderr (for example 1 MiB) and treat overflow as a failure.
- The child prints one JSON manifest (vendor, name, format, UID, version, parameter list). Validate it strictly; malformed output is a failure.
- Crash, timeout, bad exit code and bad output each move the path to a quarantine list with the reason. A quarantined path is never rescanned unless the caller asks for an explicit retry, so there's no repeated scan loop.
- The supervisor stays responsive during a scan: scans run off the calling thread, and a caller can query status or cancel.
- Tests use a fake scanner binary built in this crate (a test-only bin target) that can succeed, hang, crash, exit non-zero, print garbage or flood stdout, chosen by an argument or fixture file under `tests/fixtures/scan/`. Never load a real plugin.

Done when: tests cover each failure mode landing in quarantine with the right reason, no rescan without retry, a successful manifest, cancel, and the caller staying responsive while a hanging child times out. Document the process and timeout model in doc comments.
