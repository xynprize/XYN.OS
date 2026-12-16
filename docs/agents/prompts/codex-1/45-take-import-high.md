Effort: high (block R, prompts 45 and 46)

# 45: take import and salvage

Branch: `codex/c1-take-import`, from 44's branch.

Maolan writes its own recorded takes. XynOS needs them as Xyn assets and clips. In `xyn-take` (or `xyn-media`), add a library the daemon and adapter call; don't add Control API routes:

- `import_take(path, expected) -> Result<TakeImport, Error>`: verify format, length, sample rate and channels against what was armed; build the waveform cache (reuse 30's peaks); return exactly the `asset.register` and `clip.place` arguments for one transaction (follow Codex 3's "send to sampler" shape).
- `salvage(dir) -> Vec<Salvaged>`: at daemon start, find takes cut short by a crash (header lengths wrong or missing), repair what is safe, and report the rest as unrecoverable without deleting anything.
- Record F1 from `spikes/maolan/SPIKE.md` (captures placed half a period early in the VM) as a configurable offset field, default 0; Claude will measure the real value.

Done when: fixture takes (generated, including truncated and wrong-header ones) import or fail with typed errors, salvage never deletes or overwrites the original, and the returned transaction applies cleanly to a mock session.
