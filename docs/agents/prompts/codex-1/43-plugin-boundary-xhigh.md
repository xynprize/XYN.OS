Effort: xhigh (block Q, prompts 43 and 44)

# 43: Xyn instruments as plug-ins the engine can host

Branch: `codex/c1-plugin-boundary`, cut from `origin/main`.

The engine will be Maolan 0.4.29 with patches (ADR 004, Claude). Maolan hosts plug-ins, not Xyn code, so the sampler (`xyn-sampler`) and the click must be plug-ins to sound in it. Read the source of `maolan-plugin-host` 0.1.3 from crates.io (BSD-2-Clause) to find which formats it loads on Linux (VST3 is known; check CLAP and LV2). Prefer CLAP if it loads; otherwise LV2. Write down what you found and why in your notes file before writing code.

Ethan approved one exception to `forbid(unsafe_code)` on 30 Nov 2026 for this: a new crate `xyn-plugin-wrap` that opts out of the workspace lint and allows `unsafe` only in one `ffi` module. Every `unsafe` block gets a `// SAFETY:` comment; everything outside `ffi` stays safe Rust. No other crate changes its lints.

- Use a maintained binding crate with a permissive licence (for CLAP, `clap-sys` or `clack`), checked at the locked version.
- Plug-in 1, Xyn Sampler: wraps `xyn-sampler`, state is the zone map plus asset references as plug-in state, notes from host MIDI events on exact frames.
- The audio callback must not allocate, lock or make syscalls (reuse the allocation-counting tests).
- Test with an in-process host from the binding crate (no download of third-party hosts or validators).

Done when: the in-process host loads the built plug-in, plays a generated note through it and the output matches `xyn-render`'s sampler render within a stated tolerance; state saves and reloads; the allocation test passes; the unsafe surface is listed in the notes file with line counts.
