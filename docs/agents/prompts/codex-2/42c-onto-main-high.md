Effort: high (block W4, prompts 42c, 42b and 43a)

# 42c: put 43's clip edits on main, drop your 41a

What changed: on 2026-12-02 Ethan merged everything through combined PR #130. `origin/main` now holds your 39, 40 and 41 (#122, #123, #124), #105, #121, the pattern playback thread's #128 (instrument tracks, `instrument.set`, `instrument.setSample`, sampler definitions, pattern playback), recording (#125), the sampler window (#127) and Settings (#126).

You ran 41a on `codex/c2-instrument-sound` (53ee478, 2cb7a36) before the chain moved 41a to the pattern thread. Main's #128 owns that work now, so your 41a does not land. Your 43 on `codex/c2-clip-edits` (b7d5d7d, a3a1d11, d7ddd55, a3d0bd9) does land, rebuilt on main.

Branch: `codex/c2-clip-edits-main`, from `origin/main` after `git fetch origin`.

1. Cherry-pick b7d5d7d, a3a1d11, d7ddd55 in order. Do not cherry-pick 53ee478, 2cb7a36 or either merge commit.
2. Where 43 touched `instrument.rs`, `actions.rs`, `routes.rs`, `render.rs`, `project.rs` or `arrangement.rs` lowering, keep main's instrument types, routes and export path exactly, and fit the clip edit routes (`clip.move`, `clip.resize`, `clip.remove`, `audioClip.move`) beside them. If a 43 test relied on your 41a `instrument.set` shape, rewrite it against main's shape; don't change main's.
3. Pattern clips: main's #128 plays pattern clips live. `clip.move`/`clip.resize`/`clip.remove` stay model and export edits here; the live adapter side for pattern clips stays with the pattern thread, and audio clips go live in 44. Say so in the contract.
4. Move your Block W verification notes (a3d0bd9) into `docs/agents/codex-2.md` by hand, noting 41a was superseded by #128 and not merged.
5. Tests: fmt, clippy `-D warnings`, the locked workspace tests, the daemon render fixture and the Maolan ALSA-null check, as in Block W. Script lowering and CLI parity tests for the clip routes must pass on main's instrument shape.
6. Push and open a draft PR into `main` titled "Codex 2 prompt 43: clip edit routes (on main)". Leave `codex/c2-instrument-sound` and `codex/c2-clip-edits` as they are; Claude closes them out.

Then run 42b from this branch, then 43a.
