# xyn-trace

Models PipeWire graphs with stable node and port keys. `live::Monitor`
reads `pw-dump --monitor` on the control plane. `live::Replay` reproduces
the sequence of complete batches from arbitrary byte chunks.

Use `xyn-trace --once` for the initial graph and `xyn-trace --follow` for
JSON lines as batches arrive. Follow mode reaps its monitor when the
stdout reader disconnects. Graph lines contain ambiguous member
observations and their link endpoint indices. Use `xyn-trace-dump` for
diagnostics with sanitized node and port aliases.

`input::input_sources` derives mono and stereo recording inputs with
stable IDs and Recall consent requirements. It uses the current graph
and leaves capture authorization to Recall.

Run `cargo test --locked -p xyn-trace` for graph, fake-monitor and VM
recording coverage. [Trace contract](../../contracts/trace.md) · [Recording provenance](../../tests/fixtures/pipewire/README.md)
