Effort: high (block U, prompts 26 to 28)

# 28: live Recall tap

Branch: `codex/c3-live-recall`, from 27's branch.

Recall's ring has no live input. Add an opt-in capture source: a supervised `pw-record` child writing raw f32 to a pipe, read into the existing ring off any real-time path. Consent checks, revoke and expiry behave exactly as they do now; revoke kills the child before anything else.

Done when: a fake `pw-record` producing generated audio fills the ring with sample-exact content; revoke stops capture within a stated bound; a child crash marks a discontinuity instead of silently stitching.
