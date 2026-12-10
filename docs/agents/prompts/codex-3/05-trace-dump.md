Effort: medium (block E, prompts 05, 06, 13 and 07)

# 05: `xyn-trace-dump` diagnostic tool

Branch: `codex/c3-trace-dump`, from 12's branch. Binary target in `crates/xyn-trace`.

`xyn-trace-dump <pw-dump.json>` prints the 03 graph as plain text or `--json`: sources, sinks, streams and links with rate, channels and media type, plus warnings (unlinked inputs, rate mismatches between linked nodes). The output is sanitized: no process IDs, user names, host names or audio content, as docs/05-audio.md asks for diagnostic export. `--diff a.json b.json` prints 03's diff. `--events log.jsonl` replays a 09 event log onto the dump first, and `--plan edit.json` prints 08's plan or its error, without applying anything.

Done when: golden tests cover text, JSON and diff output for the 03 fixtures, and a test shows sanitized fields never appear in output.
