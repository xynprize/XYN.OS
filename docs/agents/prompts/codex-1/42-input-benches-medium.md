Effort: medium (block M, prompts 41 and 42)

# 42: input benchmarks and README

Branch: `codex/c1-input-benches`, from 41's branch.

- Criterion benchmarks (already used in the workspace) for `Resolver::handle`, `LiveNotes::drain_block` at 64 and 1024 frames with 0, 8 and 128 queued notes, and keymap load for each preset. Report the numbers you measured in Codex Cloud as Codex Cloud numbers, with the machine caveat; no latency claims about real hardware.
- `crates/xyn-input/README.md`: what the crate does, the modes, how to add a binding, how scripts and macros bind, the privacy rule from 38, and what integration is left (daemon, shell, device permission, sampler adapter).
- Mark prompts 37 to 42 done in the notes file with head commits and test counts, and list open questions for Ethan.

Checks as usual. Then stop: this is the end of the input chain.
