"""Cut the pictures the OS shows (boot splash, Plasma splash, login screen, wallpaper) out of the boot clip.

    python build_look.py CLIP OUT

CLIP is the finished boot clip (design/boot/xyn-boot-1080.mp4: 1920 x 1080, 24 fps, 427 frames, rendered on the
RTX 5070 and built by design/tools/build_boot.py). Its frames follow design/boot/sequence.json: print 72, rise 48,
the loop of 96 twice, the settle 49 (the rise backwards) and the resolve 66. Needs ffmpeg on the PATH and Pillow.

Writes into OUT:
  plymouth/p0.png .. p215.png   the print, the rise and one loop, 960 x 540 with 256 colours. Plymouth plays them
                                while the machine boots. They go into the first boot image, so they are kept small
                                (about 27 MB in all); Plymouth scales them to the screen.
  splash/s0.jpg .. s114.jpg     the settle and the resolve into the logo, 1920 x 1080. The Plasma splash plays them
                                while the desktop starts, and holds the last one.
  login.jpg                     the last frame (the logo), behind the login box.
  wallpaper.jpg                 the hand at rest (the loop's first frame), cut above the row of steps and scaled
                                back to 1920 x 1080.
"""
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
SPEC = json.loads((HERE.parent / "boot" / "sequence.json").read_text())
SIZE = (1920, 1080)
PLYMOUTH = (960, 540)
# Rows 976 to 1021 hold the row of steps; the wallpaper is cut above them, keeping 16:9.
WALLPAPER_CUT = (107, 0, 107 + 1707, 960)


def phases():
    """First frame of each phase in the clip, which plays the loop twice."""
    count, start, at = SPEC["phases"], {}, 0
    for name, length in (("print", count["print"]), ("rise", count["rise"]), ("loop", 2 * count["loop"]),
                         ("settle", count["rise"] + 1), ("resolve", count["resolve"])):
        start[name] = at
        at += length
    return start, at


def frames(clip, folder):
    """Every frame of the clip as a PNG, in RGB with the clip's BT.709 colours undone."""
    subprocess.run(["ffmpeg", "-loglevel", "error", "-nostdin", "-i", str(clip), "-vf",
                    "scale=in_color_matrix=bt709:in_range=tv:out_range=pc,format=rgb24", "-start_number", "0",
                    str(folder / "%d.png")], check=True)
    return sorted(folder.glob("*.png"), key=lambda path: int(path.stem))


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    clip, out = Path(sys.argv[1]), Path(sys.argv[2])
    start, total = phases()
    with tempfile.TemporaryDirectory() as temporary:
        paths = frames(clip, Path(temporary))
        if len(paths) != total:
            sys.exit(f"the clip has {len(paths)} frames; sequence.json gives {total}")
        first = Image.open(paths[0])
        if first.size != SIZE:
            sys.exit(f"the clip is {first.size[0]} x {first.size[1]}; expected {SIZE[0]} x {SIZE[1]}")

        boot = out / "plymouth"
        boot.mkdir(parents=True)
        played = start["loop"] + SPEC["phases"]["loop"]
        for index in range(played):
            picture = Image.open(paths[index]).convert("RGB").resize(PLYMOUTH, Image.Resampling.LANCZOS)
            picture = picture.quantize(256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.FLOYDSTEINBERG)
            picture.save(boot / f"p{index}.png", optimize=True)

        splash = out / "splash"
        splash.mkdir()
        for number, index in enumerate(range(start["settle"], total)):
            Image.open(paths[index]).convert("RGB").save(splash / f"s{number}.jpg", quality=90)

        Image.open(paths[-1]).convert("RGB").save(out / "login.jpg", quality=95)
        rest = Image.open(paths[start["loop"]]).convert("RGB").crop(WALLPAPER_CUT)
        rest.resize(SIZE, Image.Resampling.LANCZOS).save(out / "wallpaper.jpg", quality=95)

    counts = {"plymouth": played, "splash": total - start["settle"]}
    (out / "frames.json").write_text(json.dumps(counts) + "\n")
    print(f"plymouth {played} frames, splash {counts['splash']} frames, login and wallpaper written to {out}")


if __name__ == "__main__":
    if shutil.which("ffmpeg") is None:
        sys.exit("needs ffmpeg on the PATH")
    main()
