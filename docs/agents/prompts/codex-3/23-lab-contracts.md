Effort: medium (block H, prompts 21, 22 and 23)

# 23: Contracts for chain 2

Branch: `codex/c3-lab-contracts`, from 22's branch.

Write `contracts/plugin-lab.md` from the code as built (registry, A/B sessions, measurements, validator runner) and update `contracts/plugin-scan.md`, `contracts/trace.md` and `contracts/recall.md` for 16 to 22. Each covers public types and calls, errors, limits and defaults, Big-O, what is real-time safe, and what isn't verified without a real plugin, validator, kernel feature or PipeWire. List open questions for the architect, such as how the Lab runs plugins once an engine is chosen, and how build hashes reach Codex 2's project bundle lock file.

Done when every public item in the changed crates appears in its contract and `cargo test --workspace --locked` still passes.
