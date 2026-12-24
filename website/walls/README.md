# Landing page wallpapers

The four desktop wallpapers behind the landing page's windows, one per look (#2386).
`scripts/assemble-site.sh` publishes the WebP and JPEG files to `_site/walls/`; the CSS loads one
through `image-set()`, WebP first, and only the active look's.

They are ours, made for Fidget by Designer, and dedicated to the public domain under
[CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/). No Apple or Microsoft art is used.

| Look | Files | Source |
|---|---|---|
| Modern light | `modern-light.webp`, `modern-light.jpg` (1920×1200) | `modern-light.svg`, drawn by hand |
| Modern dark | `modern-dark.webp`, `modern-dark.jpg` (1920×1200) | `modern-dark.svg`, drawn by hand |
| Retro light (clouds) | `retro-light.webp`, `retro-light.jpg` (960×600) | `gen-clouds.py` (numpy fBm, seed 1995) |
| Retro dark | `retro-dark.webp`, `retro-dark.jpg` (960×600) | `gen-clouds.py` |

To rebuild the Retro pair: `python3 website/walls/gen-clouds.py website/walls` (needs numpy and Pillow).
