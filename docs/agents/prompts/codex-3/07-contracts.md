Effort: medium (block E, prompts 05, 06, 13 and 07)

# 07: Contracts for Recall, Trace and the scanner

Branch: `codex/c3-contracts`, from 13's branch. Include 08 to 13's APIs (patch planner, event model, device policy, Recall policy, scan queue).

Write `contracts/recall.md`, `contracts/trace.md` and `contracts/plugin-scan.md` from the code as built: public types and calls, errors, limits and defaults, Big-O, what is real-time and what isn't, consent rules, and what is still unverified without PipeWire, devices or real plugins. List open questions for the architect, such as how Recall and Trace will be exposed through the Control API. Don't edit `contracts/control-api.md`; that's Codex 1 and 2's.

Done when: every public item in the three crates appears in its contract, and `cargo test --workspace --locked` still passes.
