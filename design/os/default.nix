# The XynOS look, as files the OS reads: the Plymouth boot splash, the SDDM login screen, the Plasma look-and-feel
# package (colours, wallpaper, splash) and the Xyn Dark colour scheme. modules/look puts them to use.
#
# The pictures are cut from the finished boot clip (design/boot/xyn-boot-1080.mp4, rendered on the RTX 5070) by
# build_look.py at build time, so the repository holds the clip once instead of hundreds of frames.
#   nix build .#xyn-look -L
{
  lib,
  stdenvNoCC,
  ffmpeg-headless,
  python3,
}:
stdenvNoCC.mkDerivation {
  pname = "xyn-look";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../boot/sequence.json
      ../boot/xyn-boot-1080.mp4
      ../kde/XynDark.colors
      ../../shell/assets/fonts
      (lib.fileset.difference ./. ./default.nix)
    ];
  };

  nativeBuildInputs = [
    ffmpeg-headless
    (python3.withPackages (python: [ python.pillow ]))
  ];

  buildPhase = ''
    runHook preBuild
    python3 design/os/build_look.py design/boot/xyn-boot-1080.mp4 pictures
    runHook postBuild
  '';

  installPhase = ''
    runHook preInstall
    plymouth=$(python3 -c 'import json; print(json.load(open("pictures/frames.json"))["plymouth"])')
    splash=$(python3 -c 'import json; print(json.load(open("pictures/frames.json"))["splash"])')
    loop=$(python3 -c 'import json; s = json.load(open("design/boot/sequence.json"))["phases"]; print(s["print"] + s["rise"])')

    theme=$out/share/plymouth/themes/xyn
    mkdir -p $theme
    cp pictures/plymouth/*.png $theme/
    substitute design/os/plymouth/xyn.plymouth $theme/xyn.plymouth --subst-var-by theme $theme
    substitute design/os/plymouth/xyn.script $theme/xyn.script \
      --subst-var-by loop $loop --subst-var-by last $((plymouth - 1))

    login=$out/share/sddm/themes/xyn
    mkdir -p $login/fonts
    cp design/os/sddm/{Main.qml,metadata.desktop,theme.conf} pictures/login.jpg $login/
    cp shell/assets/fonts/*.ttf shell/assets/fonts/OFL.txt $login/fonts/

    look=$out/share/plasma/look-and-feel/org.xynos.desktop
    mkdir -p $look/contents/splash/images
    cp design/os/look-and-feel/metadata.json $look/
    cp design/os/look-and-feel/contents/defaults $look/contents/
    substitute design/os/look-and-feel/contents/splash/Splash.qml $look/contents/splash/Splash.qml \
      --subst-var-by last $((splash - 1))
    cp pictures/splash/*.jpg $look/contents/splash/images/

    wallpaper=$out/share/wallpapers/XynOS
    mkdir -p $wallpaper/contents/images
    cp design/os/wallpaper/metadata.json $wallpaper/
    cp pictures/wallpaper.jpg $wallpaper/contents/images/1920x1080.jpg
    python3 -c 'from PIL import Image; Image.open("pictures/wallpaper.jpg").resize((400, 225)).save("'$wallpaper'/contents/screenshot.jpg", quality=90)'

    mkdir -p $out/share/color-schemes
    cp design/kde/XynDark.colors $out/share/color-schemes/
    runHook postInstall
  '';

  meta = {
    description = "The XynOS look: boot splash, login screen, Plasma look-and-feel, wallpaper and colours";
    # The code is AGPL (ADR 018); whether the pictures carry it or are reserved as the mark is undecided
    # (design/brand/README.md).
    license = lib.licenses.agpl3Plus;
    platforms = lib.platforms.linux;
  };
}
