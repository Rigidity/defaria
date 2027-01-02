#!/usr/bin/env python3
"""Splits color images into the game's grayscale layers, one per material.

Each image has a settings file, scripts/layers/<name>.json, which says where
the image is, what layers to make and what to correct by hand, so its layers
can be made again. Run:

    scripts/split-layers.py pickaxe axe        write these images' layers
    scripts/split-layers.py                    write every image's
    scripts/split-layers.py --check [name...]  say which layers differ from
                                               what their settings make
    scripts/split-layers.py --show pickaxe     print the split and the levels,
                                               and write nothing
    scripts/split-layers.py --colors IMAGE     print an image's colors, to
                                               start its settings from

Settings:

    {
      "source": "drafts/tools/metal-rock-pick-seagreen_2.png",
      "layers": {
        "items/pickaxe_head": {
          "key": "h",
          "colors": ["#a4f4cd", "#208c76", "#00302e"],
          "levels": [1, 6]
        },
        "items/pickaxe_handle": { "key": "w", "colors": ["#e6d2ac", "#3d2715"] }
      },
      "split": ["................", ".....h-........w", ...],
      "shades": ["................", ".....6..........", ...]
    }

- `source`: the color image, in the art repo (~/Documents/defaria-art, or
  the folder in $DEFARIA_ART). 16 pixels wide, and 16 tall or a strip of
  16x16 frames. A list of paths stacks separate frames in order.
- `down`: optional, how many pixels to move the image down, so that a plant
  drawn above the bottom edge stands on the ground. Negative moves up for hanging plants. What it moves off must
  be clear. `split` and `shades` are of the image once it's moved.
- `mod`: optional, the folder of the mod the layers are for, under assets,
  such as "trial-mods/automation". The base game's by default.
- `layers`: each image to write, named as textures name it, under
  the mod's images folder. A pixel goes to the layer with the color
  nearest its own (in Oklab), so list a few from each material: a light, a
  middle and an outline color. One layer alone needs none.
- `key`: the letter for the layer in `split` and in what --show prints.
- `levels`: the gray levels, 0 to 7, that the layer's darkest and lightest
  pixels get; the rest fall between by lightness. [1, 6] by default. Two
  layers of one image can take different ranges, so they stay apart when
  they're made of the same material.
- `alpha`: optional, how solid the layer's darkest and lightest pixels are,
  0 to 255, for one that's seen through, such as glass; the rest fall
  between by level. The image's own by default.
- `split`: optional corrections, a character per pixel: a layer's key puts
  the pixel in that layer, `-` clears it and `.` leaves it as it was.
- `shades`: optional corrections to the levels: a digit sets the pixel's
  level and `.` leaves it as it was.
- `note`: optional, why the corrections are there.
"""
import argparse
import json
import os
import re
import struct
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SETTINGS = ROOT / "scripts/layers"
ASSETS = ROOT / "assets"
IMAGES = ASSETS / "mods/defaria/images"
ART = Path(os.environ.get("DEFARIA_ART", "~/Documents/defaria-art")).expanduser()
SIZE = 16
# As `GRAY_LEVELS` and `gray` in crates/defaria_core/src/content/palette.rs.
LEVELS = 8
CLEAR = (0, 0, 0, 0)


class Problem(Exception):
    """Something wrong with an image or its settings."""


def gray(level):
    steps = LEVELS - 1
    return (level * 255 + steps // 2) // steps


def read_png(path):
    """The image's rows of (r, g, b, a) pixels."""
    try:
        return decode_png(path)
    except OSError as error:
        raise Problem(f"can't read {path}: {error.strerror}") from error
    except (struct.error, zlib.error, IndexError, KeyError, UnboundLocalError) as error:
        raise Problem(f"{path} is a broken PNG") from error


def decode_png(path):
    data = Path(path).read_bytes()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise Problem(f"{path} isn't a PNG")
    at, packed, palette, alphas = 8, b"", b"", b""
    while at < len(data):
        length, kind = struct.unpack(">I4s", data[at:at + 8])
        body = data[at + 8:at + 8 + length]
        at += 12 + length
        if kind == b"IHDR":
            width, height, depth, color, _, _, interlaced = struct.unpack(">IIBBBBB", body)
        elif kind == b"PLTE":
            palette = body
        elif kind == b"tRNS":
            alphas = body
        elif kind == b"IDAT":
            packed += body
    if depth != 8 or interlaced or (alphas and color != 3):
        raise Problem(f"{path}: save it as a plain 8-bit RGBA PNG")
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[color]
    stride = width * channels
    raw = zlib.decompress(packed)
    rows, above = [], bytes(stride)
    for y in range(height):
        start = y * (stride + 1)
        method, line = raw[start], bytearray(raw[start + 1:start + 1 + stride])
        for i in range(stride):
            left = line[i - channels] if i >= channels else 0
            up = above[i]
            corner = above[i - channels] if i >= channels else 0
            line[i] = (line[i] + predict(method, left, up, corner)) & 255
        above = line
        pixels = [tuple(line[i:i + channels]) for i in range(0, stride, channels)]
        rows.append([rgba(p, color, palette, alphas) for p in pixels])
    return rows


def predict(method, left, up, corner):
    """What a PNG row filter adds back to a byte."""
    if method == 4:
        guess = left + up - corner
        return min((left, up, corner), key=lambda v: abs(guess - v))
    return (0, left, up, (left + up) // 2)[method]


def rgba(pixel, color, palette, alphas):
    if color == 3:
        i = pixel[0]
        return (*palette[i * 3:i * 3 + 3], alphas[i] if i < len(alphas) else 255)
    if color in (0, 4):
        return (pixel[0],) * 3 + (pixel[1] if color == 4 else 255,)
    return pixel if color == 6 else (*pixel, 255)


def write_png(path, rows):
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))

    raw = b"".join(b"\0" + bytes(v for pixel in row for v in pixel) for row in rows)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", len(rows[0]), len(rows), 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def oklab(color):
    r, g, b = (c / 255 / 12.92 if c <= 10 else ((c / 255 + 0.055) / 1.055) ** 2.4 for c in color[:3])
    l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b) ** (1 / 3)
    m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b) ** (1 / 3)
    s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b) ** (1 / 3)
    return (
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    )


def distance(a, b):
    return sum((x - y) ** 2 for x, y in zip(a, b)) ** 0.5


def parse_color(text):
    if not re.fullmatch(r"#[0-9a-fA-F]{6}", text):
        raise Problem(f"{text!r} isn't a color like #a4f4cd")
    return tuple(bytes.fromhex(text[1:]))


def only_keys(what, value, allowed):
    unknown = set(value) - set(allowed)
    if unknown:
        raise Problem(f"{what} has unknown settings: {', '.join(sorted(unknown))}")


def grid(settings, name, height, allowed):
    """The corrections of `split` or `shades`, a string per row."""
    rows = settings.get(name, ["." * SIZE] * height)
    if not is_strings(rows) or len(rows) != height or any(len(row) != SIZE for row in rows):
        raise Problem(f"`{name}` needs {height} rows of {SIZE} characters")
    wrong = set("".join(rows)) - set(allowed) - {"."}
    if wrong:
        raise Problem(f"`{name}` has unknown characters: {' '.join(sorted(wrong))}")
    return rows


def is_strings(value):
    return isinstance(value, list) and all(isinstance(item, str) for item in value)


def check_layers(layers):
    if not isinstance(layers, dict) or not layers or not all(isinstance(v, dict) for v in layers.values()):
        raise Problem("`layers` needs an object with the settings of each layer")
    keys = [layer.get("key") for layer in layers.values()]
    for name, layer in layers.items():
        only_keys(name, layer, ["key", "colors", "levels", "alpha"])
        key = layer.get("key")
        if not isinstance(key, str) or len(key) != 1 or not key.isalpha() or keys.count(key) > 1:
            raise Problem(f"{name} needs a `key`, a letter of its own")
        if not is_strings(layer.get("colors", [])):
            raise Problem(f"{name}'s `colors` aren't a list of colors")
        if len(layers) > 1 and not layer.get("colors"):
            raise Problem(f"{name} needs `colors` to tell it from the other layers")
        levels = layer.get("levels", [1, 6])
        if (
            not isinstance(levels, list)
            or [type(level) for level in levels] != [int, int]
            or not 0 <= levels[0] <= levels[1] < LEVELS
        ):
            raise Problem(f"{name}'s `levels` need two whole numbers from 0 to {LEVELS - 1}, darkest first")
        alpha = layer.get("alpha", [255, 255])
        if (
            not isinstance(alpha, list)
            or [type(value) for value in alpha] != [int, int]
            or not all(0 < value <= 255 for value in alpha)
        ):
            raise Problem(f"{name}'s `alpha` needs two whole numbers from 1 to 255, the darkest pixels' first")


def split(rows, settings):
    """Which layer each pixel is in and at what level: two grids, holding a
    layer's key or None, and a level or None."""
    only_keys("the file", settings, ["source", "mod", "down", "layers", "split", "shades", "note"])
    mod = settings.get("mod", "mods/defaria")
    if not isinstance(mod, str) or not re.fullmatch(r"(trial-|test-)?mods/[a-z0-9_]+", mod):
        raise Problem(f"`mod` is {mod!r}; give a mod's folder under assets, like trial-mods/automation")
    layers = settings.get("layers")
    check_layers(layers)
    height = len(rows)
    if any(len(row) != SIZE for row in rows) or height % SIZE:
        raise Problem(f"the image is {len(rows[0])}x{height}, not {SIZE}x{SIZE} or a strip of frames")
    by_key = {layer["key"]: layer for layer in layers.values()}
    fixes = grid(settings, "split", height, [*by_key, "-"])
    shades = grid(settings, "shades", height, map(str, range(LEVELS)))
    samples = [
        (oklab(parse_color(color)), key) for key, layer in by_key.items() for color in layer.get("colors", [])
    ]

    def key_at(x, y):
        fix = fixes[y][x]
        if rows[y][x][3] == 0:
            if fix not in ".-":
                raise Problem(f"`split` puts {x}, {y} in {fix}, but the image is clear there")
            return None
        if fix != ".":
            return None if fix == "-" else fix
        if len(by_key) == 1:
            return next(iter(by_key))
        color = oklab(rows[y][x])
        return min(samples, key=lambda sample: distance(sample[0], color))[1]

    keys = [[key_at(x, y) for x in range(SIZE)] for y in range(height)]
    lightness = [[oklab(pixel)[0] for pixel in row] for row in rows]
    levels = [[None] * SIZE for _ in rows]
    for name, layer in layers.items():
        inside = [(x, y) for y in range(height) for x in range(SIZE) if keys[y][x] == layer["key"]]
        if not inside:
            raise Problem(f"no pixel is in {name}")
        darkest = min(lightness[y][x] for x, y in inside)
        span = max(lightness[y][x] for x, y in inside) - darkest
        low, high = layer.get("levels", [1, 6])
        for x, y in inside:
            # An image of one lightness gets the middle of its range.
            part = (lightness[y][x] - darkest) / span if span > 1e-6 else 0.5
            levels[y][x] = int(low + part * (high - low) + 0.5)
    for y, row in enumerate(shades):
        for x, shade in enumerate(row):
            if shade != ".":
                if levels[y][x] is None:
                    raise Problem(f"`shades` sets {x}, {y}, which is clear")
                levels[y][x] = int(shade)
    return keys, levels


def images(settings):
    """The folder the layers go in: the settings' mod's, or the base game's."""
    return ASSETS / settings["mod"] / "images" if "mod" in settings else IMAGES


def layer_images(rows, settings):
    """Each layer's name and its rows of gray pixels, as see-through as the
    image's."""
    keys, levels = split(rows, settings)

    def alpha(layer, x, y):
        if "alpha" not in layer:
            return rows[y][x][3]
        low, high = layer.get("levels", [1, 6])
        part = min(max((levels[y][x] - low) / (high - low), 0), 1) if high > low else 1
        return int(layer["alpha"][0] + part * (layer["alpha"][1] - layer["alpha"][0]) + 0.5)

    return {
        name: [
            [
                (*(gray(levels[y][x]),) * 3, alpha(layer, x, y)) if keys[y][x] == layer["key"] else CLEAR
                for x in range(SIZE)
            ]
            for y in range(len(rows))
        ]
        for name, layer in settings["layers"].items()
    }


def lower(rows, down):
    """The image moved down, over the clear pixels under it."""
    if type(down) is not int or not -SIZE < down < SIZE:
        raise Problem(f"`down` needs a whole number from {1 - SIZE} to {SIZE - 1}")
    if down == 0:
        return rows
    if len(rows) != SIZE:
        raise Problem("`down` doesn't work on a strip of frames")
    if down < 0:
        if any(pixel[3] for row in rows[:-down] for pixel in row):
            raise Problem(f"`down` would move pixels off the image's top {-down} rows")
        return rows[-down:] + [[CLEAR] * len(rows[0]) for _ in range(-down)]
    if any(pixel[3] for row in rows[-down:] for pixel in row):
        raise Problem(f"`down` would move pixels off the image's bottom {down} rows")
    return [[CLEAR] * len(rows[0]) for _ in range(down)] + rows[:-down]


def load(name):
    path = SETTINGS / f"{name}.json"
    if not path.exists():
        raise Problem(f"there's no {path.relative_to(ROOT)}")
    settings = json.loads(path.read_text())
    paths = settings.get("source") if isinstance(settings, dict) else None
    if isinstance(paths, str):
        paths = [paths]
    if not isinstance(paths, list) or not paths or not all(isinstance(p, str) and p for p in paths):
        raise Problem("the settings need a `source`, a path or list of frame paths")
    rows = []
    for path in paths:
        source = ART / path
        if not source.exists():
            raise Problem(f"there's no {source} (set DEFARIA_ART to the art repo's folder)")
        frame = read_png(source)
        if len(paths) > 1 and (len(frame) != SIZE or len(frame[0]) != SIZE):
            raise Problem(f"{source} must be a single {SIZE}x{SIZE} frame")
        rows.extend(frame)
    return lower(rows, settings.get("down", 0)), settings


def show(rows, settings):
    keys, levels = split(rows, settings)
    print(f"{'split':<{SIZE}}  shades")
    for key_row, level_row in zip(keys, levels):
        print("".join(k or "." for k in key_row), "", "".join("." if v is None else str(v) for v in level_row))


def show_colors(rows):
    """The image as letters, and the colors of each: those that look much
    the same share a letter."""
    letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
    found = []
    for row in rows:
        line = ""
        for pixel in row:
            if pixel[3] == 0:
                line += "."
                continue
            color = oklab(pixel)
            i = next((i for i, (seen, _) in enumerate(found) if distance(seen, color) < 0.04), len(found))
            if i == len(found):
                found.append((color, []))
            value = f"#{bytes(pixel[:3]).hex()}"
            if value not in found[i][1]:
                found[i][1].append(value)
            line += letters[i] if i < len(letters) else "?"
        print(line)
    for i, (_, values) in enumerate(found):
        print(letters[i] if i < len(letters) else "?", *values)


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("names", nargs="*", metavar="name", help="settings in scripts/layers; all by default")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="compare the layers instead of writing them")
    mode.add_argument("--show", action="store_true", help="print the split instead of writing it")
    mode.add_argument("--colors", metavar="IMAGE", help="print an image's colors")
    args = parser.parse_args()
    if args.colors:
        try:
            show_colors(read_png(args.colors))
        except Problem as error:
            print(error, file=sys.stderr)
            return 1
        return 0
    failed = False
    for name in args.names or sorted(path.stem for path in SETTINGS.glob("*.json")):
        try:
            rows, settings = load(name)
            if args.show:
                print(name)
                show(rows, settings)
                continue
            for layer, pixels in layer_images(rows, settings).items():
                path = images(settings) / f"{layer}.png"
                if not args.check:
                    write_png(path, pixels)
                    print(path.relative_to(ROOT))
                elif not path.exists() or read_png(path) != pixels:
                    print(f"{path.relative_to(ROOT)} isn't what {name}'s settings make", file=sys.stderr)
                    failed = True
        except (Problem, json.JSONDecodeError) as error:
            print(f"{name}: {error}", file=sys.stderr)
            failed = True
    return failed


if __name__ == "__main__":
    sys.exit(main())
