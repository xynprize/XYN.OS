Effort: xhigh (block A, prompt 01)

# 01: XynRecall capture ring (T11 core, T26 style)

Branch: `codex/c3-recall-ring` (already exists, from main). New crate `crates/xyn-recall`.

Build the bounded in-RAM capture core from docs/05-audio.md, XynRecall:

- A capture source has a sample rate, channel count (1 or 2), f32 samples and a configured length (default 5 min). A budget check computes the real allocation (`rate × channels × 4 bytes × seconds` plus stated overhead) and rejects anything over a configurable cap (default 512 MiB across all sources) with a structured error. Never shorten silently. A test checks the doc's figures: stereo 48 kHz is 384,000 B/s, 5 min is 115.2 MB per stream, 4 streams are 460.8 MB.
- The real-time side is a producer handle that pushes fixed-size blocks through a preallocated bounded SPSC queue (reuse `rtrb`, already used in the workspace). It never allocates, frees, locks or blocks. When the queue is full it drops the block and counts it.
- A worker side drains the queue into one preallocated ring per source. Each block carries a monotonic sequence number and a sample-clock timestamp. Reads are by sequence or time range and are wrap-aware: data overwritten by newer audio is reported as a gap, never returned as stale or mixed samples.
- Gaps, dropped blocks (queue full), overwrites and a disconnect marker are reported with exact sample counts.
- Pause stops accepting blocks. Clear zeroes the ring and resets sequence state without reallocating. Dropping a source frees its memory off the real-time side.

Done when: tests cover wrap, a read across the wrap point, a read of fully overwritten data, queue overflow counts, pause, clear, disconnect and every budget rejection. An allocation-counting test (as in Codex 1's chain 09, `allocation-counter`) shows zero allocations and frees on the producer's push path, including when the queue is full. A deliberately injected allocation makes that test fail, then is removed. Document the Big-O of push, drain and range read.
