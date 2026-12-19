# xyn-plugin-scan

Discovers installed Linux plug-ins and runs a scanner through the sandbox
launcher. All filesystem and child-process work belongs on the control
plane.

`xyn-plugin-scan --scanner ABSOLUTE [--launcher ABSOLUTE] [--library ABSOLUTE]...`
publishes `$XDG_DATA_HOME/xyn/plugins.json`, falling back to
`$HOME/.local/share/xyn/plugins.json`. It exits 0 on a complete scan,
1 after publishing a partial registry, or 2 when the operation is
refused. Discovery reports individual artifacts it omitted. A traversal
failure or exhausted traversal budget refuses the whole scan.

The engine adapter builds a `load::LoadRegistry` with the registry,
resolved search paths and current quarantine state. Call `load::load_plan`
before loading a CLAP and `load::validate_state` before restoring its
state. Pass current installation discovery for profile aliases that resolve
to Nix store paths outside the configured roots. The plan supplies
the verified canonical module path, CLAP class ID and scanner-declared
ports.

Run `cargo test --locked -p xyn-plugin-scan` for filesystem and fake-scanner
coverage. The contract specifies the launcher protocol, registry, state
framing and remaining VM checks. [Scanner contract](../../contracts/plugin-scan.md)
