Effort: xhigh (block N, prompts 31 and 32)

# 31: `xyn-daemon` and `xynd`

Branch: `codex/c2-daemon`, cut from `origin/main`.

XynOS needs one per-user service that owns the project (docs/02 "Processes, data and ownership", docs/07). Draft PR #86 added `crates/xyn-preview` (`xyn-control-preview`): the real `Session` and `RootedProjectStore` with a no-audio engine, on `$XDG_RUNTIME_DIR/xyn/control.sock`, projects in `~/XynOS/Projects`. Read it if it is on `main`; it is the stand-in you replace.

New crate `xyn-daemon` (library) plus a `xynd` binary:

- `pub fn run<E: EngineControl + Send + 'static>(engine: E, config: DaemonConfig) -> Result<(), DaemonError>`. The Maolan adapter (Claude, outside this workspace) will call this from its own binary, so nothing in the API may name an engine type.
- `DaemonConfig`: runtime directory (default `$XDG_RUNTIME_DIR/xyn`), projects root (default `~/XynOS/Projects`), journal directory, capability profile for the socket. No other knobs yet.
- One control thread owns the `Session`. Each accepted client gets a reader thread that frames requests and sends them to the control thread over a bounded channel, with the reply returned on a per-request oneshot. A full channel answers `BUSY` instead of blocking the reader forever.
- Event subscriptions (`events.subscribe`) keep working for many clients at once; a slow subscriber is dropped with the existing overflow semantics, never stalls the control thread.
- `xynd` binary: the same no-audio engine as `xyn-preview` (copy it into `xyn-daemon` as `NullEngine`: refuses recording and plug-ins with `UNSUPPORTED`, acknowledges transport). Same socket path and projects directory as `xyn-preview`, so the systemd unit can switch binaries without clients noticing.

Don't edit `modules/`, `hosts/` or `crates/xyn-preview`; Claude switches the unit and removes the preview crate.

Done when: tests start `run` on a temp runtime dir with a mock engine and show (1) two clients editing while a third holds a subscription, (2) a reader stuck mid-frame doesn't delay another client's reply beyond the existing IO timeout, (3) `BUSY` under a flooded channel, (4) the `xyn` CLI and `xyn-tui` socket tests pass against `xynd`. State the Big-O of the dispatch path. `contracts/control-api.md` gets a "Daemon" section.
