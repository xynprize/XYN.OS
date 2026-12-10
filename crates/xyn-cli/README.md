# Xyn CLI

Run `cargo build -p xyn-cli --locked` to build `target/debug/xyn`. Start the
control service first. The CLI connects to `$XDG_RUNTIME_DIR/xyn/control.sock`.
Use `--socket /absolute/path/to/control.sock` to select another socket.

```sh
xyn get
xyn --bindings bindings.json run edit.xyn
xyn --bindings bindings.json -c 'ch2 vol -6'
xyn --bindings bindings.json
```

Commands print the applied response as JSON. Script inputs are UTF-8. Planning
errors include the filename or input mode, a one-based line and column, and a
UTF-8 byte range. Scripts plan against a fresh server snapshot and send a
revision-checked request. If a concurrent edit causes a revision conflict,
inspect the current snapshot before submitting the script again.

The CLI prints journal and recovery warnings on stderr, including warnings
found while reading the snapshot for a script or for REPL completion. JSON
responses on stdout keep the `journalWarning` field when the service sends it.

Run `xyn --help` for native routes. `xyn service.paths` reads the project
and sample import directories. `xyn plugin.scan '{"candidateId":"fixture"}'`
submits a host-approved candidate, and `xyn plugin.list` shows scan progress
and whether the current batch budget is spent. Waiting work resumes on the
next batch when the host has configured a scanner. Use
`xyn -c 'call("service.paths", "{}")'` from XynScript.
`xyn events.subscribe '{"kinds":["record.take","record.warning"]}'` streams
take imports. See the [Control API](../../contracts/control-api.md#maolan-live-strip)
for live playback support and Maolan's refusal messages.

The optional bindings file is supplied by the host. Set channel numbers to
stable track IDs from `xyn get`. Map aliases to installed plugin descriptors.
An optional `manifest` field in each plugin object embeds the registered
version 1 manifest. The service validates edits against the manifests it
registered independently.

```json
{
  "channels": {"2": "00000000-0000-4000-8000-000000000001"},
  "plugins": {"egg": {"pluginId": "fixture:prism-eq"}}
}
```

Use a quoted track name such as `"Dusty snare".insert(egg)` to refer to a
unique snapshot label. Numeric channel bindings remain useful when labels
are duplicated. Bindings stay fixed for the life of the CLI process.

Start the REPL with `xyn` or `xyn repl`. Enter one script per line. Use the
arrow keys for in-session history and Tab for track names, aliases, manifest
parameter IDs and numeric unit suffixes. `:get`, `:undo` and `:redo` use the
service's live state and history. Exit with `:quit`, Ctrl-D or Ctrl-C.

## Manual terminal restoration check

In a terminal, capture `before=$(stty -g)`. Start the REPL and submit
`:quit`, then check `test "$(stty -g)" = "$before"`. Repeat with Ctrl-D and
Ctrl-C at an empty prompt. Finally, enter an invalid script, verify that the
prompt returns, exit with `:quit`, and compare the settings again. For a
client error, point `--socket` at an absent socket and enter `:get`.
