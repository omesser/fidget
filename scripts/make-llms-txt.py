#!/usr/bin/env python3
"""Build the site's llms.txt from README.md, for AI answer engines.

    python3 scripts/make-llms-txt.py --out _site
    python3 scripts/make-llms-txt.py --self-check

A Generated file under ADR-0011, in the llmstxt.org format. The Harness list and
the FAQ, each answer's whole first paragraph, are read from README.md, so they
follow it. The rest is fixed copy whose claims must each be a phrase both it and
README.md say, and whose links must each
resolve: a site page to a file in `<out>`, a repository link to a file and, with
an anchor, to one of that file's headings. Words the public copy avoids, a
version number or a count of characters fail the build.

Pure standard library.
"""

import argparse
import importlib.util
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
README = ROOT / "README.md"
FILE = "llms.txt"
SITE = "https://omesser.github.io/fidget/"
REPO = "https://github.com/omesser/fidget"
BLOB = f"{REPO}/blob/main/"
README_URL = f"{BLOB}README.md"

_spec = importlib.util.spec_from_file_location("landing", ROOT / "scripts" / "make-landing-page.py")
landing = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(landing)
Malformed = landing.Malformed

HEADER = """# Fidget

> Fidget is a desktop pet you can poke, throw, or possess and drive like a platformer game on your desktop, and that talks with you in character through the AI agent you already use. It is free and open source (MIT), for macOS, Windows, and Linux.

The AI part is optional. Without it, the pet still walks, naps, perches on windows, and reacts when you poke or throw it. With it, the pet chats in its character's voice and can do real work on your machine through your agent.

Each character has its own sprites, animations, and personality, and you can edit one or make your own. Fidget connects to agents over ACP. Supported agents, by command: {harnesses}.

Fidget never takes screenshots or reads screen pixels. With your permission, it reads window titles and app names so its chatter fits what you are doing.
"""

# What the fixed copy claims, each a phrase both it and README.md must say.
CLAIMS = ("poke", "throw", "possess", "like a platform", "macOS", "Windows", "Linux",
          "never takes screenshots", "window titles and app names", "ACP", "walks, naps",
          "Homebrew", "AppImage", "Pets Codex", "Shimeji Shop")

BANNED = re.compile(
    r"keeps you company|\bhire\b|competitor|customer|pricing|revenue|monetiz"
    r"|\bv?\d+\.\d+\.\d+\b|\b\d+\s+(?:characters|pets)\b",
    re.I,
)

# The FAQ section goes between Docs and Optional, filled from README.md.
SECTIONS = [
    ("Website", [
        ("Home", SITE, "What Fidget is, how it works, the characters, downloads, and the FAQ."),
        ("Character gallery", f"{SITE}characters.html", "The characters that ship with Fidget, with their animations."),
        ("Fidget Cues", f"{SITE}cues.html", "Try the pet's gestures in your browser."),
    ]),
    ("Download", [
        ("Latest release", f"{REPO}/releases/latest",
         "Builds for macOS (Apple Silicon), Windows (x86_64), and Linux (x86_64, AppImage and .deb)."),
        ("itch.io", "https://omesser.itch.io/fidget", "The same builds on itch.io."),
        ("Install steps", f"{README_URL}#get-it",
         "Homebrew, first-run warnings on unsigned builds, and building from source."),
    ]),
    ("Docs", [
        ("GitHub repository", REPO, "Source code, issues, and releases."),
        ("README", README_URL,
         "The full guide to features, characters, gestures, possession, chat, agent setup, and platform support."),
        ("Harness support", f"{README_URL}#harness-support", "Which AI agents Fidget connects to, and what each one supports."),
        ("Platform support", f"{README_URL}#platform-support", "What works on each OS."),
        ("Alternatives", f"{BLOB}docs/research/alternatives.md",
         "A feature comparison of Fidget with other desktop pet projects."),
    ]),
    ("Optional", [
        ("Design pages", f"{SITE}design.html", "Index of the site's design proposals and generated pages."),
        ("Character packages", f"{BLOB}docs/DEVELOPMENT.md#character-packages",
         "The character format, for editing a character or making a new one."),
        ("Importing pets", f"{BLOB}docs/DEVELOPMENT.md#importing-pets",
         "Bring in pets from the Pets Codex and Shimeji Shop galleries."),
        ("Glossary", f"{BLOB}GLOSSARY.md", "The project's vocabulary."),
        ("License", f"{BLOB}LICENSE", "MIT."),
    ]),
]


def slug(heading):
    """GitHub's anchor for a Markdown heading."""
    return re.sub(r"[^\w\- ]", "", heading.strip().lower()).replace(" ", "-")


def plain(markdown):
    return re.sub(r"[`*]", "", re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", markdown))


# A whole first paragraph: a cut answer reads as the opposite of the README,
# as "never clicks or types" does without "the agent you attach can still".
def faq_section(faq):
    return ("FAQ", [(question, f"{README_URL}#{slug(question)}", plain(answer[0]).strip())
                    for question, answer in faq])


def render(readme, claims=CLAIMS):
    fixed = (HEADER + "".join(about for _, links in SECTIONS for _, _, about in links)).lower()
    for claim in claims:
        if claim.lower() not in fixed:
            raise Malformed(f"llms.txt no longer says {claim!r}, so CLAIMS checks nothing")
        if claim.lower() not in readme.lower():
            raise Malformed(f"README.md no longer says {claim!r}, which llms.txt claims")
    words = landing.read_readme(readme)
    sections = SECTIONS[:-1] + [faq_section(words["faq"])] + SECTIONS[-1:]
    lines = [HEADER.format(harnesses=", ".join(f"`{name}`" for name in words["harnesses"]))]
    for heading, links in sections:
        lines.append(f"## {heading}\n")
        lines.extend(f"- [{title}]({url}): {about}" for title, url, about in links)
        lines.append("")
    text = "\n".join(lines).rstrip("\n") + "\n"
    banned = BANNED.search(text)
    if banned:
        raise Malformed(f"llms.txt says {banned.group(0)!r}, which its public copy avoids")
    return text


def check_links(text, out=None):
    """Every repository link resolves in this checkout, and with `out`, every site page."""
    if not (ROOT / "LICENSE").read_text(encoding="utf-8").startswith("MIT License"):
        raise Malformed("LICENSE is no longer MIT, which llms.txt claims")
    for url in re.findall(r"\]\((\S+?)\)", text):
        if url.startswith(BLOB):
            path, _, anchor = url[len(BLOB):].partition("#")
            if not (ROOT / path).is_file():
                raise Malformed(f"llms.txt links {path}, which the repository lacks")
            if anchor:
                headings = re.findall(r"^#{1,6} (.+)$", (ROOT / path).read_text(encoding="utf-8"), re.M)
                if anchor not in {slug(h) for h in headings}:
                    raise Malformed(f"llms.txt links {path}#{anchor}, which has no such heading")
        elif url.startswith(SITE) and out is not None:
            page = url[len(SITE):] or "index.html"
            if not (out / page).is_file():
                raise Malformed(f"llms.txt links {url}, which the site lacks")


def self_check():
    readme = README.read_text(encoding="utf-8")
    text = render(readme)
    check_links(text)

    def fails(build):
        try:
            build()
        except Malformed as caught:
            return str(caught)
        return None

    assert slug("Do I need an AI account?") == "do-i-need-an-ai-account"
    assert "README.md no longer says" in (fails(lambda: render(readme.replace("never takes screenshots", "x")))
                                          or ""), "a README that dropped a claim built llms.txt"
    assert "llms.txt no longer says" in (fails(lambda: render(readme, CLAIMS + ("rubber chicken",))) or ""), \
        "a claim the copy does not make passed"
    assert "public copy" in (fails(lambda: render(readme.replace("### Does it work offline?",
                                                                 "### Does it work for a customer?"))) or ""), \
        "a banned word reached llms.txt"
    assert "public copy" in (fails(lambda: render(readme.replace("### Does it work offline?",
                                                                 "### Does v1.2.3 work offline?"))) or ""), \
        "a version number reached llms.txt"
    assert "lacks" in (fails(lambda: check_links(f"[x]({BLOB}docs/nope.md)")) or ""), "a dead repo link passed"
    assert "no such heading" in (fails(lambda: check_links(f"[x]({README_URL}#nope)")) or ""), "a dead anchor passed"
    assert "site lacks" in (fails(lambda: check_links(f"[x]({SITE}nope.html)", ROOT)) or ""), "a dead page passed"
    print(f"self-check: {len(re.findall(r'^- ', text, re.M))} links, checks passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=pathlib.Path, default=ROOT / "_site",
                        help=f"the assembled site to write {FILE} into")
    parser.add_argument("--self-check", action="store_true", help="run the generator's own checks and exit")
    arguments = parser.parse_args()

    if arguments.self_check:
        self_check()
        return
    try:
        text = render(README.read_text(encoding="utf-8"))
        check_links(text, arguments.out)
    except Malformed as broken:
        sys.exit(f"llms.txt: {broken}")
    (arguments.out / FILE).write_text(text, encoding="utf-8")
    print(f"{arguments.out / FILE}: generated from README.md")


if __name__ == "__main__":
    main()
