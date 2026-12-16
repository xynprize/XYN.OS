Effort: medium (block H, prompts 21, 22 and 23)

# 21: Recall timeline model (docs/03-daw.md Recall)

Branch: `codex/c3-recall-timeline`, from `codex/c3-recall-consent` after 20b's fixes are merged into it. Code in `crates/xyn-recall`.

A view model the UI draws from: the selected streams, how much of each is buffered, gaps with their reasons (from 11's policy), and a selection for audition, trim and export.

- Selection by frame range with snapping to block boundaries as an option. Trim changes only the selection, never the ring.
- Export goes through the existing export path and 11's grants. "Send to sampler" exports a WAV and returns its SHA-256, rate and frame count, which is what Codex 2's `asset.register` needs. Don't call the Control API or edit any model crate.
- Nothing is recorded by default; the model shows which streams are authorized and which aren't, and never offers an export of an unauthorized range.

Done when tests cover: buffered and gap display after a wrap, trimming, export of a trimmed range with gaps disclosed, send to sampler returning matching metadata, and an unauthorized stream offering no export. Update `contracts/recall.md`.
