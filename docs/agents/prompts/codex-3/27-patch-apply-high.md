Effort: high (block U, prompts 26 to 28)

# 27: apply a Patch plan

Branch: `codex/c3-patch-apply`, from 26's branch.

Turn a validated patch plan into link changes through `pw-link` child processes:

- Dry run prints the exact commands and the expected graph after.
- Apply runs them in order, re-reads the live graph (26) after each, and on any failure rolls back the links it made, then reports what state the graph is in.
- Never touch links the plan didn't name. Respect the device policy.

Done when: a fake `pw-link` on `PATH` in tests shows ordered application, rollback on a mid-plan failure and refusal of an unvalidated plan.
