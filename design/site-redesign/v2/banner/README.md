# Hero banner variants on K3 (for Oded's banner decision, #2386)

Both variants reuse the live banner \`<picture>\` from \`landing.html\` unchanged (desktop 1600×533, mobile 960×533 at ≤760px). Everything else is current K3.

- **B1, banner above:** the banner sits above the desktop, framed as its own window with a title bar, at its full live aspect ratio.
- **B2, banner in header:** the banner sits inside the main "Fidget" window, under its title bar, at the window's width.

Preview: run \`../preview.sh /tmp/_site\`, then \`python3 make-banner.py /tmp/_site/k3.html /tmp/_site/index.html /tmp/bn-out\`, and copy \`b1.html\` and \`b2.html\` into \`/tmp/_site/\` (their asset paths are relative to the site root).

| | K3 (no banner) | B1 | B2 |
|---|---|---|---|
| Desktop 1440×900, Modern light | [png](k3-desktop-1440.png) | [png](b1-desktop-1440.png) | [png](b2-desktop-1440.png) |
| Phone 390 full page, Modern light | [png](k3-phone-390.png) | [png](b1-phone-390.png) | [png](b2-phone-390.png) |

Side by side: [desktop](compare-desktop.png) · [phone](compare-phone.png)
