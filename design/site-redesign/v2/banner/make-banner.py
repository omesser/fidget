#!/usr/bin/env python3
"""Banner variants on top of K3. usage: make-banner.py K3_HTML INDEX_HTML OUT_DIR"""
import re, sys, os
k3, idx, out = sys.argv[1:4]
h = open(k3, encoding='utf-8').read()
src = open(idx, encoding='utf-8').read()
pic = re.search(r'<picture>\s*<source media="\(max-width: 760px\)".*?</picture>', src, re.S).group(0)
os.makedirs(out, exist_ok=True)

CSS = '''<style>
/* Banner variants (mock). The live <picture> is reused unchanged; only placement and framing differ. */
.hero-banner{display:block}
/* B1: the banner above the desktop, framed as its own window with a title bar. */
.b1-wrap{max-width:84rem;margin:0 auto;padding:1.25rem 2rem 0}
.b1-win{border-radius:var(--r);overflow:hidden;box-shadow:var(--shadow);background:var(--win)}
.b1-win .hero-banner{width:100%;height:auto;border-radius:0}
:root[data-era="retro"] .b1-win{border-radius:0;box-shadow:inset -1px -1px 0 var(--bv-dk),inset 1px 1px 0 var(--bv-hi),inset -2px -2px 0 var(--bv-sh),inset 2px 2px 0 var(--bv-face,var(--paper))}
.b1-wrap + .k3-desk .k3-hero{margin-top:4.6rem}
/* B2: the banner as the main window's header, under its title bar. */
.b2-head .hero-banner{width:100%;height:auto;border-radius:0;border-bottom:1px solid var(--line)}
:root[data-era="retro"] .b2-head .hero-banner{border-bottom:0}
@media (max-width:760px){
  .b1-wrap{padding:.75rem .75rem 0}
  .b1-wrap + .k3-desk .k3-hero{margin-top:6.5rem}
}
</style>
'''
def tb(title):
    return ('<div class="k3-tb" aria-hidden="true"><span class="k3-dots"><i></i><i></i><i></i></span>'
            '<span class="t">' + title + '</span><span class="k3-caps"><i>_</i><i>□</i><i>×</i></span></div>')

def finish(s, name):
    s = s.replace('</head>', CSS + '</head>', 1)
    s = s.replace('<title>Fidget · K3 redesign mock</title>', f'<title>Fidget · K3 {name}</title>', 1)
    open(os.path.join(out, name + '.html'), 'w', encoding='utf-8').write(s)

# B1
b1 = h.replace('<div class="k3-desk">', f'<div class="b1-wrap"><div class="k3-win b1-win">{tb("Fidget, a desktop pet")}{pic}</div></div>\n<div class="k3-desk">', 1)
assert 'b1-wrap' in b1
finish(b1, 'b1')

# B2
anchor = '<div class="k3-win k3-main">' + tb("Fidget")
assert anchor in h
b2 = h.replace(anchor, anchor + f'<div class="b2-head">{pic}</div>', 1)
finish(b2, 'b2')
print('ok', pic[:80])
