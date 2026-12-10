Effort: xhigh (block F, prompts 14, 15 and 16)

# 16: Sandbox for the scanner child (docs/09-security-licensing.md, T04 and T19)

Branch: `codex/c3-scan-sandbox`, from 15's branch. Code in `crates/xyn-plugin-scan`.

Third-party plugins run native code when scanned. Today the supervisor applies a timeout and leaves sandboxing to the launcher (`contracts/plugin-scan.md`). Add a sandbox the supervisor applies itself, so every caller gets it.

- Before exec: an empty environment except a fixed allow-list, a private temporary directory as working directory, all inherited descriptors closed except the result pipe, no new privileges, and resource limits for address space, CPU seconds, open files, file size and process count (configurable, with stated defaults).
- Filesystem: read-only access to the plugin bundle and the system library paths the host passes in, write access only to the private temp directory. Use Linux Landlock through a maintained crate with a permissive licence. Probe the kernel's Landlock ABI first. When Landlock isn't available, the scan still runs with the other limits and the result says plainly that filesystem confinement was unavailable; never claim it was applied.
- Network: refuse sockets where the available mechanism allows it, and report when it doesn't.
- The workspace keeps `forbid(unsafe_code)`. Use safe wrappers (rustix, the Landlock crate). No setuid helpers and nothing that needs root.
- The sandbox report goes into every scan result: which limits and confinements were applied, which were unavailable.

Done when the fake scanner (extend it with test-only modes) shows: writing outside the temp dir denied when Landlock is available, reading an unlisted path denied, a memory hog stopped by the address-space limit, a fork bomb stopped by the process limit, an inherited descriptor not visible, environment variables not leaked, and on a kernel without Landlock, a result that reports it as unavailable. Tests that depend on Landlock skip with a printed reason when the kernel lacks it, and the notes file says which ran in Codex Cloud. Update `contracts/plugin-scan.md`.
