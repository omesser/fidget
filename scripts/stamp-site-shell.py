#!/usr/bin/env python3
"""Stamp the shared desktop look shell onto every published HTML page.

Single idempotent HTML-parser pass run by scripts/assemble-site.sh so all 9
published pages share:
  1. The inline <head> look init script before any CSS (zero FOUC, try/catch).
  2. Relative links to site-look.css and site-look.js.
  3. A desktop window wrapper (.site-shell > .k3-win.site-page-win) on every
     secondary page, titled from its <title>.

Verifies each page has a single <html>, <head>, and <body>.
"""

import argparse
import html
from html.parser import HTMLParser
from pathlib import Path
import sys
import tempfile

HEAD_INIT = """<script data-fidget-look-init>
  // Set data-era and data-theme before any CSS paints (#2386).
  function fidgetLook() {
    var root = document.documentElement, query = new URLSearchParams(location.search), saved = {};
    try { saved = { era: localStorage.getItem("fidget.era"), theme: localStorage.getItem("fidget.theme") }; } catch (e) {}
    var era = query.get("era") || saved.era || "modern";
    var theme = query.get("theme") || saved.theme || (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light");
    root.dataset.era = era === "retro" ? "retro" : "modern";
    root.dataset.theme = theme === "dark" ? "dark" : "light";
    root.style.colorScheme = root.dataset.theme;
  }
  fidgetLook();
</script>"""

LOOK_CSS_TAG = '<link rel="stylesheet" href="site-look.css">'
LOOK_JS_TAG = '<script src="site-look.js" defer></script>'


class Malformed(Exception):
    pass


class PageLocator(HTMLParser):
    """Locate key structural spans using stdlib HTMLParser (no regex HTML mangling)."""

    def __init__(self, text):
        super().__init__(convert_charrefs=False)
        self.text = text
        self.line_starts = [0]
        pos = 0
        for line in text.splitlines(keepends=True):
            pos += len(line)
            self.line_starts.append(pos)
        self.html_count = 0
        self.head_count = 0
        self.body_count = 0
        self.head_open_end = None
        self.head_close_start = None
        self.counter_start = None
        self.body_open_end = None
        self.body_close_start = None
        self.in_title = False
        self.title_parts = []
        self.has_init = False
        self.has_look_css = False
        self.has_look_js = False
        self.has_shell = False
        self.nav_depth = 0
        self.nav_close_end = None
        self.in_body = False
        self.body_depth = 0
        self.top_scripts = []  # (start, end) of direct-child <script> in <body>
        self._cur_script_start = None

    def _offset(self):
        line, col = self.getpos()
        return self.line_starts[line - 1] + col

    def _end_offset(self, start):
        idx = self.text.find(">", start)
        return idx + 1 if idx != -1 else start

    def handle_starttag(self, tag, attrs):
        t = tag.lower()
        attr_map = {k.lower(): (v or "") for k, v in attrs}
        start = self._offset()
        raw = self.get_starttag_text() or ""
        end = start + len(raw)

        if t == "html":
            self.html_count += 1
        elif t == "head":
            self.head_count += 1
            self.head_open_end = end
        elif t == "body":
            self.body_count += 1
            self.body_open_end = end
            self.in_body = True
            self.body_depth = 0
        elif t == "title":
            self.in_title = True
        elif t == "script":
            if "data-fidget-look-init" in attr_map:
                self.has_init = True
            if attr_map.get("src") == "site-look.js":
                self.has_look_js = True
            if "data-goatcounter" in attr_map and self.head_close_start is None:
                self.counter_start = start
            if self.in_body and self.body_depth == 0:
                self._cur_script_start = start
        elif t == "link" and attr_map.get("href") == "site-look.css":
            self.has_look_css = True
        elif t == "div" and "site-shell" in attr_map.get("class", "").split():
            self.has_shell = True

        if self.in_body and t != "body":
            if t == "header" and "site-nav" in attr_map.get("class", "").split() and self.nav_close_end is None:
                self.nav_depth = 1
            elif self.nav_depth > 0 and t == "header":
                self.nav_depth += 1
            if t not in ("area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"):
                self.body_depth += 1

    def handle_endtag(self, tag):
        t = tag.lower()
        start = self._offset()
        end = self._end_offset(start)
        if t == "head" and self.head_close_start is None:
            self.head_close_start = start
        elif t == "title":
            self.in_title = False
        elif t == "body":
            self.body_close_start = start
            self.in_body = False
        elif self.in_body:
            if self.body_depth > 0:
                self.body_depth -= 1
            if t == "script" and self.body_depth == 0 and self._cur_script_start is not None:
                self.top_scripts.append((self._cur_script_start, end))
                self._cur_script_start = None
            if self.nav_depth > 0 and t == "header":
                self.nav_depth -= 1
                if self.nav_depth == 0:
                    self.nav_close_end = end

    def handle_data(self, data):
        if self.in_title:
            self.title_parts.append(data)


def stamp_page(text, name, wrap_body):
    loc = PageLocator(text)
    loc.feed(text)
    loc.close()

    if loc.html_count != 1 or loc.head_count != 1 or loc.body_count != 1:
        raise Malformed(
            f"{name}: expected 1 <html>/<head>/<body>, got {loc.html_count}/{loc.head_count}/{loc.body_count}"
        )
    if loc.head_open_end is None or loc.head_close_start is None or loc.body_open_end is None or loc.body_close_start is None:
        raise Malformed(f"{name}: missing <head> or <body> tag pair")

    # Apply edits from back to front so earlier offsets stay valid.
    edits = []  # list of (start, end, replacement)

    if not loc.has_look_js:
        edits.append((loc.body_close_start, loc.body_close_start, f"{LOOK_JS_TAG}\n"))

    if wrap_body and not loc.has_shell:
        content_start = loc.nav_close_end if loc.nav_close_end is not None else loc.body_open_end
        # Keep trailing direct-child <script> tags outside the visual window body.
        content_end = loc.body_close_start
        for s_start, s_end in reversed(loc.top_scripts):
            if text[s_end:content_end].strip() == "":
                content_end = s_start
            else:
                break
        title = html.escape("".join(loc.title_parts).strip() or "Fidget")
        inner = text[content_start:content_end]
        wrapped = (
            '\n<div class="site-shell">\n'
            '  <div class="k3-win site-page-win">\n'
            f'    <div class="k3-tb" aria-hidden="true"><span class="k3-dots"><i></i><i></i><i></i></span>'
            f'<span class="t">{title}</span><span class="k3-caps"><i>_</i><i>□</i><i>×</i></span></div>\n'
            '    <div class="site-page-body">'
            f'{inner}'
            '    </div>\n'
            '  </div>\n'
            '</div>\n'
        )
        edits.append((content_start, content_end, wrapped))

    if not loc.has_look_css:
        css_at = loc.counter_start if loc.counter_start is not None else loc.head_close_start
        edits.append((css_at, css_at, f"{LOOK_CSS_TAG}\n"))

    if not loc.has_init:
        edits.append((loc.head_open_end, loc.head_open_end, f"\n{HEAD_INIT}"))

    for start, end, repl in sorted(edits, key=lambda e: (e[0], e[1]), reverse=True):
        text = text[:start] + repl + text[end:]
    return text


def stamp_site(out_dir):
    out = Path(out_dir)
    for page in sorted(out.glob("*.html")):
        original = page.read_text(encoding="utf-8")
        updated = stamp_page(original, page.name, wrap_body=(page.name != "index.html"))
        if updated != original:
            page.write_text(updated, encoding="utf-8")


def self_check():
    with tempfile.TemporaryDirectory() as tmp:
        d = Path(tmp)
        sample = (
            '<!doctype html><html lang="en"><head><title>Sample</title>'
            '<style>body{margin:0}</style></head>'
            '<body><header class="site-nav"><nav></nav></header><main><h1>Hi</h1></main>'
            '<script>console.log(1)</script></body></html>'
        )
        landing = (
            '<!doctype html><html lang="en"><head>'
            f'{HEAD_INIT}<title>Fidget</title>{LOOK_CSS_TAG}</head>'
            f'<body><header class="site-nav"><nav></nav></header><div class="k3-desk"></div>{LOOK_JS_TAG}</body></html>'
        )
        (d / "sample.html").write_text(sample, encoding="utf-8")
        (d / "index.html").write_text(landing, encoding="utf-8")
        stamp_site(d)
        first_sample = (d / "sample.html").read_text(encoding="utf-8")
        first_landing = (d / "index.html").read_text(encoding="utf-8")
        assert first_sample.index("data-fidget-look-init") < first_sample.index("<style>"), "init must precede CSS"
        assert LOOK_CSS_TAG in first_sample and LOOK_JS_TAG in first_sample
        assert 'class="site-shell"' in first_sample and '<span class="t">Sample</span>' in first_sample
        assert first_sample.index("</div>\n</div>") < first_sample.index("<script>console.log(1)</script>")
        assert first_landing == landing, "index.html should stay untouched when already stamped"
        # Idempotency check
        stamp_site(d)
        assert (d / "sample.html").read_text(encoding="utf-8") == first_sample, "not idempotent"
        assert (d / "index.html").read_text(encoding="utf-8") == first_landing, "index not idempotent"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path)
    parser.add_argument("--self-check", action="store_true")
    args = parser.parse_args()
    if args.self_check:
        self_check()
        return
    if not args.out:
        sys.exit("usage: stamp-site-shell.py --out DIR | --self-check")
    try:
        stamp_site(args.out)
    except Malformed as err:
        sys.exit(f"stamp-site-shell: {err}")


if __name__ == "__main__":
    main()
