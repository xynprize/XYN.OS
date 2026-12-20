{
  mkDerivation,
  base,
  bytestring,
  containers,
  lib,
  megaparsec,
  mtl,
  optparse-applicative,
  QuickCheck,
  tasty,
  tasty-golden,
  tasty-hunit,
  tasty-quickcheck,
  temporary,
  text,
  zmidi-core,
}:
mkDerivation {
  pname = "xyn-score";
  version = "0.1.0.0";
  src = ./.;
  isLibrary = true;
  isExecutable = true;
  libraryHaskellDepends = [
    base
    bytestring
    containers
    megaparsec
    mtl
    text
    zmidi-core
  ];
  executableHaskellDepends = [
    base
    bytestring
    optparse-applicative
    text
  ];
  testHaskellDepends = [
    base
    bytestring
    containers
    megaparsec
    QuickCheck
    tasty
    tasty-golden
    tasty-hunit
    tasty-quickcheck
    temporary
    text
    zmidi-core
  ];
  description = "A tiny declarative music pattern language compiling to timed events and MIDI";
  license = lib.meta.getLicenseFromSpdxId "AGPL-3.0-or-later";
  mainProgram = "xyn-score";
}
