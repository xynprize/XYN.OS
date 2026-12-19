# Open-source credits shipped in every image (CREDITS.md, licensing/README.md).
# Files land in /etc/xynos/credits/ so the About XynOS view and `cat` can read them offline.
{ config, lib, ... }:
let
  cfg = config.xyn.credits;

  # Compound expressions (`lib.licenses.AND`/`OR`/`WITH`) render as one SPDX expression string.
  licenseId =
    l:
    if builtins.isAttrs l && (l.licenseType or "simple") != "simple" then
      lib.licenses.toSPDX l
    else if builtins.isAttrs l then
      l.spdxId or l.shortName or l.fullName or "unknown"
    else
      toString l;

  # Name, version, licences and homepage of each package installed system-wide, taken from
  # nixpkgs `meta`. The full build closure (libraries, kernel modules, ...) comes from scripts/sbom.
  describe = p: {
    name = p.pname or (lib.getName p);
    version = p.version or (lib.getVersion p);
    licenses = map licenseId (lib.toList (p.meta.license or [ ]));
    homepage = p.meta.homepage or null;
  };

  systemPackages = lib.sort (a: b: a.name < b.name) (
    lib.unique (
      map describe (config.environment.systemPackages ++ [ config.boot.kernelPackages.kernel ])
    )
  );
in
{
  options.xyn.credits = {
    rustNotices = lib.mkOption {
      type = lib.types.nullOr lib.types.package;
      default = null;
      description = "Derivation holding THIRD-PARTY-RUST.md (the flake's `third-party-notices`).";
    };
  };

  config.environment.etc = {
    "xynos/credits/CREDITS.md".source = ../../CREDITS.md;
    "xynos/credits/LICENSE".source = ../../LICENSE;
    "xynos/credits/system-packages.json".text = builtins.toJSON systemPackages;
  }
  // lib.optionalAttrs (cfg.rustNotices != null) {
    "xynos/credits/THIRD-PARTY-RUST.md".source = "${cfg.rustNotices}/THIRD-PARTY-RUST.md";
  };
}
