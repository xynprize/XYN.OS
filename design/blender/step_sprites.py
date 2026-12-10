"""Render the step buttons of the channel rack as one sprite sheet.

    blender --background --python design/blender/step_sprites.py -- --scale 3 --out design/assets/skin

Six cells, left to right: offA, onA, softA, offB, onB, softB (A and B are the alternating
groups of four). Each button is a rounded cap in a dark socket, with a slot near the top that lights with it.
Size and colours come from the tokens. Each cell has PAD logical pixels of transparent margin
for the shadow. Writes steps@<scale>x.png and steps@<scale>x.json into --out.
"""
import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import xyn_common as xyn  # noqa: E402

PAD = 3
# The lights add to a face seen from above; these bring the middle of each cap back to its token.
DARK_GAIN = 0.80
LIT_GAIN = 0.93
STATES = ["offA", "onA", "softA", "offB", "onB", "softB"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scale", type=int, default=3, help="pixel density multiplier")
    args = xyn.script_args(parser)
    if args.scale < 1:
        parser.error("--scale must be at least 1")

    w, h, radius = xyn.px("size.step.width"), xyn.px("size.step.height"), xyn.px("radius.step")
    cell_w, cell_h = w + 2 * PAD, h + 2 * PAD
    scene, centre = xyn.sprite_sheet(args, cell_w, cell_h, len(STATES), args.scale)

    socket_mat = xyn.black("socket")
    slot_off = xyn.material("slot", xyn.colour("color.step.slot"), roughness=0.3, specular=0.2)
    slot_lit = xyn.material("slotLit", xyn.colour("color.step.slotLit"), emission=1.2)
    for i, state in enumerate(STATES):
        lit = not state.startswith("off")
        # A black ring exactly one logical pixel wide stays a crisp outline when the sprite is drawn at 1x.
        xyn.socket(state + "Socket", w, h, radius, location=(centre(i), 0, 0))
        cap = xyn.rounded_box(state, w, h, 4.0, radius, rim=1.7, location=(centre(i), 0, 0))
        cap.data.materials.append(
            xyn.material(state, xyn.colour(f"color.step.{state}", gain=LIT_GAIN if lit else DARK_GAIN),
                         roughness=0.38, specular=0.5 if lit else 0.14, emission=0.05 if lit else 0.0, crown=0.6)
        )
        # The slot sits in a black recess, so it reads as a small window on a light cap as well as a dark one.
        recess = xyn.rounded_box(state + "Recess", w - 7, 3.0, 0.06, 1.3, location=(centre(i), h / 2 - 5.0, 3.95))
        recess.data.materials.append(socket_mat)
        slot = xyn.rounded_box(state + "Slot", w - 8, 2.0, 0.12, 0.9, location=(centre(i), h / 2 - 5.0, 3.97))
        slot.data.materials.append(slot_lit if state.startswith("on") else slot_off)

    out = xyn.render_to(scene, args.out / f"steps@{args.scale}x.png", alpha_floor=0.05)
    xyn.write_meta(args.out / f"steps@{args.scale}x.json", image=out.name, scale=args.scale, cellWidth=cell_w,
                   cellHeight=cell_h, padding=PAD, stepWidth=w, stepHeight=h, states=STATES)
    print(f"[xyn] wrote {out}")


if __name__ == "__main__":
    main()
