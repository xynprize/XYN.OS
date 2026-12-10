Effort: high (block E2, prompt 23a)

# 23a: Devin review fixes for PRs #38, #40 and #41

Branches: put each fix on the branch its PR lives on, one commit per item with its test, then merge forward in order: `codex/c1-media-fixes` (#38), `codex/c1-render-export` (#40), `codex/c1-midi-sched` (#41). Push each. Never rebase or force-push. Each test must fail before its fix and pass after. Claude checked every item against the code; line numbers are at the branch heads Claude reviewed (`codex/c1-media-fixes` 008808e, `codex/c1-midi-sched` 5a28a48). Block F (24 onward) is cut from `codex/c1-midi-sched` after this.

## #38 (`codex/c1-media-fixes`)

1. The MP3 waveform cache is never rebuilt (also reported on #40). `waveform.rs:9` still has `VERSION` 1, and `read_header` (275-292) accepts short caches written by the old decoder. Bump `VERSION` to 2. Test in `tests/mp3_regressions.rs`: write a valid version 1 `.xynwave` with a short frame count for the untagged VBR fixture, call `open_waveform`, and check the full frame count and that the cache was replaced.
2. Appended artwork breaks MP3 import. `check_extent` (`mp3.rs:31-50`) returns only a count, and `decode` (`audio.rs:86-87`) hands Symphonia the whole file, whose `next_packet` loosely syncs on MPEG-looking bytes inside the tag. Return the validated audio end offset and wrap the file in a bounded `MediaSource` (reads stop at the end, seek clamps, `byte_len` is the end). Test: a non-empty appended ID3v2.4 tag whose body holds a Layer I header (`FF FE ..`) plus a frame's worth of bytes; decode succeeds with the untagged frame count.

## #40 (`codex/c1-render-export`)

3. Render export can overwrite its own plan or a source. `run` (`export/mod.rs:136-182`) never compares the output WAV or its `.json` report with the plan or source paths. Collect the canonical plan path and resolved source paths (including symlink targets) in `plan::load`, and reject collisions before staging. Tests in `tests/cli.rs`: output equal to a source; report equal to the plan (a plan named `out.wav.json`); inputs byte-identical afterwards.
4. Float staging hits the 4 GiB RIFF cap. `mod.rs:141-148` stages stereo `f32` at the plan rate, and `wav.rs:71-78` caps at `u32::MAX` (about 93 minutes at 96 kHz), though 24-bit 44.1 kHz output would fit. Stream `Renderer::next_block` into the block-level resampler, keeping the length rounding and tail flush; fall back to raw headerless `f32` staging. Test with a small injected limit.
5. A master without an `id` is rejected. `plan.rs:44` has `id: String` with no default, though the README (lines 80-82) says the master defaults to `"master"`. Make `id` optional for the master only. Tests: `"master": {"gain": 0.5}` renders at half gain; a track without an `id` still fails.

## #41 (`codex/c1-midi-sched`)

6. Stuck notes after All Notes Off. FIFO pairing (`lib.rs:292-303`) ignores CC 123. Repro: on(0,60), cc123(4), on(8,60), off(12,60), `seek_tick(8)`, and the note-off is never sent. On CC 123, clear that channel's pairings and set `end_frame` on outstanding note-ons; in `process_block`, drop that channel's notes from active and slots without emitting offs. Leave pedals alone. Add the repro as a test.
7. A same-tick note-off jumps ahead of controllers. The sort key `(frame, !note_off)` at `lib.rs:318` moves every off first, but the spec only needs offs before ons. Use a stable pass that moves an off ahead of earlier same-frame note-ons only. Test: on(0,60), cc64=127(4), off(4,60) gives the CC, then the note-off.
8. Notes dropped with slots free. `lib.rs:446` checks `active.len() >= out.len()` and ignores releases already reserved in the block. Repro: a 2-slot buffer, on 60 and 61 in block 1; in block 2, on 62 at 0 and off 60 at 25 gives `dropped_note_ons` 1. Admit when `active.len() - pending_prior_releases < out.len()`. Add as a test.

One more #40 finding (a rejected render overwriting the previous WAV's report) waited for Ethan's decision; it is now prompt 27 (block G).

Done when all eight have their tests, the three branches are merged forward and pushed, and the notes file lists the commits per item.
