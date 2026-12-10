Effort: high (block I, prompts 30 to 33)

# 33: export options: loop region, tail, stems (docs/03-daw.md Arrange: "loop region and sample rate, bit depth and tail options"; stems P1)

Branch: `codex/c1-render-stems`, from 32's branch. Code in `crates/xyn-render`.

- Range: render a loop region (start and end frame) instead of the whole plan.
- Tail: `cut` (stop at the end), or `until-silent` (keep rendering after the end until the master stays below a threshold for a hold time, capped at a maximum). Report the actual tail length.
- Stems: `--stems` writes one WAV per selected track or bus (post-fader, through the master's PDC so stems line up sample-exact with the mix), plus the mix, each with its own report.
- Publication: all-or-nothing. Stage every file, then publish under the directory lock; if any destination collides with an input, another stem, or an unrelated existing file that isn't the renderer's own output, refuse before writing anything. Reuse 27 and 27b's marker approach; don't invent a second one.

Tests: stems summed equal the mix within a stated float tolerance; every stem starts on the same frame as the mix; `until-silent` stops at the right frame for a decaying tone and respects the cap; a collision with an unrelated file refuses and leaves every file byte-identical; a loop-region render matches the same frames of a full render.
