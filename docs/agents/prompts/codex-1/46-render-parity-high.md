Effort: high (block R, prompts 45 and 46)

# 46: render parity

Branch: `codex/c1-render-parity`, from 45's branch.

The same project must sound the same from `xyn-render` and from the engine's offline bounce. Add a comparison library and a `xyn-render compare` subcommand:

- Align two files (sample-accurate offset search within a bounded window), then report null depth, peak difference, RMS difference and the first frame over tolerance.
- Tolerance profiles named in the contract: `bit-exact`, `float` (default), `resampled`.
- JSON report suitable for CI.

Claude runs it in the VM against Maolan bounces; you test it with generated files that differ by known gain, offset, polarity and one-sample glitches.

Done when: every injected difference is detected and located, identical files report bit-exact, and the report schema is in the contract.
