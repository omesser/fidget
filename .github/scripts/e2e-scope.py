#!/usr/bin/env python3
"""Which e2e leaves a pull request's changes call for, on one platform.

Usage:
  e2e-scope.py <windows|linux|macos> < changed-paths

Prints `run=` and `scenarios=` lines for $GITHUB_OUTPUT; an empty
`scenarios` with `run=true` means every leaf.
"""

import os
import re
import sys

SUFFIX = {"windows": ".win.ps1", "linux": ".x11.sh", "macos": ".macos.sh"}
CI = "scripts/scenarios/ci/"
HELPERS = "scripts/scenarios/helpers/"


def mentions(text, name):
    # Whole names only: `test-possession-card-shots.ps1` does not mention
    # `possession-card-shots.ps1`.
    return re.search(rf"(?<![\w.-]){re.escape(name)}(?![\w-])", text, re.ASCII) is not None


def files(folder):
    if not os.path.isdir(folder):
        return []
    return [folder + name for name in sorted(os.listdir(folder)) if os.path.isfile(folder + name)]


def text_of(path):
    # A stray byte must not fail the scope step.
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read()


def main():
    if len(sys.argv) != 2 or sys.argv[1] not in SUFFIX:
        return f"usage: e2e-scope.py <{'|'.join(SUFFIX)}> < changed-paths"
    suffix = SUFFIX[sys.argv[1]]
    changed = [line for line in sys.stdin.read().splitlines() if line]

    # A deleted leaf is in the list too, and has nothing to run.
    leaves = [
        path[len(CI) : -len(suffix)]
        for path in changed
        if path.startswith(CI) and path.endswith(suffix) and os.path.exists(path)
    ]

    # Leaves load helpers, and tools such as `scripts/ax-settings.swift` too.
    candidates = files(HELPERS) + files("scripts/")

    # What this platform's leaves load, and what those files load in turn.
    sources = [text_of(path) for path in files(CI) if path.endswith(suffix)]
    loaded = set()
    grew = True
    while grew:
        grew = False
        for path in candidates:
            name = os.path.basename(path)
            if path not in loaded and any(mentions(text, name) for text in sources):
                loaded.add(path)
                sources.append(text_of(path))
                grew = True

    # A loaded file can change what any leaf that loads it does, so it runs them all.
    if any(path in loaded for path in changed):
        print("run=true\nscenarios=")
    else:
        print(f"run={'true' if leaves else 'false'}\nscenarios={' '.join(leaves)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
