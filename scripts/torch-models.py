#!/usr/bin/env python3
"""Writes the torch's two models, assets/mods/defaria/models/torch.json5
(standing on the floor) and torch_wall.json5 (leaning out from the wall on
its north side; the block turns it to the other walls).

The torch is three boxes, one on another, that together show its item's
shape: a stalk, a head twice as wide with the lower part of the flame, and
the flame's tip. Each shows the pixels of the tile that it stands for on all
four sides, so the art is where the item has it, a little smaller. Run:
scripts/torch-models.py
"""
import math
import sys

out = sys.argv[1] if len(sys.argv) > 1 else "assets/mods/defaria/models"
P = 1 / 16
# Each box, from the ground up: its width, and the rows of the tile it shows,
# from its top to its bottom, in pixels. A box as wide as the tile's middle
# columns shows those columns.
BOXES = [(2, 9, 16), (4, 2, 9), (2, 0, 2)]
# How big a pixel of the tile is on the torch, so its 16 stand 12/16 tall.
SCALE = 0.75


def torch():
    """The faces of the torch standing at the origin, its middle on the
    Y axis: (slot, [(pos, uv)]), each counter-clockwise from the front."""
    faces = []
    for width, top, bottom in BOXES:
        half = width / 2 * P * SCALE
        x0, x1, z0, z1 = -half, half, -half, half
        y0, y1 = (16 - bottom) * P * SCALE, (16 - top) * P * SCALE
        u0, u1, v0, v1 = 0.5 - width / 2 * P, 0.5 + width / 2 * P, top * P, bottom * P
        side = [(u0, v1), (u1, v1), (u1, v0), (u0, v0)]
        faces += [
            ("side", list(zip([(x1, y0, z1), (x1, y0, z0), (x1, y1, z0), (x1, y1, z1)], side))),
            ("side", list(zip([(x0, y0, z0), (x0, y0, z1), (x0, y1, z1), (x0, y1, z0)], side))),
            ("side", list(zip([(x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1)], side))),
            ("side", list(zip([(x1, y0, z0), (x0, y0, z0), (x0, y1, z0), (x1, y1, z0)], side))),
        ]
        # An end that's against the next box isn't drawn, unless it's wider. The
        # ends show the rows next to them: two at the top, all of them flame.
        if (width, top) != BOXES[0][:2]:
            depth = 2 * P
            faces.append(("top", list(zip([(x0, y1, z1), (x1, y1, z1), (x1, y1, z0), (x0, y1, z0)],
                                          [(u0, v0 + depth), (u1, v0 + depth), (u1, v0), (u0, v0)]))))
        if (width, top) != BOXES[-1][:2]:
            depth = width * P
            faces.append(("bottom", list(zip([(x0, y0, z0), (x1, y0, z0), (x1, y0, z1), (x0, y0, z1)],
                                             [(u0, v1), (u1, v1), (u1, v1 - depth), (u0, v1 - depth)]))))
    return faces


def standing(p):
    x, y, z = p
    return (x + 0.5, y, z + 0.5)


TILT = math.radians(22.5)


def leaning(p):
    """Tilted so its top leans away from the north wall (toward +Z), its
    foot against the wall 3.5/16 up."""
    x, y, z = p
    y, z = y * math.cos(TILT) - z * math.sin(TILT), y * math.sin(TILT) + z * math.cos(TILT)
    return (x + 0.5, y + 3.5 * P, z + P)


def n(v):
    v = round(v, 5)
    return str(int(v)) if v == int(v) else repr(v)


def write(name, comment, place):
    faces = [(slot, [(place(p), uv) for p, uv in verts]) for slot, verts in torch()]
    points = [p for _, verts in faces for p, _ in verts]
    lo = [min(p[i] for p in points) for i in range(3)]
    hi = [max(p[i] for p in points) for i in range(3)]
    # A little room around it to aim at.
    lo = [max(0.0, v - P) for v in lo]
    hi = [min(1.0, v + P) for v in hi]
    lines = [f"// {line}" if line else "//" for line in comment]
    lines += [
        "// Written by scripts/torch-models.py: change that and run it again.",
        "{",
        '  slots: { all: null, side: "all", top: "all", bottom: "all" },',
        "  // It covers no side and you walk through it; the crosshair picks a box",
        "  // around it.",
        "  occludes: [],",
        "  collision: [],",
        f"  target: [{{ from: [{', '.join(map(n, lo))}], to: [{', '.join(map(n, hi))}] }}],",
        "  faces: [",
    ]
    for slot, verts in faces:
        lines.append(f'    {{ texture: "{slot}", vertices: [')
        for p, uv in verts:
            lines.append(f"      {{ pos: [{', '.join(map(n, p))}], uv: [{', '.join(map(n, uv))}] }},")
        lines.append("    ] },")
    lines += ["  ],", "}", ""]
    with open(f"{out}/{name}.json5", "w") as f:
        f.write("\n".join(lines))


write("torch", ["A torch standing on the floor, 12/16 tall in the middle of its block: a",
                "stalk, a thicker bound head and the flame's tip."], standing)
write("torch_wall", ["A torch on a wall: the floor torch leaning 22.5 degrees out",
                     "from the block's north side, its foot against the wall 3.5/16 up. The",
                     "torch turns it to face the other walls."], leaning)
