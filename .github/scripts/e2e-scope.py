#!/usr/bin/env python3
"""Which e2e leaves to run, on which platforms, as a GitHub Actions matrix.

`changed` picks the leaves a pull request's paths call for; `run` takes the
platform and leaf names a label or a dispatch gives. Prints `run=` and
`matrix=` lines for $GITHUB_OUTPUT. Each matrix entry is one platform; an
empty `scenarios` means every leaf.
"""

import argparse
import json
import os
import re
import sys

# Platform: the suffix of its leaves, and the runner they need.
PLATFORMS = {
    "linux": (".x11.sh", "ubuntu-latest"),
    "macos": (".macos.sh", "macos-latest"),
    "windows": (".win.ps1", "windows-latest"),
}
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


def scenarios_for(suffix, changed):
    """The leaf names to run on one platform, "" for every leaf, or None for none."""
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
        return ""
    return " ".join(leaves) if leaves else None


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("changed", help="read a pull request's changed paths from stdin")
    run = commands.add_parser("run", help="run a platform's leaves")
    run.add_argument("platform", choices=PLATFORMS)
    run.add_argument("scenarios", nargs="?", default="", help="space-separated leaf names; empty runs them all")
    args = parser.parse_args()

    if args.command == "changed":
        changed = [line for line in sys.stdin.read().splitlines() if line]
        picked = {name: scenarios_for(suffix, changed) for name, (suffix, _) in PLATFORMS.items()}
    else:
        picked = {args.platform: " ".join(args.scenarios.split())}

    matrix = [
        {"platform": name, "os": PLATFORMS[name][1], "scenarios": scenarios}
        for name, scenarios in picked.items()
        if scenarios is not None
    ]
    print(f"run={'true' if matrix else 'false'}")
    print(f"matrix={json.dumps(matrix)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
