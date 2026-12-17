{ haskellPackages, haskell }:
haskell.lib.justStaticExecutables (haskellPackages.callCabal2nix "xyn-score" ./. { })
