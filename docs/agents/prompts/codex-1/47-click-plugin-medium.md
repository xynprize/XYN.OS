Effort: medium (block S, prompts 47 and 48)

# 47: metronome and count-in as a plug-in

Branch: `codex/c1-click-plugin`, from 46's branch.

Add Plug-in 2, Xyn Click, to `xyn-plugin-wrap`: follows host transport tempo, meter and position; accent on the bar; count-in bars as a parameter; monitor-only by default. Reuse 34's click synthesis. Same no-allocation rules and in-process host tests as 43.

Done when: at 120 BPM in 4/4 the in-process host renders clicks on the exact frames, tempo changes move the next click correctly, and the allocation test passes.
