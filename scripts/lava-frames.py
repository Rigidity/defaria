#!/usr/bin/env python3
"""Draws the lava image: a strip of frames of slowly churning melt.

It's noise that repeats across the tile's edges and after the last frame,
bent by more of the same so it swirls, and cut into gray levels: mostly
melt, with a little dark crust and a few of the hottest spots. Run:

    scripts/lava-frames.py

It writes assets/mods/defaria/images/lava.png in the game's gray levels,
the same every time. For another look, change `SEED`, or `CUTS` for more
or less crust.
"""
import importlib.util
import math
import random
import sys
from pathlib import Path

# split-layers.py is a script, so leave no compiled copy of it behind.
sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("split_layers", HERE / "split-layers.py")
layers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(layers)

SEED = 37
SIZE = layers.SIZE
FRAMES = 16
# The share of a frame's pixels below each gray level from 1. Every frame
# has the same, so the melt doesn't brighten and dim as a whole.
CUTS = [0.03, 0.1, 0.26, 0.54, 0.82, 0.955, 0.995]
# How far the swirls bend it, in tiles.
BEND = 0.12


def noise(seed, cells, turns):
    """Gradient noise that repeats: `cells` across a tile, `turns` in a loop."""
    rng = random.Random(seed)
    slopes = {}
    for t in range(turns):
        for y in range(cells):
            for x in range(cells):
                up, angle = rng.uniform(-1, 1), rng.uniform(0, 2 * math.pi)
                flat = math.sqrt(1 - up * up)
                slopes[x, y, t] = (flat * math.cos(angle), flat * math.sin(angle), up)

    def at(x, y, t):
        x, y, t = x * cells, y * cells, t * turns
        left, top, now = math.floor(x), math.floor(y), math.floor(t)
        total = 0
        for i in (0, 1):
            for j in (0, 1):
                for k in (0, 1):
                    away = (x - left - i, y - top - j, t - now - k)
                    slope = slopes[(left + i) % cells, (top + j) % cells, (now + k) % turns]
                    share = math.prod(1 - ease(abs(v)) for v in away)
                    total += share * sum(a * b for a, b in zip(slope, away))
        return total

    return at


def ease(t):
    return t * t * t * (t * (t * 6 - 15) + 10)


def frames():
    """How hot each pixel of each frame is, as rows."""
    broad, fine = noise(SEED, 3, 2), noise(SEED + 1, 5, 3)
    across, down = noise(SEED + 2, 2, 2), noise(SEED + 3, 2, 2)

    def heat(x, y, t):
        bent = (x + BEND * across(x, y, t), y + BEND * down(x, y, t), t)
        return broad(*bent) + 0.45 * fine(*bent)

    middle = [(i + 0.5) / SIZE for i in range(SIZE)]
    return [[[heat(x, y, f / FRAMES) for x in middle] for y in middle] for f in range(FRAMES)]


def levels(frame):
    """The frame's rows of gray levels."""
    values = sorted(value for row in frame for value in row)
    cuts = [values[int(share * len(values))] for share in CUTS]
    return [[sum(value > cut for cut in cuts) for value in row] for row in frame]


strip = [row for frame in frames() for row in levels(frame)]
layers.write_png(
    layers.IMAGES / "lava.png",
    [[(*(layers.gray(level),) * 3, 255) for level in row] for row in strip],
)
