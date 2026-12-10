Effort: medium (block F, prompts 28, 29 and 30)

# 28: One action registry (docs/03-daw.md "One action registry")

Branch: `codex/c2-actions`, from `codex/c2-bundle` after 27a's fixes are merged into it.

Today labels, help text, REPL completion and TUI key hints are written separately. Make one registry in `xyn-protocol`: each action has a stable ID, label, one-line help, argument schema, required scope (from 23), and an optional default key. The CLI help, REPL completion, the TUI's key hints and help overlay, and the MCP tool descriptions all read from it. Keep default keys away from ordinary OS controls and allow user overrides from a file in the config directory.

Done when: a test fails if any route lacks a registry entry, help and completion golden tests pass, the TUI shows its hints from the registry, and duplicate or conflicting key bindings are rejected with the clashing actions named.
