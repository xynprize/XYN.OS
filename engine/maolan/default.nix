# XynOS engine adapter for maolan-engine 0.4.29 (ADR 004) and the `xynd-maolan` service.
# Its own Cargo.lock, outside the main workspace, so Maolan's dependency tree and its ALSA/JACK
# build inputs never reach the workspace that Codex Cloud builds without Nix.
#
# Build and run the tests (unit tests, and the real engine on ALSA's null device):
#   nix build .#xyn-engine-maolan -L
# Lint: nix build .#checks.x86_64-linux.engine-maolan-clippy .#checks.x86_64-linux.engine-maolan-fmt
{
  lib,
  rustPlatform,
  pkg-config,
  alsa-lib,
  libjack2,
  clippy,
  rustfmt,
}:
let
  package = rustPlatform.buildRustPackage {
    pname = "xyn-engine-maolan";
    version = "0.0.0";
    # Path dependencies on xyn-control, xyn-daemon, xyn-protocol and xyn-model inherit fields from
    # the root manifest, so it comes along.
    src = lib.fileset.toSource {
      root = ../..;
      fileset = lib.fileset.unions [
        ../../Cargo.toml
        ../../crates/xyn-control
        ../../crates/xyn-daemon
        ../../crates/xyn-protocol
        ../../crates/xyn-model
        (lib.fileset.difference ./. (
          lib.fileset.unions [
            (lib.fileset.maybeMissing ./target)
            ./default.nix
          ]
        ))
      ];
    };
    cargoRoot = "engine/maolan";
    buildAndTestSubdir = "engine/maolan";
    cargoLock.lockFile = ./Cargo.lock;
    nativeBuildInputs = [ pkg-config ];
    buildInputs = [
      alsa-lib
      libjack2
    ];
    meta = {
      description = "XynOS control service driving the Maolan audio engine";
      license = lib.licenses.agpl3Plus;
      mainProgram = "xynd-maolan";
    };
  };

  lint =
    name: tools: command:
    package.overrideAttrs (old: {
      pname = "xyn-engine-maolan-${name}";
      nativeBuildInputs = old.nativeBuildInputs ++ tools;
      buildPhase = ''
        runHook preBuild
        (cd engine/maolan && ${command})
        runHook postBuild
      '';
      doCheck = false;
      installPhase = "touch $out";
    });
in
package.overrideAttrs (old: {
  passthru = (old.passthru or { }) // {
    clippy = lint "clippy" [
      clippy
    ] "cargo clippy --all-targets --locked --offline -- -D warnings";
    fmt = lint "fmt" [ rustfmt ] "cargo fmt -- --check";
  };
})
