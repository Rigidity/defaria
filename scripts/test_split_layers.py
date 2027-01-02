#!/usr/bin/env python3
"""Tests scripts/split-layers.py. Run: scripts/test_split_layers.py"""
import importlib.util
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch
import zlib
from pathlib import Path

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("split_layers", Path(__file__).with_name("split-layers.py"))
split_layers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(split_layers)
Problem = split_layers.Problem

CLEAR = (0, 0, 0, 0)
# A green metal's outline, middle and light, and a wood's outline and light.
METAL = [(0, 49, 46, 255), (32, 140, 118, 255), (164, 244, 205, 255)]
WOOD = [(61, 39, 21, 255), (230, 210, 172, 255)]


def image(*pixels, height=16):
    """Clear, but for these pixels from the top left."""
    rows = [[CLEAR] * 16 for _ in range(height)]
    rows[0][:len(pixels)] = pixels
    return rows


def grid(first, height=16):
    return [first.ljust(16, ".")] + ["." * 16] * (height - 1)


def settings(**more):
    return {
        "source": "tool.png",
        "layers": {
            "head": {"key": "h", "colors": ["#a4f4cd", "#208c76", "#00312e"]},
            "handle": {"key": "w", "colors": ["#e6d2ac", "#3d2715"], "levels": [0, 7]},
        },
        **more,
    }


def split(rows, given):
    """The first row's layers and levels."""
    keys, levels = split_layers.split(rows, given)
    return "".join(k or "." for k in keys[0]), [v for v in levels[0] if v is not None]


class Folder(unittest.TestCase):
    def test_layers_go_in_the_base_game_or_the_mod_named(self):
        assets = split_layers.ASSETS
        self.assertEqual(split_layers.images(settings()), assets / "mods/defaria/images")
        trial = settings(mod="trial-mods/automation")
        split(image(*METAL, *WOOD), trial)
        self.assertEqual(split_layers.images(trial), assets / "trial-mods/automation/images")
        for bad in ["../outside", "mods/../..", 3]:
            with self.assertRaises(Problem):
                split(image(*METAL, *WOOD), settings(mod=bad))


class Split(unittest.TestCase):
    def test_animation_uses_the_frame_order_in_settings(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            with patch.multiple(split_layers, SETTINGS=root, ART=root):
                split_layers.write_png(root / "a.png", image(*WOOD))
                split_layers.write_png(root / "b.png", image(*METAL))
                (root / "loop.json").write_text('{"source":["b.png","a.png"]}')
                self.assertEqual(split_layers.load("loop")[0], image(*METAL) + image(*WOOD))
                split_layers.write_png(root / "a.png", image(height=8))
                with self.assertRaises(Problem):
                    split_layers.load("loop")

    def test_grays_are_the_games(self):
        self.assertEqual([split_layers.gray(v) for v in range(8)], [0, 36, 73, 109, 146, 182, 219, 255])

    def test_a_layer_is_as_solid_as_its_alpha_says(self):
        given = {"source": "pane.png", "layers": {"pane": {"key": "p", "levels": [1, 6], "alpha": [40, 140]}}}
        pane = split_layers.layer_images(image(*METAL), given)["pane"][0]
        self.assertEqual((pane[0][3], pane[2][3], pane[3]), (40, 140, CLEAR))
        self.assertTrue(40 < pane[1][3] < 140)
        given["layers"]["pane"]["alpha"] = [0, 140]
        with self.assertRaisesRegex(Problem, "alpha"):
            split_layers.layer_images(image(*METAL), given)

    def test_pixels_go_to_the_nearest_color_and_spread_over_the_levels(self):
        keys, levels = split(image(*METAL, *WOOD), settings())
        self.assertEqual(keys, "hhhww...........")
        self.assertEqual((levels[0], levels[2]), (1, 6))
        self.assertTrue(1 < levels[1] < 6)
        self.assertEqual(levels[3:], [0, 7])

    def test_corrections_move_clear_and_shade_pixels(self):
        given = settings(split=grid("w-"), shades=grid("..3"))
        keys, levels = split(image(*METAL, *WOOD), given)
        self.assertEqual(keys, "w.hww...........")
        self.assertEqual(levels[1], 3)

    def test_layers_hold_their_own_pixels_and_keep_transparency(self):
        glass = (*METAL[2][:3], 40)
        made = split_layers.layer_images(image(METAL[0], glass, *WOOD), settings())
        self.assertEqual(made["head"][0][:4], [(36, 36, 36, 255), (219, 219, 219, 40), CLEAR, CLEAR])
        self.assertEqual(made["handle"][0][:4], [CLEAR, CLEAR, (0, 0, 0, 255), (255, 255, 255, 255)])

    def test_one_layer_needs_no_colors_and_one_shade_is_the_middle(self):
        given = {"source": "x.png", "layers": {"dust": {"key": "d", "levels": [2, 6]}}}
        self.assertEqual(split(image(WOOD[0], WOOD[0]), given), ("dd..............", [4, 4]))

    def test_a_strip_of_frames(self):
        rows = image(*METAL, *WOOD, height=32)
        rows[20][3] = METAL[1]
        keys, _ = split_layers.split(rows, settings(split=grid("", 32)))
        self.assertEqual(keys[20][3], "h")

    def test_an_image_moves_down_over_clear_pixels(self):
        rows = image(*METAL)
        self.assertIs(split_layers.lower(rows, 0), rows)
        moved = split_layers.lower(rows, 2)
        self.assertEqual(len(moved), 16)
        self.assertEqual(moved[2], rows[0])
        self.assertEqual(moved[0], [CLEAR] * 16)
        for down in [15, 1]:
            with self.assertRaises(Problem):
                split_layers.lower(split_layers.lower(rows, 15), down)
        self.assertEqual(split_layers.lower(moved, -2), rows)
        for wrong in [-16, -1, 16, True, "1"]:
            with self.assertRaises(Problem):
                split_layers.lower(rows, wrong)
        with self.assertRaises(Problem):
            split_layers.lower(image(height=32), 1)

    def test_mistakes_are_reported(self):
        layers = settings()["layers"]
        for given in [
            settings(shade=[]),
            settings(split=["."]),
            settings(split=grid("x")),
            settings(split=grid(".....h")),
            settings(shades=grid("8")),
            settings(shades=grid(".....1")),
            settings(layers={}),
            settings(layers={**layers, "handle": {**layers["handle"], "key": "h"}}),
            settings(layers={**layers, "handle": {"key": "w"}}),
            settings(layers={**layers, "handle": {**layers["handle"], "colors": ["red"]}}),
            settings(layers={**layers, "handle": {**layers["handle"], "levels": [6, 8]}}),
            settings(layers={**layers, "handle": {**layers["handle"], "levels": [1]}}),
            settings(layers={**layers, "handle": {**layers["handle"], "levels": 3}}),
            settings(layers={**layers, "handle": {**layers["handle"], "levels": ["1", "6"]}}),
            settings(layers=list(layers)),
            settings(split=None),
            settings(shades=[0] * 16),
            settings(layers={**layers, "gem": {"key": "g", "colors": ["#ff00ff"]}}),
        ]:
            with self.subTest(given), self.assertRaises(Problem):
                split(image(*METAL, *WOOD), given)
        with self.assertRaises(Problem):
            split(image(*METAL, height=20), settings())


class Png(unittest.TestCase):
    def test_what_is_written_reads_back(self):
        rows = image(*METAL, *WOOD, (1, 2, 3, 40), height=32)
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "items/tool.png"
            split_layers.write_png(path, rows)
            self.assertEqual(split_layers.read_png(path), rows)

    def test_what_each_row_filter_predicts(self):
        self.assertEqual([split_layers.predict(m, 10, 21, 5) for m in range(5)], [0, 10, 21, 15, 21])
        # Paeth: the nearest to left + up - corner, and left, then up, on a tie.
        self.assertEqual(split_layers.predict(4, 30, 10, 28), 10)
        self.assertEqual(split_layers.predict(4, 10, 30, 20), 20)
        self.assertEqual(split_layers.predict(4, 10, 14, 12), 12)
        self.assertEqual(split_layers.predict(4, 8, 12, 14), 8)
        self.assertEqual(split_layers.predict(4, 0, 4, 2), 2)
        self.assertEqual(split_layers.predict(4, 3, 1, 4), 1)
        self.assertEqual(split_layers.predict(4, 7, 5, 4), 7)
        self.assertEqual(split_layers.predict(4, 2, 5, 4), 2)
        self.assertEqual(split_layers.predict(4, 5, 2, 4), 2)

    def test_broken_files_are_reported(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "tool.png"
            split_layers.write_png(path, image(*METAL))
            whole = path.read_bytes()
            for data in [b"", b"GIF89a", whole[:20], whole[:45], whole[:60]]:
                with self.subTest(length=len(data)), self.assertRaises(Problem):
                    path.write_bytes(data)
                    split_layers.read_png(path)
            with self.assertRaises(Problem):
                split_layers.read_png(Path(folder) / "none.png")

    def test_every_row_filter(self):
        rows = [[(x * 16, y * 50, (x * y) % 256, 255 - x) for x in range(16)] for y in range(5)]
        raw, above = b"", bytes(64)
        for method, row in enumerate(rows):
            line = bytes(v for pixel in row for v in pixel)
            left, corner = bytes(4) + line, bytes(4) + above
            raw += bytes([method]) + bytes(
                (line[i] - split_layers.predict(method, left[i], above[i], corner[i])) & 255 for i in range(64)
            )
            above = line
        chunks = [(b"IHDR", struct.pack(">IIBBBBB", 16, 5, 8, 6, 0, 0, 0)), (b"IDAT", zlib.compress(raw))]
        data = b"\x89PNG\r\n\x1a\n" + b"".join(
            struct.pack(">I", len(body)) + kind + body + b"\0" * 4 for kind, body in chunks
        )
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "filters.png"
            path.write_bytes(data)
            self.assertEqual(split_layers.read_png(path), rows)


if __name__ == "__main__":
    unittest.main()
