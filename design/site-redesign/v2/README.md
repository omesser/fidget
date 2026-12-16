# Site redesign K3 (v2): mock for #2386

K3 answers Architect's review on [#2386](https://github.com/omesser/fidget/issues/2386#issuecomment-7787042732). It isn't a standalone HTML mock. `src/make-k3.py` transforms the **real generated landing page** (`scripts/assemble-site.sh` output), so every live section, slot and script stays in place. The only structural changes are the `{{cast}}` → hero picker swap and the window chrome.

## Preview

```sh
design/site-redesign/v2/preview.sh            # builds into /tmp/fidget-k3-site
open "/tmp/fidget-k3-site/k3.html?era=retro&theme=dark"
```

`?era=modern|retro` and `?theme=light|dark` override the stored choice and are never saved. `?sel=N` picks the centred character. `k3.html` in this folder is a built snapshot for diffing; asset paths only resolve inside a built `_site`.

## Renders

| | |
|---|---|
| Hero 1440×900 | [Modern light](hero-ml.jpg) · [Modern dark](hero-md.jpg) · [Retro light](hero-rl.jpg) · [Retro dark](hero-rd.jpg) |
| Full page 1440 | [Modern light](full-ml.jpg) · [Retro light](full-rl.jpg) |
| Full page 390 | [Modern light](m390-ml.jpg) · [Retro dark](m390-rd.jpg) |
| Picker | [picker.gif](picker.gif): real published idle frames, 1:1 |

## What maps to what in the real change

- `src/head.js.html`: no-flash script, first thing in `<head>` of `landing.html`. It sets `data-era` and `data-theme` from localStorage (`fidget.era`, `fidget.theme`). Era defaults to Modern; theme defaults to `prefers-color-scheme`.
- `src/k3.css`: one token block per combo (existing token names plus `--font`, `--mono`, `--focus`, `--wall`, bevel tokens), then the window chrome. System font stacks only.
- `src/body.js.html`: toggle wiring (in `landing.html` only; `site-nav` untouched) and the picker (listbox, `role=option`, `aria-activedescendant`, ←/→/Home/End, wrap).
- Picker data: `make-k3.py` builds the options from the page's `play-data` JSON, which is `read_cast()` output: published idle frames, declared size, face box, first `said()` line. In the real change this becomes a `{{picker}}` slot in `make-landing-page.py`. `assets-trim` isn't used.
- Scale is integer only. For the centre, each character gets the integer k that brings its **face-box** height closest to 200px, as long as k × face fits the stage (≤ 261×250 on desktop). That gives Buddy Bot 3×, Timber Wolf 2× and the rest 2×, so centre face heights land between 176 and 246px. Neighbours are 1×. Stage height is fixed to the tallest possible centre, so browsing never shifts the layout.
- Centre default: Buddy Bot. Picker option names are visually hidden with JS on, so screen readers still read them.
- Reduced motion turns off the picker slide and smooth scroll.

## Wallpapers (`walls/`): ours, CC0

All four are ours, dedicated to the public domain (CC0 1.0). No Apple or Microsoft art.

| File | Source | WebP | JPEG |
|---|---|---|---|
| modern-light | `modern-light.svg` (hand-made), rendered at 1920×1200 | 20 KB | 45 KB |
| modern-dark | `modern-dark.svg`, 1920×1200 | 24 KB | 48 KB |
| retro-light | `gen-clouds.py` (numpy fBm, seed 1995), 960×600 | 8 KB | 22 KB |
| retro-dark | `gen-clouds.py`, 960×600 | 3 KB | 10 KB |

CSS loads them with `image-set()`: WebP first, JPEG fallback. No AVIF.

## Checks run

- Impeccable detector (`--no-advisory`): clean in all 4 combos.
- Text contrast: every text node passes WCAG AA against its own opaque background in all 4 combos. No text sits directly on a wallpaper.
- Focus ring (`--focus` per combo): Modern light #4b3fa8 on #f6f3ee (7.6:1). Modern dark #c9c0ff on #1c1b24 (11:1). Retro light #000 on #c0c0c0 (12.6:1). Retro dark #fff on #000 (21:1).
- 390px: no horizontal overflow (scrollWidth 390).
