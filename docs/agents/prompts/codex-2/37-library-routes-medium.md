Effort: medium (block P, prompts 37 and 38)

# 37: routes for Recall, Trace, Patch, the scanner and Plugin Lab

Branch: `codex/c2-library-routes`, from 36's branch.

Expose Codex 3's libraries through the Control API using their contracts (`contracts/recall.md`, `trace.md`, `plugin-scan.md`, `plugin-lab.md`); don't edit their crates. Read-only routes first: `recall.status`, `recall.timeline`, `trace.graph`, `patch.destinations`, `plugin.list`. Then `recall.export`, `recall.send_to_sampler` (returns what `asset.register` needs) and `plugin.scan` (queues a scan through their supervisor). Each new route gets an agent capability scope.

Load the plugin registry file Codex 3's prompt 29 writes (if it exists yet; otherwise define the path and an empty registry) and answer `has_plugin_descriptor` from it at restore.

Done when: each route is tested against fixtures, scopes refuse an agent without the capability, and a project naming a missing plug-in restores with its placeholder.
