# Keep the small firmware, boot menu and system icons independent of the video.
{
  runCommand,
  librsvg,
  imagemagick,
}:
runCommand "xyn-boot-art"
  {
    nativeBuildInputs = [
      librsvg
      imagemagick
    ];
  }
  ''
    mkdir -p "$out/grub" "$out/share/icons/hicolor/scalable/apps"
    cp ${../brand/xyn-icon.svg} "$out/share/icons/hicolor/scalable/apps/xynos.svg"
    rsvg-convert -w 48 ${../brand/xyn-icon.svg} > "$out/logo.png"
    rsvg-convert -w 232 ${../brand/xyn-os-on-dark.svg} > wordmark.png
    magick wordmark.png -background '#11171d' -alpha remove PNG24:"$out/grub/wordmark.png"
    cp ${./theme.txt} "$out/grub/theme.txt"
    magick -size 800x600 xc:'#11171d' wordmark.png -gravity south -geometry +0+96 -composite PNG24:"$out/live.png"
    magick -size 640x480 xc:'#11171d' wordmark.png -gravity center -composite -colors 256 -type Palette -compress none BMP3:"$out/xynos.bmp"
  ''
