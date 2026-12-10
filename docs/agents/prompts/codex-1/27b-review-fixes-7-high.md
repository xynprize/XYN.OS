Effort: high (block G2, prompt 27b)

# 27b: the rejected-render report must not clobber an unrelated file (#40), and piped recipes (#51)

Branch: fix on `codex/c1-render-export` (#40), one commit with its tests, then merge forward through `codex/c1-midi-sched`, `codex/c1-test-signals`, `codex/c1-benches` and `codex/c1-contracts`. Push each. Never rebase or force-push. Fetch all five first. Line numbers are at 88b93fe, 27's first fix.

Devin 4732493825, `crates/xyn-render/src/export/mod.rs`. `rejected_path` is the output path plus `.rejected.json` (lines 141-143). The collision check at line 145 compares it only with the plan and its sources. A clipping rejection then calls `persist(&rejected_path)` (line 207), which overwrites whatever is there, and a successful render calls `remove_file(&rejected_path)` (line 219), which deletes whatever is there. So an unrelated file that happens to have that name (say a plan called `mix.wav.rejected.json` that isn't this render's input) is lost when someone renders to `mix.wav`.

1. Publish the rejection report without overwriting a file that isn't the renderer's own: if `rejected_path` exists and isn't a rejection report written by `xyn-render`, fail with a path-conflict error and leave it alone. Replacing the renderer's own earlier rejection report is fine.
2. On success, remove `rejected_path` only if it is the renderer's own rejection report. Decide that under the directory lock from a marker you add to the report (for example a `"kind": "xyn-render.rejected"` field and the schema version), not from the file name. Bound the read (a few KiB) so a large unrelated file isn't loaded.
3. Document the marker in `crates/xyn-render/README.md` next to 27's rejected-report paragraph.

Tests (each fails before the fix):
- An unrelated file at `out.wav.rejected.json`, then a clipping render without `--allow-clip`: the render fails with a path conflict and the file is byte-identical.
- An unrelated file at that path, then a clean render: the render succeeds and the file is byte-identical.
- The renderer's own rejection report is still replaced by a second rejection and removed by a clean render.

## #51 (`codex/c1-test-signals`, after merging `codex/c1-midi-sched` into it)

4. Piped recipes broke (Devin 4732501485, low). 27's collision check calls `Path::canonicalize()` on the recipe before opening it (`crates/xyn-test-signals/src/main.rs:25` at 27aab5f). `cat r.json | xyn-signal /dev/stdin out.wav` resolves to an anonymous pipe with no canonical path, so it now fails with "No such file or directory". Open the input from the given path first and parse from that handle. Run the collision check only when canonicalize succeeds or the handle is a regular file.
   Test: a CLI test that pipes a recipe through stdin and generates the fixture.

Done when the tests pass, the five branches are pushed, and the notes file logs the commit. Then stop.
