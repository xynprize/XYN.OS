# Rust workspace build and checks (docs/08 "Rust workspace and CI", T23).
# Offline and reproducible: dependencies come from Cargo.lock hashes, never the network at build time.
{
  lib,
  rustPlatform,
  rustc,
  cargo,
  clippy,
  rustfmt,
  stdenv,
}:
let
  # Only Rust inputs, so Nix-only or doc changes don't rebuild the workspace.
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./rust-toolchain.toml
      ./crates
    ];
  };

  pinned = (lib.importTOML ./rust-toolchain.toml).toolchain.channel;

  # Fails evaluation if rust-toolchain.toml and the pinned nixpkgs disagree.
  checkedSrc =
    assert lib.assertMsg (pinned == rustc.version)
      "rust-toolchain.toml pins ${pinned} but nixpkgs provides rustc ${rustc.version}; update one to match";
    src;

  cargoDeps = rustPlatform.importCargoLock { lockFile = ./Cargo.lock; };

  cargoCheck =
    name: nativeBuildInputs: command:
    stdenv.mkDerivation {
      name = "xyn-rust-${name}";
      src = checkedSrc;
      inherit cargoDeps;
      nativeBuildInputs = [
        rustPlatform.cargoSetupHook
        cargo
        rustc
      ]
      ++ nativeBuildInputs;
      buildPhase = ''
        runHook preBuild
        ${command}
        runHook postBuild
      '';
      installPhase = "touch $out";
    };
in
{
  # Builds every crate and runs `cargo test --workspace --locked` in the check phase.
  workspace = rustPlatform.buildRustPackage {
    pname = "xyn-workspace";
    version = "0.0.0";
    src = checkedSrc;
    cargoLock.lockFile = ./Cargo.lock;
    cargoBuildFlags = [ "--workspace" ];
    cargoTestFlags = [ "--workspace" ];
    meta.description = "XynOS Rust workspace";
    meta.license = lib.licenses.agpl3Plus;
  };

  # Codex 1's Xyn Sampler as a CLAP module (crates/xyn-plugin-wrap), installed where CLAP hosts
  # look: lib/clap/XynSampler.clap, ID `org.xynos.sampler`. Its own tests run in the check phase,
  # among them the comparison with xyn-render to 1e-6 per sample.
  sampler-clap = rustPlatform.buildRustPackage {
    pname = "xyn-sampler-clap";
    version = "0.0.0";
    src = checkedSrc;
    cargoLock.lockFile = ./Cargo.lock;
    cargoBuildFlags = [
      "-p"
      "xyn-plugin-wrap"
    ];
    cargoTestFlags = [
      "-p"
      "xyn-plugin-wrap"
    ];
    postInstall = ''
      install -Dm755 $out/lib/libxyn_plugin_wrap.so $out/lib/clap/XynSampler.clap
      rm -f $out/lib/libxyn_plugin_wrap.*
    '';
    meta.description = "Xyn Sampler, the XynOS sampler instrument as a CLAP plug-in";
    meta.license = lib.licenses.agpl3Plus;
  };

  fmt = cargoCheck "fmt" [ rustfmt ] "cargo fmt --all -- --check";

  clippy = cargoCheck "clippy" [
    clippy
  ] "cargo clippy --workspace --all-targets --locked --offline -- -D warnings";
}
