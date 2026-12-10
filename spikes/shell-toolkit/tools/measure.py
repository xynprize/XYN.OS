"""measure.py <mockup.png> <picture.png> [<difference.png>]: how far a prototype's picture of the strips is from the
mockup's. Both have to be the same size. Prints the mean difference of a colour value (of 255) and the share of the
pixels that differ by more than 8 and by more than 32 in any colour, and writes a picture of the differences
(four times as strong) if a third path is given."""
import sys

import numpy as np
from PIL import Image


def main():
    if len(sys.argv) not in (3, 4):
        sys.exit(__doc__)
    mockup, picture = (np.asarray(Image.open(path).convert("RGB")).astype(int) for path in sys.argv[1:3])
    if mockup.shape != picture.shape:
        sys.exit(f"the mockup is {mockup.shape[1]} x {mockup.shape[0]} and the picture {picture.shape[1]} x {picture.shape[0]}")
    off = np.abs(mockup - picture)
    worst = off.max(axis=2)
    print(f"{mockup.shape[1]} x {mockup.shape[0]}: mean difference {off.mean():.2f} of 255, "
          f"{(worst > 8).mean():.2%} of the pixels differ by more than 8, {(worst > 32).mean():.2%} by more than 32, "
          f"{(worst == 0).mean():.2%} are the same")
    if len(sys.argv) == 4:
        Image.fromarray(np.clip(off * 4, 0, 255).astype("uint8")).save(sys.argv[3])


main()
