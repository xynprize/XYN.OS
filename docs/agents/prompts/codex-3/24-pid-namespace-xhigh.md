Effort: xhigh (block T, prompts 24 and 25)

# 24: S1, scanner workers in their own PID namespace

Branch: `codex/c3-pid-namespace`, cut from `origin/main`.

Ethan answered S1 yes on 30 Nov 2026: put scanner and validator workers in a supervisor-owned PID namespace with a trusted init and reaper. The supervisor stays outside it, and process isolation is reported separately from the existing filesystem and seccomp results.

- Use unprivileged user plus PID namespaces where the kernel allows them, through the same launcher path the sandbox already uses. Keep `forbid(unsafe_code)`: if this can't be done without `unsafe`, stop and write the question in your notes file.
- The trusted init reaps orphans and exits when the worker exits; a worker that forks and leaves children behind can't outlive the scan.
- The report gains a `process_isolation` field: applied, unavailable (with reason) or failed.

Done when: a fake worker that forks a long-lived grandchild leaves no process behind after the scan; a worker can't signal the supervisor; on a kernel or container without the namespaces the report says unavailable (S2 decides whether the scan then runs).
