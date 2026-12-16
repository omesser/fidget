
import re, json, html, sys
src, out = sys.argv[1], sys.argv[2]
h = open(src, encoding='utf-8').read()
import os
HERE = os.path.dirname(os.path.abspath(__file__))
css = open(os.path.join(HERE, 'k3.css'), encoding='utf-8').read()
headjs = open(os.path.join(HERE, 'head.js.html'), encoding='utf-8').read()
bodyjs = open(os.path.join(HERE, 'body.js.html'), encoding='utf-8').read()
def must(cond, what):
    if not cond: raise SystemExit('transform failed: ' + what)

# 1. head: no-flash script first, redesign CSS last
h, k = re.subn(r'<head>\n', '<head>\n' + headjs + '\n', h, count=1); must(k, 'head')
h = h.replace('<title>Fidget</title>', '<title>Fidget · K3 redesign mock</title>', 1)
i = h.index('</head>'); h = h[:i] + '<style>' + css + '</style>\n' + h[i:]

def tb(title):
    return ('<div class="k3-tb" aria-hidden="true"><span class="k3-dots"><i></i><i></i><i></i></span>'
            '<span class="t">' + html.escape(title) + '</span><span class="k3-caps"><i>_</i><i>□</i><i>×</i></span></div>')

# 2. hero: pull the pieces out of the generated hero
hs = h.index('<div class="wrap">\n\n  <picture>'); he = h.index('<section id="features">', hs)  # hero end, with or without the What's new strip
hero = h[hs:he]
left = re.search(r'<div class="hero">\s*<div>(.*?)</div>\s*<div class="stage">', hero, re.S).group(1)
stage = re.search(r'(<div class="stage">.*?)\n  </div>\n', hero, re.S).group(1)
wm = re.search(r'<p class="whats-new">.*?</p>', hero, re.S)
whats = wm.group(0) if wm else ''  # absent when the release has no highlights
say = re.search(r'<div class="say" id="hero-say">.*?</div>', stage, re.S).group(0)
perched = re.search(r'<div class="perched">(.*?)</div>', stage, re.S).group(1)
stage = stage.replace(say, '').replace('<div class="perched">' + perched + '</div>', '')
perched = re.sub(r'src="characters/buddy-bot/frames/sit-0.png"', 'src="characters/buddy-bot/frames/sit-0.png" width="90" height="90"', perched)
data = json.loads(re.search(r'<script type="application/json" id="play-data">(.*?)<\/script>', h, re.S).group(1))

# 3. {{picker}}: what the generator would emit from read_cast(): published idle loop, size, face box, first said() line
cs0 = h.index('<section id="characters">')
cast_sub = re.search(r'<p class="sub">.*?</p>', h[cs0:h.index('</section>', cs0)], re.S).group(0).replace('class="sub"', 'class="sub k3-pick-sub"')
lis = []
for cid, c in data['cast'].items():
    w, hh = c['size']; f = c['face']; idle = c['loops']['idle']
    lis.append(
        f'<li role="option" id="pick-{cid}" data-id="{cid}" data-name="{html.escape(c["name"])}" '
        f'data-line="{html.escape(c["lines"][0])}" data-w="{w}" data-h="{hh}" data-face="{f[0]},{f[1]},{f[2]},{f[3]}" aria-selected="false">'
        f'<img class="{"pixel" if c["pixel"] else "smooth"}" src="{idle["frames"][0]}" width="{w}" height="{hh}" alt="" '
        f'data-frames="{html.escape(json.dumps(idle["frames"]))}" data-fps="{idle["fps"]}"><span>{html.escape(c["name"])}</span></li>')
n = len(lis)
arrow = lambda d: f'<svg viewBox="0 0 14 14" aria-hidden="true"><path d="{d}" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/></svg>'
picker = f'''<div class="k3-picker" id="characters" role="region" aria-labelledby="pick-h">
    <h2 class="sr" id="pick-h">Packaged Fidgets</h2>
    <ul class="k3-stage" role="listbox" tabindex="0" aria-label="Packaged Fidgets: pick a character (left and right arrow keys)">
      {chr(10).join(lis)}
    </ul>
    <div class="k3-dock">
      <button class="k3-arrow prev" type="button" aria-label="Previous character">{arrow("M9 2 4 7l5 5")}</button>
      <div class="k3-plate" aria-live="polite"><b><span class="nm">Cat</span><span class="ct">4 / {n}</span></b><q class="ln"></q>
        <p class="links" style="margin:0"><a class="gal" href="characters.html">See it in the gallery</a></p></div>
      <button class="k3-arrow next" type="button" aria-label="Next character">{arrow("M5 2l5 5-5 5")}</button>
    </div>
    {cast_sub}
  </div>'''

toggles = '''<div class="k3-toggles">
    <div class="k3-seg" role="group" aria-label="Look"><button type="button" data-set-era="retro" aria-pressed="false">Retro</button><button type="button" data-set-era="modern" aria-pressed="true">Modern</button></div>
    <div class="k3-seg" role="group" aria-label="Colour mode"><button type="button" data-set-theme="light" aria-pressed="true"><svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><circle cx="8" cy="8" r="3"/><path d="M8 1v1.5M8 13.5V15M1 8h1.5M13.5 8H15M3 3l1 1M12 12l1 1M3 13l1-1M12 4l1-1"/></svg>Light</button><button type="button" data-set-theme="dark" aria-pressed="false"><svg width="13" height="13" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M13.5 10.2A6 6 0 0 1 5.8 2.5a6 6 0 1 0 7.7 7.7z"/></svg>Dark</button></div>
  </div>'''

new_hero = f'''<div class="k3-desk">
  {toggles}
  <div class="k3-hero">
    <div class="k3-win k3-main">{tb("Fidget")}
      <div class="k3-perch">{say}{perched}</div>
      <div class="k3-body">{left}</div>
    </div>
    <div class="k3-side">
      <div class="k3-win k3-demo">{tb("Demo")}{stage}<div class="k3-status">{whats}</div></div>
      {picker}
    </div>
  </div>
</div>

'''
h = h[:hs] + new_hero + h[he:]

# 4. Packaged Fidgets grid section leaves: its id lives on the picker now
cs = h.index('<section id="characters">'); ce = h.index('</section>', cs) + len('</section>')
h = h[:cs] + h[ce:]

# 5. every other section becomes a window, its title repeats the heading
titles = {'features':'What it does','play':'Live Playground','harnesses':'Talks to the agent you already use','twist':'Give it your own twist',
          'how-it-works':'How it works','same-moment':'Personalities','your-own':'Easily add your own Fidgets','faq':'Questions'}
for sid, t in titles.items():
    h, k = re.subn(rf'<section id="{sid}">', f'<section id="{sid}">{tb(t)}', h, count=1); must(k, sid)

# 6. toggles + picker script last
i = h.rindex('</body>'); h = h[:i] + bodyjs + '\n' + h[i:]
open(out, 'w', encoding='utf-8').write(h)
print('ok', out, len(h), 'picker items', n)
