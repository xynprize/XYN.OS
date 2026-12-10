# The XynOS shell (`xyn-shell`): the DAOS's own window, in Iced, on the control service `xynd`.
# Its own Cargo.lock, outside the main workspace, so Iced's dependency tree and its display libraries never reach
# the workspace that Codex Cloud builds without Nix.
#
# Build and run the tests (the mixer's core, the link to a control service, Iced's headless simulator):
#   nix build .#xyn-shell -L
# Lint: nix build .#checks.x86_64-linux.shell-clippy .#checks.x86_64-linux.shell-fmt
{
  lib,
  rustPlatform,
  makeWrapper,
  clippy,
  rustfmt,
  libxkbcommon,
  wayland,
  libx11,
  libxcursor,
  libxi,
  libxrandr,
  jetbrains-mono,
}:
let
  # winit opens these when the window opens, not at link time, so they are put on the program's search path.
  displayLibraries = [
    libxkbcommon
    wayland
    libx11
    libxcursor
    libxi
    libxrandr
  ];
  # The label cuts are built in; the mono cut is read from here (shell/core/src/paint.rs, `Face::bytes`).
  fonts = "${jetbrains-mono}/share/fonts/truetype";

  package = rustPlatform.buildRustPackage {
    pname = "xyn-shell";
    version = "0.0.0";
    # Path dependencies on xyn-control (and every crate it reaches, as in engine/maolan/default.nix), xyn-sampler
    # and xyn-media (the channel settings window decodes samples and runs the sampler for its pictures) inherit
    # fields from the root manifest, so it comes along; the core builds in the design's tokens and rendered sprites.
    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [
        ../Cargo.toml
        ../crates/xyn-control
        ../crates/xyn-media
        ../crates/xyn-meter
        ../crates/xyn-midi-file
        ../crates/xyn-midi-sched
        ../crates/xyn-model
        ../crates/xyn-plugin-lab
        ../crates/xyn-plugin-scan
        ../crates/xyn-protocol
        ../crates/xyn-recall
        ../crates/xyn-render
        ../crates/xyn-sampler
        ../crates/xyn-take
        ../crates/xyn-trace
        ../design/tokens/xyn.tokens.json
        ../design/assets/skin
        (lib.fileset.difference ./. (
          lib.fileset.unions [
            (lib.fileset.maybeMissing ./target)
            ./default.nix
          ]
        ))
      ];
    };
    cargoRoot = "shell";
    buildAndTestSubdir = "shell";
    cargoLock.lockFile = ./Cargo.lock;
    cargoBuildFlags = [
      "--package"
      "xyn-shell"
    ];
    cargoTestFlags = [ "--workspace" ];
    nativeBuildInputs = [ makeWrapper ];
    XYN_SHELL_FONTS = fonts;
    # rustc segfaulted (stack overflow, its own hint) compiling the `pxfm` dependency inside the VM's
    # in-place rebuild, though CI built it. A 64 MiB compiler stack, as that hint suggests, avoids it.
    RUST_MIN_STACK = "67108864";
    postFixup = ''
      patchelf --add-rpath ${lib.makeLibraryPath displayLibraries} $out/bin/xyn-shell
      wrapProgram $out/bin/xyn-shell --set-default XYN_SHELL_FONTS ${fonts}
    '';
    meta = {
      description = "XynOS shell: the DAOS window, in Iced, on the control service xynd";
      license = lib.licenses.agpl3Plus;
      mainProgram = "xyn-shell";
      platforms = lib.platforms.linux;
    };
  };

  lint =
    name: tools: command:
    package.overrideAttrs (old: {
      pname = "xyn-shell-${name}";
      nativeBuildInputs = old.nativeBuildInputs ++ tools;
      buildPhase = ''
        runHook preBuild
        (cd shell && ${command})
        runHook postBuild
      '';
      doCheck = false;
      installPhase = "touch $out";
      postFixup = "";
    });
in
package.overrideAttrs (old: {
  passthru = (old.passthru or { }) // {
    clippy = lint "clippy" [
      clippy
    ] "cargo clippy --workspace --all-targets --locked --offline -- -D warnings";
    fmt = lint "fmt" [ rustfmt ] "cargo fmt --all -- --check";
  };
})
