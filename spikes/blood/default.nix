{
  pkgs ? (builtins.getFlake (toString ../..)).inputs.nixpkgs.legacyPackages.x86_64-linux,
}:
pkgs.clangStdenv.mkDerivation {
  pname = "xyn-blood-watch";
  version = "0.1.0";
  src = pkgs.fetchurl {
    url = "https://github.com/anomalyco/blood/releases/download/v0.0.26/blood-0.0.26-linux-x86_64.tar.gz";
    sha256 = "48d8559540831112ae35d5699db990eec5176566eee8e3ac29505fd34e62c1e6";
  };
  sourceRoot = ".";
  nativeBuildInputs = [ pkgs.patchelf ];
  buildPhase = ''
    export HOME=$TMPDIR BLOOD_OFFLINE=1
    export BLOOD_CC=$NIX_CC/bin/clang
    patchelf --set-interpreter "$(cat $NIX_CC/nix-support/dynamic-linker)" blood
    mkdir client
    cd client
    cp ${./package.blood} package.blood
    cp -r ${./src} src
    ../blood build watch.main -o watch
  '';
  installPhase = ''
    install -Dm755 watch $out/bin/xyn-blood-watch
  '';
}
