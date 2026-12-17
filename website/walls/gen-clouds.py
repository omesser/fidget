#!/usr/bin/env python3
"""Owned Retro wallpapers: fBm cloud field over a sky (light) or black (dark). Ours, CC0.
usage: python3 gen-clouds.py OUT_DIR   (needs numpy + Pillow)"""
import sys, os
import numpy as np
from PIL import Image

W, H = 960, 600
out = sys.argv[1] if len(sys.argv) > 1 else '.'
rng = np.random.default_rng(1995)

def octave(cells):
    g = rng.random((cells[1] + 1, cells[0] + 1)).astype(np.float32)
    return np.asarray(Image.fromarray(g).resize((W, H), Image.BICUBIC))

field = sum(octave((3 * 2**i, 2 * 2**i)) / 2**i for i in range(6))
field = (field - field.min()) / (field.max() - field.min())
cloud = np.clip((field - 0.5) / 0.28, 0, 1) ** 1.4          # soft-edged puffs
y = np.linspace(0, 1, H)[:, None, None]

def save(name, sky_top, sky_bot, puff, alpha):
    sky = np.array(sky_top) * (1 - y) + np.array(sky_bot) * y
    img = sky * (1 - cloud[..., None] * alpha) + np.array(puff) * cloud[..., None] * alpha
    im = Image.fromarray(np.clip(img, 0, 255).astype(np.uint8))
    im.save(os.path.join(out, name + '.png'))
    im.save(os.path.join(out, name + '.webp'), quality=80, method=6)
    im.save(os.path.join(out, name + '.jpg'), quality=82, optimize=True, progressive=True)

save('retro-light', (58, 110, 200), (120, 168, 228), (255, 255, 255), 0.95)
save('retro-dark', (0, 0, 0), (6, 6, 10), (44, 44, 52), 0.85)
