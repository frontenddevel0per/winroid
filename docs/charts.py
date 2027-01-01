#!/usr/bin/env python3
"""Draws docs/*.svg (light and dark) from the measurements below. No dependencies: python3 docs/charts.py"""
import os
HERE = os.path.dirname(os.path.abspath(__file__))
THEMES = {'light': dict(bg='#ffffff', ink='#191919', soft='#5f6670', grid='#e4e7eb', rest='#a9b0ba', main='#008a17'),
          'dark': dict(bg='#0d1117', ink='#efefef', soft='#9aa3ae', grid='#262c36', rest='#5c6571', main='#0aac23')}
FONT = "system-ui,-apple-system,'Segoe UI',Roboto,Helvetica,Arial,sans-serif"

# Ryzen 5 5600X, RTX 5070, Windows 10, the same screens of one heavy commercial app.
COST = [('Memory, working set', 3700, 450, '~3.7 GB', '~0.45 GB', '8× less'), ('App start', 21.6, 2.9, '~22 s', '~3 s', '7× faster'),
        ('CPU, screen is still', 10, 0.4, '~10 % of a core', '0.4 %', '25× less'), ('CPU, constant scrolling', 33, 2.1, '~33 % of a core', '~2 %', '16× less')]
# The same app opens and closes screens, already warmed up, 390 Hz monitor: medians over
# the 0.3 s windows in which a screen opens (10 with the JIT, 5 without).
FPS = [('A usual phone', 60), ('Interpreter only', 229), ('With JIT', 308), ('The monitor itself', 390)]
WORST = [('60 fps needs', 16.7), ('Interpreter only', 19.6), ('With JIT', 7.3)]


def text(x, y, s, size, fill, weight=400, anchor='start'):
    return f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" fill="{fill}" font-weight="{weight}" text-anchor="{anchor}">{s}</text>'


def bar(x, y, w, h, fill):
    w = max(w, 5); r = min(4, w / 2)
    return f'<path d="M{x:.1f} {y}h{w - r:.1f}a{r} {r} 0 0 1 {r} {r}v{h - 2 * r}a{r} {r} 0 0 1 -{r} {r}h-{w - r:.1f}z" fill="{fill}"/>'


def svg(name, w, h, alt, draw):
    for mode, c in THEMES.items():
        body = '\n'.join(draw(c))
        with open(os.path.join(HERE, f'{name}-{mode}.svg'), 'w') as f:
            f.write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" role="img" aria-label="{alt}" font-family="{FONT}">\n<rect width="{w}" height="{h}" rx="12" fill="{c["bg"]}"/>\n{body}\n</svg>\n')


def cost(c):
    out = []
    for i, (title, a, b, ta, tb, gain) in enumerate(COST):
        x, y, full = 28 + i % 2 * 428, 40 + i // 2 * 156, 206
        out += [text(x, y, title, 17, c['ink'], 600), text(x + 396, y, gain, 17, c['main'], 700, 'end')]
        for k, (who, v, label, fill) in enumerate([('Emulator', a, ta, c['rest']), ('Winroid', b, tb, c['main'])]):
            t, w = y + 20 + k * 46, full * v / max(a, b)
            out += [text(x, t + 20, who, 14, c['soft'] if k == 0 else c['ink'], 400 if k == 0 else 600), bar(x + 76, t, w, 28, fill), text(x + 76 + max(w, 5) + 9, t + 20, label, 14, c['ink'], 600)] if k else \
                   [text(x, t + 20, who, 14, c['soft']), bar(x + 76, t, w, 28, fill), text(x + 76 + w + 9, t + 20, label, 14, c['ink'])]
    return out


def smooth(c):
    out = []
    for x, title, note, rows, unit in ((28, 'Frames per second, opening a screen', '', FPS, ''), (456, 'Slowest frame, opening a screen', '', WORST, ' ms')):
        out.append(text(x, 40, title, 17, c['ink'], 600)); full = 220; top = max(v for _, v in rows)
        for k, (who, v) in enumerate(rows):
            main = who == 'With JIT'; t, w = 60 + k * 40, full * v / top; ours = main or who == 'Interpreter only'
            out += [text(x, t + 18, who, 14, c['ink'] if main else c['soft'], 600 if main else 400), bar(x + 124, t, w, 26, c['main'] if main else c['rest'] if ours else c['grid']), text(x + 124 + w + 9, t + 18, f'{v:g}{unit}', 14, c['ink'], 600 if main else 400)]
    return out


svg('cost', 880, 340, 'Emulator against Winroid: memory 3.7 and 0.45 GB, start 22 and 3 s, CPU at rest 10 and 0.4 percent of a core, CPU while scrolling 33 and 2 percent', cost)
svg('smooth', 880, 236, 'Opening a screen: 308 frames per second with the JIT, 229 with the interpreter only, on a 390 Hz monitor; slowest frame 7.3 and 19.6 ms', smooth)
