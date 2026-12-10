Effort: medium (block P, prompts 37 and 38)

# 38: CLI, XynScript and TUI parity, contracts

Branch: `codex/c2-daemon-parity`, from 37's branch.

Every route from 31 to 37 gets a `xyn` command, a XynScript form and an action-registry entry (28). The TUI mixer shows solo, pan, phase, swap, separation, FX-off and live meters (from 36, when present), and an engine status line from 33. Update `contracts/control-api.md` and your notes file, close the chain.

Done when: the parity test that lists routes against CLI commands passes, TUI pseudo-terminal tests cover the new mixer controls, and the TUI never shows a value before the engine acknowledges it.
