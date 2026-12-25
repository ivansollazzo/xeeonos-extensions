#!/usr/bin/env python3
"""Draws the sound of something arriving in Sharing (receive.oga): two round
notes a fifth apart, going up, the second one sliding a little into place.
Made with the instruments of Duetto, the XeeonOS sound theme (its
generator, desktop/sounds/generate.py in github.com/xeeonos/core), so it
sounds like the rest of the system.

    ./generate.py <core>/desktop/sounds OUTPUT.oga    needs numpy and ffmpeg
"""
import sys

import numpy as np

sys.path.insert(0, sys.argv[1])
import generate as duetto  # noqa: E402


def slide(note, strength=1, ring=1, below=3, take=.03):
    """Duetto's tone, starting `below` semitones lower and reaching its note
    in about `take` seconds."""
    f = duetto.hz(note)
    fade = .078 * ring ** .6 * (440 / f) ** .25
    t = duetto.clock(8 * fade)
    phase = 2 * np.pi * np.cumsum(f * 2 ** (-below / 12 * np.exp(-t / take))) / duetto.SR
    x = np.sin(phase) * np.exp(-t / fade) + .05 * np.sin(phase / 2) * np.exp(-t / (fade * .8))
    x = strength * x * duetto.soft_start(t, .006)
    return np.array([x, x])


NOTES = [(0, 'D4', .7), (.085, 'A4', 1)]

if __name__ == '__main__':
    x = duetto.mix([(at, .13 * slide(note, strength, 1.3), duetto.pan(note)) for at, note, strength in NOTES])
    duetto.write(sys.argv[2], x, -18)
