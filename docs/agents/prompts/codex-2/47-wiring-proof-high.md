Effort: high (block X2, prompt 47; replaces 42)

# 47: parity, contracts and a VM test for everything in 39 to 44

Branch: `codex/c2-wiring-proof`, from 44's branch (`codex/c2-live-strip`). Fetch and merge `origin/main` first, and `origin/claude/project-thread-0oavtk` if it has commits not in main.

0. **Devin yellow on #137 (`crates/xyn-script/src/lowering.rs` ~468):** the `track.` namespace check catches every method, so a script alias named `track` (`let track = channel2; track.route(channel8)`) now fails with "unsupported track action". Only dispatch `create`, `reorder` and `setInput` to `track_action`; add a regression calling an existing mixer method through `let track = channel2`.
1. Parity for anything 39 to 44 added that 43 didn't cover: CLI, XynScript, TUI, MCP (the `record.take` event in the TUI status line, `plugin.scan` resume or exhausted state, the startup warning in the CLI). `contracts/control-api.md` and the crate READMEs say, for each route, whether the live engine plays it or refuses it, with the refusal text.
2. Extend `tests/nixos/daos-smoke.nix` (you may edit this file in this prompt; nothing else under `tests/nixos/` or `modules/`):
   - a track with pan hard left: the right channel of the null sink is silent;
   - `audioClip.remove` while stopped, then play: silence where the clip was;
   - (pattern playback through the sampler is the pattern playback thread's VM test; don't add it here).
3. A short list in your notes file, "What the window can use now", naming every control the XynOS window shows (mixer strip, playlist, transport, undo) and the route that drives it, or the refusal it gets. Claude passes it to the design thread.
4. **Where samples go (low priority, do it after 1 to 3).** The shell's sample browser (PR #135) assumes `~/XYN.OS/Projects`, which is wrong when xynd runs with `--projects DIR`. Add a read-only route, for example `service.paths`, that returns xynd's resolved `projectsRoot` (absolute) and the folder a sample import should land in, so a client never guesses. If you think a write route fits better (`sample.import { name, bytes }` saving into the service's folder and returning its path), pick one, say why in the contract, and keep it to that one route. Parity in CLI, XynScript, TUI and MCP, and a test with xynd started with and without `--projects`.

VM tests run on GitHub with `workflow_dispatch` and `vm_test=true`; you can't trigger that from Codex. Push, write "VM test pending" in the done entry, and stop: Ethan tests next.
