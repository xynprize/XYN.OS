Effort: xhigh (block D, prompts 22 and 23)

# 23: Agent scopes and dry-run (docs/09-security-licensing.md "capability-scoped script/MIDI clients")

Branch: `codex/c2-agent-scopes`, from 22's branch.

Agents drive XynOS through the same socket and MCP bridge as people. Give each connection a scope, and let any client preview an edit before it lands.

Scopes:

- Four capabilities: `read` (queries and `events.subscribe`), `edit` (model edits, transactions, undo, redo), `transport` (play, stop, record, seek, tempo) and `project` (open, save, new). `record` also needs `transport`.
- The native socket stays full-access for the owning user, as now. A connection can narrow itself with a first-frame `session.restrict` call listing the capabilities it keeps; it can never widen again. Anything outside its scope returns `PERMISSION_DENIED` naming the missing capability, with no side effects and no revision change.
- `xyn-control-mcp` takes `--scope read,edit` (default `read,edit`, so an agent can't start the transport or overwrite a project unless the user starts the bridge with more). It applies `session.restrict` on its connection and only lists tools its scope allows.
- Scope is per connection, never stored in the project file.

Dry-run:

- `project.preview` takes the same body as `project.transaction` (1–32 edits, optional `expectedRevision`) and validates it against a copy of the model without touching the engine, history, journal, receipts or revision. It returns `wouldApply`, the would-be revision, a compact diff (objects added, removed, changed, with field names) and any error exactly as the real transaction would report it.
- Preview needs only `read`. It is O(edits × affected objects), and it must reject anything over the snapshot byte budget the same way the transaction does.
- XynScript gets `--dry-run` in `xyn run` and `xyn -c`, and `:preview <script>` in the REPL, printing the diff.

Done when tests cover: each capability allowed and refused on native and MCP, narrowing twice, attempted widening, the MCP tool list per scope, `record` without `transport`; preview output equal to what the transaction then applies for at least 20 generated edit sequences (reuse the property test), preview leaving revision, history, journal and engine untouched, preview of a stale revision and of an over-budget edit, and a golden test for the CLI diff. Document both in `contracts/control-api.md`.
