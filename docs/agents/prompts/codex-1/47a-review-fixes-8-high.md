Effort: high (block L, prompts 47a, 39 and 40)

# 47a: review fixes on Xyn Click (Devin on #107)

Branch: `codex/c1-click-fixes`, cut from `origin/codex/c1-wiring-contracts`. Run it first in block L, before 39; 39 and 40 stay on the chain 5 stack, so merge this branch into 39's branch when you start 39.

Each fix gets a regression test that fails before the fix.

- Red: during a real-time export the click still plays through the plug-in's main stereo output; CLAP's render mode says nothing about exporting, so the `Offline` mute alone can't keep the click out of a bounce. docs/03-daw.md keeps monitor audio out of exports. Keep the offline mute as a fallback, and write in `contracts/sampler.md` (or the click's contract) that the host must route Xyn Click to a monitor path excluded from export; Claude wires that in the Maolan adapter. If CLAP gives a way to mark the port as monitor-only, use it; say what you found.
- Red: when host preroll is longer than the count-in, the click plays the first bars and goes silent in the bars just before recording, because it keeps the first preroll bar seen rather than the recording boundary. Gate the count-in on the N bars leading into the boundary. Take the boundary from the host where it can give it; for a generic CLAP host that only flags preroll, define and document an explicit fallback instead of treating the first N bars as the count-in. Replace the test that asserts the gap.
- Yellow: a small tempo-ramp correction is treated as a seek, cutting the sounding click and dropping a beat crossed at the block boundary. Track continuity apart from exact position agreement: keep the previous sample and voice for small drift, re-anchor to the host's position, and still clear both on stop, reset and real jumps. Test a ramp crossing a beat at a block boundary; keep the seek test.
- Yellow: `count_in_value` rounds a fractional value (1.75 gives 2 bars); CLAP stepped parameters truncate. Truncate.

Done when: every item has its test, `scripts/check` passes, and the notes file lists each fix with its test name.
