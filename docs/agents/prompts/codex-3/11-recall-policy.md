Effort: high (block D, prompts 09 to 12)

# 11: Recall capture policy and consent (T11, docs/05-audio.md XynRecall)

Branch: `codex/c3-recall-policy`, from 10's branch. Code in `crates/xyn-recall`. Don't depend on `xyn-trace`. Define a small source descriptor here, and note that an adapter fills it from Trace.

Recall taps only streams the user picked. Microphones, private calls and unknown inputs are off by default, and a capture indicator is always visible. Build that policy:

- Classify sources: browser or system output, instrument or interface input, MIDI port, microphone, communication stream, unknown.
- Default deny for microphone, communication and unknown sources.
- Grants are tied to a stable source ID, can expire, and can be revoked. Revoking stops capture of that source at the next block boundary, and the gap is disclosed in 01's read ranges.
- An indicator state machine (off, capturing, paused, cleared) that 01's capture state can't get out of step with. Every capture start, pause, clear and grant change goes into a bounded audit log, and the log never holds audio.
- A denied start returns a structured permission error. Export (02) refuses ranges from a source whose grant was revoked before the range, unless the user re-grants.

Done when tests cover: each default-deny class, grant expiry mid-capture, revoke mid-capture with the disclosed gap, the indicator always matching capture state (proptest over random command sequences), audit log bounds, and export refusing revoked ranges.
