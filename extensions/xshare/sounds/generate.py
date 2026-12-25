#!/usr/bin/env python3
"""Draws the sound of something arriving in Sharing (receive.oga): four round
notes going up step by step, like an antenna picking up a signal, the last
one ringing longer. Made with the instruments of Duetto, the XeeonOS sound
theme (its generator, desktop/sounds/generate.py in github.com/xeeonos/core),
so it sounds like the rest of the system.

    ./generate.py <core>/desktop/sounds OUTPUT.oga    needs numpy and ffmpeg
"""
import sys

import numpy as np

sys.path.insert(0, sys.argv[1])
import generate as duetto  # noqa: E402


def soft(note, strength=1, ring=1, attack=.014):
    """Duetto's tone with a softer start (14 ms instead of 6)."""
    f = duetto.hz(note)
    fade = .078 * ring ** .6 * (440 / f) ** .25
    t = duetto.clock(8 * fade)
    x = sum(level * np.sin(2 * np.pi * f * ratio * t) * np.exp(-t / (fade * last))
            for ratio, level, last in ((1, 1, 1), (2, .01, .5), (.5, .05, .8)))
    x = strength * x * duetto.soft_start(t, attack)
    return np.array([x, x])


# (start in seconds, note, strength, ring)
NOTES = [(0, 'D4', .6, .7), (.1, 'E4', .7, .7), (.2, 'F#4', .85, .7), (.3, 'A4', 1, 1.3)]

if __name__ == '__main__':
    x = duetto.mix([(at, .13 * soft(note, strength, ring), duetto.pan(note))
                    for at, note, strength, ring in NOTES], top=3500)
    duetto.write(sys.argv[2], x, -20)
