Effort: medium (block E, prompts 05, 06, 13 and 07)

# 06: Persist scanner quarantine and known-good lists

Branch: `codex/c3-scan-quarantine`, from 05's branch.

Save and load 04's quarantine and known-good lists, plus 12's attempt counts and backoff state, as versioned JSON under a caller-given state directory, with atomic write (temp file, fsync, rename). Key entries by plugin path plus content hash, so a rebuilt plugin is scanned again. A corrupt or newer-version file loads as empty with a warning, and the bad file is kept beside it as `.corrupt` rather than overwritten.

Done when: tests cover a round trip, a rebuilt plugin leaving quarantine, a corrupt file, a newer schema version, and a crash before rename leaving the old file intact.
