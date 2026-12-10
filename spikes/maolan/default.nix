# D04 Maolan spike runner. Own Cargo.lock, so the spike never touches the main workspace lock.
# Build: nix build .#maolan-spike
{
  lib,
  rustPlatform,
  pkg-config,
  alsa-lib,
  libjack2,
}:
rustPlatform.buildRustPackage {
  pname = "xyn-maolan-spike";
  version = "0.0.0";
  # Path dependencies on xyn-model/xyn-protocol inherit fields from the root manifest.
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../../Cargo.toml
      ../../crates/xyn-model
      ../../crates/xyn-protocol
      (lib.fileset.difference ./. (lib.fileset.maybeMissing ./target))
    ];
  };
  cargoRoot = "spikes/maolan";
  buildAndTestSubdir = "spikes/maolan";
  cargoLock.lockFile = ./Cargo.lock;
  nativeBuildInputs = [ pkg-config ];
  buildInputs = [
    alsa-lib
    libjack2
  ];
  meta = {
    description = "XynOS D04 Maolan engine spike scenarios";
    mainProgram = "xyn-maolan-spike";
  };
}
