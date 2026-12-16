Effort: high (block G, prompts 17, 18, 19 and 20)

# 19: Validator runner (docs/06-plugin-lab.md "Validation", T17)

Branch: `codex/c3-validator`, from 18's branch. Code in `crates/xyn-plugin-lab`.

Release fixtures must pass pluginval and the VST3 SDK validator at an agreed strictness. Build the runner; it never downloads or bundles a validator.

- The host supplies the validator's absolute path and kind (pluginval or the VST3 validator). Run it through 16's sandbox and the supervisor's timeout, with the plugin bundle read-only.
- Arguments come from a typed options struct (strictness level, sample rates, block sizes, timeout), never a free-form string from a project or file. Because pluginval's flags change between versions, record the validator's reported version and refuse options it doesn't list in its help output, which the runner reads first.
- Parse the output into a report: overall pass or fail, each test with its result and message, warnings, crash or timeout, and exit status. Keep the raw output alongside, capped in size. Never turn an unparsed run into a pass.
- Attach the report to the build in 14's registry by build hash.

Done when a fake validator built in this workspace, with modes for pass, fail, crash, hang, unknown option and garbage output, gives the right report for each, including a version without a requested option refused before running, and the raw-output cap. No real validator is run.
