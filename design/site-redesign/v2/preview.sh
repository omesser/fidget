#!/usr/bin/env bash
# Builds the real Pages site, then layers the K3 mock on top as k3.html.
# usage: design/site-redesign/v2/preview.sh [OUT_DIR]   (needs gh, python3)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
out=${1:-/tmp/fidget-k3-site}
gh release view --repo omesser/fidget --json tagName,assets,body > "$out.release.json" 2>/dev/null || : > "$out.release.json"
(cd "$repo" && scripts/assemble-site.sh "$out" "$out.release.json")
mkdir -p "$out/k3-walls"
cp "$here"/walls/*.webp "$here"/walls/*.jpg "$out/k3-walls/"
python3 "$here/src/make-k3.py" "$out/index.html" "$out/k3.html"
echo "open $out/k3.html  (?era=retro&theme=dark)"
