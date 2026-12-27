#!/usr/bin/env python3
"""Make the soft pickup sounds from Kenney's sharp plucks.

    scripts/soften-sound.py FOLDER

FOLDER holds pluck_001.ogg and pluck_002.ogg from Kenney's Interface
Sounds (CC0, https://kenney.nl/assets/interface-sounds). Writes
pickup_1.ogg and so on into the base game's sounds/. Each is a pluck
played slower, with its high end filtered off, faded in rather than
starting at once, and levelled so that all are as loud. Needs oggdec and
oggenc (`brew install vorbis-tools`), and nothing else.

The numbers are SOUNDS and the constants under it. How loud the sound is
in the game is the `volume` in sounds/pickup.json5.
"""

import array
import math
import subprocess
import sys
import tempfile
import wave
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "assets/mods/defaria/sounds"

# Each sound made: its name, the pluck it's from, and how fast it's played
# (0.5 is an octave down, and twice as long).
SOUNDS = [
    ("pickup_1", "pluck_001", 0.50),
    ("pickup_2", "pluck_002", 0.50),
    ("pickup_3", "pluck_001", 0.56),
]
# Where the high end starts to go, in Hz: a fourth-order low-pass.
CUTOFF = 900
# How long each takes to fade in, and out at its end, in milliseconds.
FADE_IN = 12
FADE_OUT = 60
# How loud each is made: the root mean square of its loudest 100 ms, of 1.
LEVEL = 0.15


def read(path):
    """The samples of an Ogg Vorbis file, its channels averaged, and its rate."""
    with tempfile.TemporaryDirectory() as folder:
        wav = Path(folder) / "in.wav"
        subprocess.run(["oggdec", "-Q", "-o", wav, path], check=True)
        with wave.open(str(wav)) as file:
            rate, channels = file.getframerate(), file.getnchannels()
            data = array.array("h", file.readframes(file.getnframes()))
    return [
        sum(data[i : i + channels]) / channels / 32768
        for i in range(0, len(data), channels)
    ], rate


def slowed(samples, speed):
    """The samples played at `speed`, between them blended straight."""
    out = []
    for i in range(int((len(samples) - 1) / speed)):
        at = i * speed
        low = int(at)
        out.append(samples[low] + (samples[low + 1] - samples[low]) * (at - low))
    return out


def low_pass(samples, rate, cutoff):
    """A fourth-order Butterworth low-pass: two biquads in a row."""
    for q in (0.5412, 1.3066):
        w = 2 * math.pi * cutoff / rate
        alpha = math.sin(w) / (2 * q)
        a0 = 1 + alpha
        b0 = (1 - math.cos(w)) / 2 / a0
        a1, a2 = -2 * math.cos(w) / a0, (1 - alpha) / a0
        x1 = x2 = y1 = y2 = 0.0
        out = []
        for x in samples:
            y = b0 * (x + 2 * x1 + x2) - a1 * y1 - a2 * y2
            x1, x2, y1, y2 = x, x1, y, y1
            out.append(y)
        samples = out
    return samples


def faded(samples, rate):
    """Faded in and out along half a cosine, so neither end clicks."""
    into, out = int(rate * FADE_IN / 1000), int(rate * FADE_OUT / 1000)
    ease = lambda t: (1 - math.cos(math.pi * min(t, 1.0))) / 2
    last = len(samples) - 1
    return [
        s * ease(i / into) * ease((last - i) / out) for i, s in enumerate(samples)
    ]


def loudest(samples, rate):
    """The root mean square of the loudest 100 ms."""
    window = rate // 10
    total = most = 0.0
    for i, s in enumerate(samples):
        total += s * s - (samples[i - window] ** 2 if i >= window else 0)
        most = max(most, total)
    return math.sqrt(most / window)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    for name, source, speed in SOUNDS:
        samples, rate = read(Path(sys.argv[1]) / f"{source}.ogg")
        samples = faded(low_pass(slowed(samples, speed), rate, CUTOFF), rate)
        scale = LEVEL / loudest(samples, rate)
        if max(abs(s) for s in samples) * scale > 0.9:
            sys.exit(f"{name} would clip: lower LEVEL")
        scale *= 32767
        with tempfile.TemporaryDirectory() as folder:
            wav = Path(folder) / "out.wav"
            with wave.open(str(wav), "wb") as file:
                file.setnchannels(1)
                file.setsampwidth(2)
                file.setframerate(rate)
                file.writeframes(array.array("h", [round(s * scale) for s in samples]).tobytes())
            # The same serial each time, so the same input writes the same file.
            subprocess.run(
                ["oggenc", "-Q", "-q", "4", "-s", "1", "-o", OUT / f"{name}.ogg", wav],
                check=True,
            )


if __name__ == "__main__":
    main()
