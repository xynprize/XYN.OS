# X2 · Watching transport and engine changes

**Keep Rust for the shell, daemon and real-time callback.** Blood can build
a small standalone observer with standard Unix sockets and no custom C.
Both implementations sleep in a blocking read. Neither renders anything.
A client comparison cannot attribute VmmemWSL memory to the guest or
predict window redraw cost.

## Trial

Run either binary from the trusted daemon runtime directory containing
`control.sock`. It writes the subscribe acknowledgement and subsequent
transport and engine frames as raw JSON lines. There is no polling, state
reconstruction, reconnect or project write. Use Ctrl-C to exit. Both fail
on EOF, empty frames and frames over 8 KiB (a deliberate diagnostic limit
below the protocol's 1 MiB maximum). Neither is a general protocol client.

## Packaging

From this directory with flakes enabled, run
`nix-build --max-jobs 2 --no-out-link`. The standalone derivation uses
the repository's locked nixpkgs and the SHA-256 pinned
[Linux x86-64 compiler and std store](https://github.com/anomalyco/blood/releases/tag/v0.0.26).
It patches the compiler's ELF interpreter, uses the Clang stdenv for CRT
objects, and keeps the cache outside the package. The application builds
from source offline in the Nix sandbox. This tests a binary bootstrap,
not a source bootstrap of the compiler or packaging of the UI stack.
Nothing is added to the flake outputs or guest.

## Wayland

Blood 0.0.26's [Linux host](https://github.com/anomalyco/blood/blob/v0.0.26/pkg/ui/linux/AGENTS.md)
supports xdg-shell, optional layer-shell on Sway, and X11 fallback.
The [release requirements](https://github.com/anomalyco/blood/blob/v0.0.26/README.md)
include Clang 19+ for UI, Wayland, XCB, xkbcommon, FreeType, HarfBuzz,
Fontconfig, wgpu-native v29 and a Vulkan driver. Package headers and
libraries through Nix and expose a working Vulkan ICD at runtime.

The registered XynOS VM was powered off with VMSVGA and 3D disabled
(VBoxManage showvminfo). Wayland is compatible in principle. Hardware
Vulkan is unavailable through this setup. Mesa lavapipe can render on the
CPU, so changing languages would not by itself offload drawing. No guest
window or Vulkan device was verified. Before considering a shell port,
run upstream's Wayland role test with DISPLAY unset, verify the selected
adapter and compare the same meters, text and idle frames on that guest.

## DECISION NEEDED

Ethan owns any exception to the Rust-first rule. Keep Blood experimental
for optional, out-of-process diagnostics. Its pre-alpha tooling and extra
packaging work need a measurable benefit in a real workload before adoption.

## Measurements

PC, WSL Ubuntu x86-64, release xynd (NullEngine), main fea2c30.
One paired run using the Nix-built observer and standalone Rust baseline.

| Metric | Blood 0.0.26 | Rust 1.99.1 |
| --- | ---: | ---: |
| Stripped ELF bytes | 186,680 | 381,816 |
| Settled PSS / RSS, KiB | 716 / 1,548 | 1,032 / 2,064 |
| Median launch through applied response | 20.014 ms | 19.995 ms |
| Idle CPU, one logical core over 15 s | 0.0% | 0.0% |
| Median fresh build, warm filesystem | 1.423 s | 0.193 s |
| Client lines including blanks | 32 + 6 manifest | 22 |

Startup includes Python launch, connection and parsing the acknowledgement.
The daemon accept loop sleeps 20 ms between passes, consistent with both
medians. Each client got two warmups and 30 timed launches in alternating
order. PSS/RSS come from smaps_rollup. Neither process accrued schedstat
runtime over the idle interval. Both then printed the same seek to tick 960.
The 316 KiB PSS saving is small relative to a desktop. Even the full binary
difference depends on linking and Rust's default panic handling.

Build wall times exclude fetching, stripping and Nix setup. With installed
standard libraries and Clang 21, three fresh builds took 1.403/1.513/1.423 s
and 0.201/0.187/0.193 s respectively. A prior I/O-contended run took
49.273/1.278 s. These are local observations, not native performance targets.

From the repository root with the pinned Rust toolchain, Clang, Python 3
and Nix available, run the following. The harness starts its own daemon
with temporary runtime and project directories. Only the harness issues a
seek. It also checks malformed frame handling with a private socket fixture.

```sh
cargo build --locked --release -j2 -p xyn-daemon --bin xynd
daemon=$(realpath "${CARGO_TARGET_DIR:-target}/release/xynd")
cd spikes/blood
out=$(mktemp -d)
blood_out=$(nix-build --max-jobs 2 --no-out-link)
rustc --edition 2024 -O -C linker=clang watch.rs -o "$out/rwatch"
strip --strip-all "$out/rwatch"
python3 compare.py "$daemon" "$blood_out/bin/xyn-blood-watch" "$out/rwatch"

# For compile timings with the pinned Blood release unpacked on PATH
time BLOOD_OFFLINE=1 BLOOD_CC=$(command -v clang) BLOOD_CACHE_DIR=$(mktemp -d) blood build watch.main -o "$out/bwatch"
time rustc --edition 2024 -O -C linker=clang watch.rs -o "$out/rwatch"
```
