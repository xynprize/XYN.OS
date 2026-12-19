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
  cargo-about,
  fetchurl,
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

  # Upstream notices for crates published without their licence file, so cargo-about (offline)
  # can only print the generic licence text and would drop the copyright line.
  extraNotices = [
    {
      crates = "dasp_frame, dasp_sample (RustAudio)";
      file = fetchurl {
        url = "https://raw.githubusercontent.com/RustAudio/dasp/d0892971a3b72dee9b3ff0d16f94b0962605e858/LICENSE-MIT";
        hash = "sha256-sdbfQe06qWgG50xylETXwSHZDmZgpq7QHSmOA/3kdaA=";
      };
    }
  ];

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

  # Third-party notices for every crate compiled into XynOS (licensing/, CREDITS.md). Fails if a
  # crate's licence isn't accepted in licensing/about.toml, so new licences get reviewed first.
  notices = stdenv.mkDerivation {
    name = "xyn-rust-third-party-notices";
    src = checkedSrc;
    inherit cargoDeps;
    nativeBuildInputs = [
      rustPlatform.cargoSetupHook
      cargo
      cargo-about
    ];
    buildPhase = ''
      runHook preBuild
      cargo about generate --frozen \
        --config ${./licensing/about.toml} \
        --output-file THIRD-PARTY-RUST.md \
        ${./licensing/about.hbs}
      runHook postBuild
    '';
    installPhase = ''
      {
        echo "## Upstream copyright notices"
        echo
        echo "Crates published without their licence file. The text above is the generic licence;"
        echo "these are the upstream notices, from the pinned source."
      ${lib.concatMapStrings (n: ''
        printf '\n### %s\n\n```text\n' ${lib.escapeShellArg n.crates}
        cat ${n.file}
        printf '```\n'
      '') extraNotices}
      } >>THIRD-PARTY-RUST.md
      install -Dm644 THIRD-PARTY-RUST.md $out/THIRD-PARTY-RUST.md
    '';
  };

  fmt = cargoCheck "fmt" [ rustfmt ] "cargo fmt --all -- --check";

  clippy = cargoCheck "clippy" [
    clippy
  ] "cargo clippy --workspace --all-targets --locked --offline -- -D warnings";
}
