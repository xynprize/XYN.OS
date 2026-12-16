Effort: medium (block V, prompts 29 to 31)

# 30: helper binaries

Branch: `codex/c3-helper-binaries`, from 29's branch.

Small binaries so systemd and the daemon can run your libraries as separate processes: `xyn-plugin-scan` (scan the 29 paths, write the registry, exit codes for success, partial and refused) and `xyn-trace` (print the live graph once or follow it as JSON lines). No new behaviour; thin wrappers with `--help`.

Done when: integration tests run both binaries against fixtures and check exit codes and output.
