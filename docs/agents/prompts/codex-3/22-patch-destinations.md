Effort: medium (block H, prompts 21, 22 and 23)

# 22: Valid destinations for Patch (docs/03-daw.md Patch)

Branch: `codex/c3-patch-destinations`, from 21's branch. Code in `crates/xyn-trace`.

The Patch view highlights where a dragged port can go. Add a query: for a source port, list the destination ports it may link to, each marked allowed, needs consent (08's source consent for Recall), needs a delayed edge (would close a feedback loop), or refused with the reason (wrong media type, wrong direction, already linked, channel mismatch without downmix permission).

Use 17's per-member vertices for ambiguous nodes. State the Big-O; one query should be one graph traversal, not one per candidate.

Done when tests cover each mark, a feedback loop offered only with a delay, ambiguous members, and agreement with 08's planner for every candidate in a generated graph (property test).
