#!/usr/bin/env python3
"""Writes the torch's two models, assets/mods/defaria/models/torch.json5
(standing on the floor) and torch_wall.json5 (leaning out from the wall on
its north side; the block turns it to the other walls).

The torch is a stick 2/16 wide and 10/16 tall. Its sides show the middle two
columns of the torch's texture from 6/16 down (the flame at the top, then the
stick), its top the flame there and its bottom the stick's end. Run:
scripts/torch-models.py
"""
import math
import sys

out = sys.argv[1] if len(sys.argv) > 1 else "assets/mods/defaria/models"
P = 1 / 16
W, H = 2 * P, 10 * P
# The tile's columns and rows the faces show.
U0, U1 = 7 * P, 9 * P
TOP = 6 * P


def stick():
    """The faces of the stick standing at the origin, its middle on the
    Y axis: (slot, [(pos, uv)]), each counter-clockwise from the front."""
    x0, x1, z0, z1, y0, y1 = -W / 2, W / 2, -W / 2, W / 2, 0.0, H
    side = [(U0, 1.0), (U1, 1.0), (U1, TOP), (U0, TOP)]
    return [
        ("side", list(zip([(x1, y0, z1), (x1, y0, z0), (x1, y1, z0), (x1, y1, z1)], side))),
        ("side", list(zip([(x0, y0, z0), (x0, y0, z1), (x0, y1, z1), (x0, y1, z0)], side))),
        ("side", list(zip([(x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1)], side))),
        ("side", list(zip([(x1, y0, z0), (x0, y0, z0), (x0, y1, z0), (x1, y1, z0)], side))),
        ("top", list(zip([(x0, y1, z1), (x1, y1, z1), (x1, y1, z0), (x0, y1, z0)],
                         [(U0, TOP + W), (U1, TOP + W), (U1, TOP), (U0, TOP)]))),
        ("bottom", list(zip([(x0, y0, z0), (x1, y0, z0), (x1, y0, z1), (x0, y0, z1)],
                            [(U0, 1.0), (U1, 1.0), (U1, 1.0 - W), (U0, 1.0 - W)]))),
    ]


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
    faces = [(slot, [(place(p), uv) for p, uv in verts]) for slot, verts in stick()]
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


write("torch", ["A torch standing on the floor: a stick 2/16 wide and 10/16 tall in the",
                "middle of its block, the flame at its top."], standing)
write("torch_wall", ["A torch on a wall: the floor torch's stick leaning 22.5 degrees out",
                     "from the block's north side, its foot against the wall 3.5/16 up. The",
                     "torch turns it to face the other walls."], leaning)
