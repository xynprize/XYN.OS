# `maolan-plugin-host`, the separate process in which Maolan runs every plug-in (ADR 004). The
# engine starts one per plug-in instance, and runs it with `--scan` to find a CLAP by its ID. A
# plug-in that crashes takes down its host, not the engine. The version is the one maolan-engine
# 0.4.29 speaks to: both use maolan-plugin-protocol 0.0.21.
#
# The engine finds the binary through MAOLAN_PLUGIN_HOST, then beside its own executable, then on
# PATH; `xyn.apps.engineService` sets the first. CLAPs are looked up in ~/.clap,
# ~/.local/lib/clap, /usr/lib/clap and CLAP_PATH.
#
#   nix build .#maolan-plugin-host
{
  lib,
  rustPlatform,
  fetchCrate,
  pkg-config,
  libX11,
}:
rustPlatform.buildRustPackage rec {
  pname = "maolan-plugin-host";
  version = "0.1.3";
  src = fetchCrate {
    inherit pname version;
    hash = "sha256-Rln8sY1sEFjo4WAcBnlptG2zdsMmapQyIclCBIa71IU=";
  };
  cargoHash = "sha256-9CjZggWdktxxr8MWIPFvWgL2jBR+DCQP/dtb+k7tHlI=";
  nativeBuildInputs = [ pkg-config ];
  # Plug-in editors open X11 windows.
  buildInputs = [ libX11 ];
  meta = {
    description = "Out-of-process plug-in host for the Maolan audio engine";
    homepage = "https://github.com/maolan/plugin-host";
    license = lib.licenses.bsd2;
    mainProgram = "maolan-plugin-host";
    platforms = lib.platforms.linux;
  };
}
