Effort: xhigh (block T, prompts 24 and 25)

# 25: S2, refuse the scan when the filter can't be installed

Branch: `codex/c3-seccomp-required`, from 24's branch.

Ethan answered S2 yes on 30 Nov 2026: network and process-group filtering is a required setup stage. `Launch::confine` must return a typed failure before the tool runs when the seccomp filter can't be installed, instead of recording "unavailable" and continuing. An unsupported kernel means no scans until the deployment supports it.

Also decide and document whether S1's `process_isolation: unavailable` refuses the scan too; recommend refusing, and note it for Ethan.

Done when: an injected setup failure (using the existing seccomp dependency) yields the typed error with no tool started; the scan queue marks the plug-in as not scanned rather than quarantined; the contract and notes describe the deployment requirement.
