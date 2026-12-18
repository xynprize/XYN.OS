{ haskellPackages, haskell }:
# Keep flake evaluation build-free for 'nix flake check --no-build'.
# After Cabal dependency changes, run 'cabal2nix . > package.nix' here and format with nixfmt.
haskell.lib.justStaticExecutables (haskellPackages.callPackage ./package.nix { })
