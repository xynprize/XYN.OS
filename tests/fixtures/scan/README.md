# Synthetic scanner fixtures

The fake Rust scanner built only by the Cargo integration tests accepts a text
fixture containing one mode: success, hang, crash, bad-exit, garbage,
flood-stdout, or flood-stderr. These synthetic inputs are CC0-1.0. They contain
no plugins or proprietary binaries.

Queue tests generate a CC0-1.0 fixture tree with nested VST3 directories,
empty or short-text .so and .clap files, a tiny JSON module manifest, and
links pointing outside the fixture root. No fixture contains executable code.
