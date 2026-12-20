{
  description = "XynOS: a NixOS-based digital audio operating system (music-only v1)";

  inputs = {
    # Pinned NixOS stable channel (ADR 016). Bump only in an isolated update PR.
    # The channel tarball is lockable (flake.lock records the immutable release URL + hash)
    # and is served from the NixOS CDN, so no GitHub API access is needed to update it.
    nixpkgs.url = "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz";

    # Realtime audio configuration (ADR 002). Imported, not forked.
    musnix = {
      url = "git+https://github.com/musnix/musnix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      musnix,
      ...
    }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      inherit (nixpkgs) lib;

      # Every XynOS host shares this module set; hosts only add hardware/boot specifics.
      sharedModules = [
        musnix.nixosModules.musnix
        self.nixosModules.default
        { xyn.credits.rustNotices = rust.notices; }
      ];

      mkHost =
        hostModule:
        lib.nixosSystem {
          inherit system;
          modules = sharedModules ++ [ hostModule ];
        };
      rust = pkgs.callPackage ./rust.nix { };
    in
    {
      nixosModules = {
        default = ./modules;
        base = ./modules/base;
        audio = ./modules/audio;
        desktop = ./modules/desktop;
        security = ./modules/security;
        look = ./modules/look;
      };

      nixosConfigurations = {
        # Generic x86_64 guest (VMware/VirtualBox/QEMU). `config.system.build.vm` gives a QEMU runner.
        xyn-vm = mkHost ./hosts/vm;
        # VirtualBox appliance: `config.system.build.virtualBoxOVA`.
        xyn-vbox = mkHost ./hosts/vbox;
        # Installer ISO: `config.system.build.isoImage`.
        xyn-iso = mkHost ./hosts/iso;
        # Native desktop profile. Placeholder hardware config; not for deployment yet (AGENTS rule 1).
        xyn-desktop = mkHost ./hosts/desktop;
      };

      packages.${system} = {
        fixtures = pkgs.callPackage ./tests/fixtures { };
        xyn-workspace = rust.workspace;
        xyn-score = pkgs.callPackage ./packages/xyn-score { };
        # Engine adapter and `xynd-maolan` (ADR 004). Own workspace and Cargo.lock; builds and tests
        # against the real engine on ALSA's null device.
        xyn-engine-maolan = pkgs.callPackage ./engine/maolan { };
        maolan-plugin-host = pkgs.callPackage ./engine/maolan-plugin-host { };
        xyn-sampler-clap = rust.sampler-clap;
        # The DAOS's own window, in Iced, on `xynd` (shell/). Own workspace and Cargo.lock.
        xyn-shell = pkgs.callPackage ./shell { };
        # Boot splash, login screen, Plasma look and colours, cut from the boot clip (design/os).
        xyn-look = pkgs.callPackage ./design/os { };
        # Rust third-party licence notices (licensing/README.md).
        third-party-notices = rust.notices;
        # D04 spike (not a check: it records verdicts instead of failing, and boots a VM).
        maolan-spike = pkgs.callPackage ./spikes/maolan { };
        maolan-spike-vm = import ./tests/nixos/maolan-spike.nix {
          inherit pkgs sharedModules;
          fixtures = self.packages.${system}.fixtures;
          spike = self.packages.${system}.maolan-spike;
        };
        maolan-midi-vm = import ./tests/nixos/maolan-midi.nix {
          inherit pkgs sharedModules;
          fixtures = self.packages.${system}.fixtures;
          spike = self.packages.${system}.maolan-spike;
        };
        default = self.nixosConfigurations.xyn-vm.config.system.build.toplevel;
      };

      checks.${system} = {
        lint =
          assert import ./tests/nixos/piano.nix { inherit lib; };
          pkgs.runCommand "xyn-lint"
            {
              nativeBuildInputs = [
                pkgs.nixfmt
                pkgs.statix
                pkgs.deadnix
                pkgs.shellcheck
              ];
            }
            ''
              cd ${self}
              nixfmt --check $(find . -name '*.nix' -not -path './.git/*')
              statix check .
              shellcheck scripts/*
              deadnix --fail .
              touch $out
            '';
        fixtures = self.packages.${system}.fixtures;
        xyn-score = self.packages.${system}.xyn-score;
        rust-fmt = rust.fmt;
        rust-clippy = rust.clippy;
        rust-test = rust.workspace;
        engine-maolan = self.packages.${system}.xyn-engine-maolan;
        engine-maolan-clippy = self.packages.${system}.xyn-engine-maolan.clippy;
        engine-maolan-fmt = self.packages.${system}.xyn-engine-maolan.fmt;
        maolan-plugin-host = self.packages.${system}.maolan-plugin-host;
        sampler-clap = self.packages.${system}.xyn-sampler-clap;
        shell = self.packages.${system}.xyn-shell;
        shell-clippy = self.packages.${system}.xyn-shell.clippy;
        shell-fmt = self.packages.${system}.xyn-shell.fmt;
        look = self.packages.${system}.xyn-look;
        rust-notices = rust.notices;
        # Boots a headless XynOS guest and checks the PipeWire/JACK audio path (D02). Needs KVM to be fast.
        audio-smoke = import ./tests/nixos/audio-smoke.nix {
          inherit pkgs sharedModules;
          fixtures = self.packages.${system}.fixtures;
        };
        # Boots a headless guest and drives the silent preview control service with `xyn`.
        control-preview = import ./tests/nixos/control-preview.nix {
          inherit pkgs sharedModules;
        };
        # First end-to-end proof (wiring plan C4): `xyn` -> the `xynd` user service -> Maolan ->
        # PipeWire, one tone recorded back, then quieter, muted, trimmed and after a restart.
        # Needs KVM to be fast.
        # The XynOS look on a booted guest: boot splash, login screen, Plasma in Xyn Dark and the shell window,
        # with screenshots of each in the result. Needs KVM.
        look-vm = import ./tests/nixos/look.nix {
          inherit pkgs sharedModules;
        };
        daos-smoke = import ./tests/nixos/daos-smoke.nix {
          inherit pkgs sharedModules;
          fixtures = self.packages.${system}.fixtures;
        };
      };

      devShells.${system}.default = pkgs.mkShell {
        name = "xyn-dev";
        packages = with pkgs; [
          # Nix tooling
          nixfmt
          statix
          deadnix
          nixd
          nix-tree
          # Source control and scripting
          git
          jq
          shellcheck
          # Audio inspection and fixture generation
          sox
          pipewire
          # Rust-first workspace (ADR 005, docs/13); toolchain pinned to rust-toolchain.toml
          rustc
          cargo
          rustfmt
          clippy
          rust-analyzer
          cargo-deny
          # Offline score compiler (ADR 019)
          haskellPackages.ghc
          cabal-install
          # Native audio libraries for bindings, plus C/C++ tools for upstream deps and RXLA plugins
          pkg-config
          alsa-lib
          libjack2
          pipewire.dev
          cmake
          ninja
          clang-tools
        ];
        shellHook = ''
          echo "xyn-dev shell: nixpkgs ${nixpkgs.shortRev or "dirty"}. Run scripts/check before pushing."
        '';
      };

      formatter.${system} = pkgs.nixfmt-tree;
    };
}
