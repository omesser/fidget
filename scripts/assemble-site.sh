#!/usr/bin/env bash
# Assembles the Pages site. pages.yml and tests/landing-page.test.js both run it.
# RELEASE_JSON is `gh release view --json tagName,assets,body`; when it is empty,
# downloads link /releases/latest and the What's new strip is absent.
set -euo pipefail
cd "$(dirname "$0")/.."

site=${1:?usage: assemble-site.sh OUT_DIR RELEASE_JSON}
release=${2:?usage: assemble-site.sh OUT_DIR RELEASE_JSON}

mkdir -p "$site"
cp website/design.html "$site/design.html"
cp website/cues.html "$site/cues.html"
cp website/bubble.html "$site/bubble.html"
cp website/chat.html "$site/chat.html"
cp website/chat-mockups.html "$site/chat-mockups.html"
cp website/window-titles-hint.html "$site/window-titles-hint.html"
cp src/cue.js "$site/cue.js"
cp src/cue-possess.css "$site/cue-possess.css"
cp website/playground.js "$site/playground.js"
cp website/walker.js "$site/walker.js"
cp website/site-look.css "$site/site-look.css"
cp website/site-look.js "$site/site-look.js"
cp src/bubble.js "$site/bubble.js"
python3 scripts/make-character-gallery.py --self-check
python3 scripts/make-character-gallery.py --out "$site"
python3 scripts/make-expression-page.py --self-check
python3 scripts/make-expression-page.py --out "$site"
# Must run last: it gives each published page the site header.
python3 scripts/make-landing-page.py --self-check
python3 scripts/make-landing-page.py --out "$site" --release "$release"
python3 scripts/stamp-site-shell.py --self-check
python3 scripts/stamp-site-shell.py --out "$site"
# After the pages: it fails on a link to a page $site lacks.
python3 scripts/make-llms-txt.py --self-check
python3 scripts/make-llms-txt.py --out "$site"
cp src-tauri/icons/icon.png "$site/icon.png"
cp website/fidget-icon-128.png "$site/fidget-icon-128.png"
cp website/fidget-icon-xmas.png "$site/fidget-icon-xmas.png"
mkdir -p "$site/nav-xmas"
cp website/nav-xmas/modern-light.webp "$site/nav-xmas/modern-light.webp"
cp website/nav-xmas/modern-light.jpg "$site/nav-xmas/modern-light.jpg"
cp website/nav-xmas/modern-dark.webp "$site/nav-xmas/modern-dark.webp"
cp website/nav-xmas/modern-dark.jpg "$site/nav-xmas/modern-dark.jpg"
cp website/nav-xmas/retro-light.webp "$site/nav-xmas/retro-light.webp"
cp website/nav-xmas/retro-light.jpg "$site/nav-xmas/retro-light.jpg"
cp website/nav-xmas/retro-dark.webp "$site/nav-xmas/retro-dark.webp"
cp website/nav-xmas/retro-dark.jpg "$site/nav-xmas/retro-dark.jpg"
cp website/fidget-tray-32.png "$site/fidget-tray-32.png"
cp website/hero-banner-desktop.webp "$site/hero-banner-desktop.webp"
cp website/hero-banner-desktop.jpg "$site/hero-banner-desktop.jpg"
cp website/hero-banner-mobile.webp "$site/hero-banner-mobile.webp"
cp website/hero-banner-mobile.jpg "$site/hero-banner-mobile.jpg"
cp website/hero-banner-xmas-desktop.webp "$site/hero-banner-xmas-desktop.webp"
cp website/hero-banner-xmas-desktop.jpg "$site/hero-banner-xmas-desktop.jpg"
cp website/hero-banner-xmas-mobile.webp "$site/hero-banner-xmas-mobile.webp"
cp website/hero-banner-xmas-mobile.jpg "$site/hero-banner-xmas-mobile.jpg"
cp website/hero-banner-xmas-desktop.mp4 "$site/hero-banner-xmas-desktop.mp4"
cp website/hero-banner-xmas-mobile.mp4 "$site/hero-banner-xmas-mobile.mp4"
mkdir -p "$site/walls"
cp website/walls/modern-light.webp "$site/walls/modern-light.webp"
cp website/walls/modern-light.jpg "$site/walls/modern-light.jpg"
cp website/walls/modern-dark.webp "$site/walls/modern-dark.webp"
cp website/walls/modern-dark.jpg "$site/walls/modern-dark.jpg"
cp website/walls/retro-light.webp "$site/walls/retro-light.webp"
cp website/walls/retro-light.jpg "$site/walls/retro-light.jpg"
cp website/walls/retro-dark.webp "$site/walls/retro-dark.webp"
cp website/walls/retro-dark.jpg "$site/walls/retro-dark.jpg"
cp docs/readme/buddy-bot-possess.gif "$site/buddy-bot-possess.gif"
cp docs/readme/possession-bindings.png "$site/possession-bindings.png"
cp website/buddy-bot-possess-poster.png "$site/buddy-bot-possess-poster.png"
