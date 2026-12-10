Effort: high (block E2, prompt 27a)

# 27a: Devin review fixes for #54 to #58

Branches: put each fix on the branch its PR lives on, one commit per item with its test, then merge forward in order: `codex/c2-events` (#54), `codex/c2-agent-scopes` (#55), `codex/c2-note-edits` (#56), `codex/c2-scenes` (#57), `codex/c2-bundle` (#58). Push each. Never rebase or force-push. Each test must fail before its fix and pass after. Block F (28) is cut from `codex/c2-bundle` after this.

Items marked (verified) Claude traced in the code. The rest are Devin's claims: confirm each against the code first. If one is wrong, skip it and say why in the notes file. Do the red and security items first.

## #54 `codex/c2-events` (mcp.rs)

1. (verified) The pump worker loops `while let Ok(Some(event))`, so a read error ends notifications silently. Surface the error, or close the stream with a terminal notice the client can see.
2. (verified) A filter change creates the new subscription before dropping the old one, so it fails at the 16-subscriber cap. Don't fix this by dropping the old one first: a replacement that fails native validation (for example kinds `["history","history"]`, INVALID_ARGUMENT) would then leave the client with no feed. Try the new native subscription while the old pump stays alive. Only if that hits the cap, release the old slot and retry. On success, stop the old pump before you acknowledge and start the new one. On a validation error, keep the old pump. Tests: replacement at the cap succeeds; a rejected replacement still receives an event on the original filter. (If you already did this item, leave it: 27b covers the rejection case.)
3. (verified) `NotificationPump::drop` joins a worker that can block on a stdout write, so shutdown hangs. Make the write bounded or interruptible so drop always returns.
4. Events can arrive out of order during project open. Confirm first.

## #55 `codex/c2-agent-scopes`

5. `project.preview` skips the journal limit check.
6. `project.preview` returns no result when the `commands` field is absent. Return a typed error or an empty preview, and document which.
7. (security) The restriction handshake in `unix.rs` (about lines 150-154) is unbounded. Bound both its size and its time.
8. (security) Asset preview hashing runs on the control thread (`session.rs` about line 257). Bound the bytes or move it off that thread.

## #56 `codex/c2-note-edits`

9. (red) Schema 7 journal replay adds per-note IDs and can push an edit over the unchanged model budget. Recovery then marks the journal incomplete, and a save to the same path truncates the whole journal, losing the unreplayed edits. Make the budget allow for ID expansion, and never let a save clear a journal that recovery marked incomplete. Fix together with 13, and add a fixed fixture at the exact boundary.
10. Independent pattern copies keep the source name, so name-based XynScript note commands then fail as ambiguous. Give copies a unique default name.
11. The MCP tool schemas don't express the conditional requirements: `expectedRevision` when `cursor` is present, and `newPatternId` only in independent mode.
12. The parser treats `notes.` as a piano-roll edit even when `notes` is a track name. Check the next token before deciding.

## #57 `codex/c2-scenes`

13. (red) The 8 to 9 schema migration adds 28 bytes of empty collections, so a model at the 2 MiB limit no longer opens. Same budget class as 9; one fix for both, with a fixed boundary fixture.
14. (red, verified) Capture loops over `launches.tracks` without checking that each track still exists, so after `track.remove` the whole capture fails. Reconcile launches after removals, including across undo and redo.
15. (red) Capture uses a clip's current trim, not the bounds it had at launch. Store the launched asset and bounds with the launch.
16. (red) Mixed pattern and audio capture floors the audio start, which overlaps the pattern end, so the batch is rejected. Round the start up and the end down, and test at non-integer boundaries.
17. Captured audio drops the source clip's fades.

## #58 `codex/c2-bundle`

18. (red) `project.save` aimed at a bundle exported from a bare project overwrites it with root-relative paths, which breaks its audio. Allow a save into a bundle only through that bundle's active writer.
19. (verified) `storage.rs:205` decides bundle versus file by `ends_with(".xyn")`, so a legacy regular file named `Song.xyn` won't open. Decide by file type, with a no-follow check.
20. With a bundle open, `asset.register` resolves inside the bundle rather than the project root that the contract specifies.
21. A reopened bundle loses the original sample paths, so path-based `sample(...)` scripts fail. Keep the original selector.
22. (security) A read-scoped `project.audit` can hash missing-asset siblings synchronously and block other clients. Bound the bytes it hashes or move it off the control thread.

Devin has nine more flags visible only on its own site (3 on #54, 1 on #55, 2 on #56, 3 on #57, 2 on #58). Don't go looking for them; Ethan may paste them later.

Done when every confirmed item has its test, the five branches are merged forward and pushed, and the notes file lists the commit per item and any item you skipped with the reason.
