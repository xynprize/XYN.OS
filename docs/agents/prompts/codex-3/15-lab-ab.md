Effort: xhigh (block F, prompts 14, 15 and 16)

# 15: Plugin Lab A/B sessions (docs/06-plugin-lab.md, second paragraph)

Branch: `codex/c3-lab-ab`, from 14's branch. Code in `crates/xyn-plugin-lab`.

The Lab compares a new build against the previous one in a test workspace that is never the user's production project. Build the session model and its safety rules. It decides; a later engine adapter carries the decisions out.

- A Lab session names its test workspace, a fixture set (by ID and hash only; Codex 1 is building the generator, so don't depend on it), and two builds A and B from 14's registry.
- Swaps never replace a loaded binary in place. A swap returns a plan: unload A, load B in a fresh worker, at the next safe transport boundary (stopped, or a bar boundary from an injected position). Never while recording; a request while recording returns a deferred decision with the reason.
- Parameter state: carry A's parameters to B only when every parameter ID matches in type and range, and only after explicit confirmation. Otherwise B starts from defaults on a copy of the state and A's state is kept untouched. Report exactly which IDs differ.
- Level match is optional and off by default; when on, the plan carries a gain offset measured by 18 later, so leave it as a field the caller fills.
- Refuse a session whose workspace path is the production project's path, and refuse two builds with the same hash.
- Results are a report with session ID, both build hashes, fixture hashes, every decision taken, and the time from the injected clock. Export JSON.

Done when tests cover: swap while stopped, swap while playing (deferred to the boundary), swap while recording (refused with reason), compatible state with and without confirmation, incompatible state reset on a copy with the differing IDs listed, the production path refused, same-hash builds refused, and report JSON golden output.
