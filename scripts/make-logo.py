#!/usr/bin/env python3
"""Generate the OpenBizStock 'S' cube logo: SVG + PNG icon set.

Design (final, 2026-12-28): isometric purple cubes stacked into the
letter S on deep purple, no connecting lines, no glow.
Brand colours: #4E4BD6 / #7D82E8 / #1E1E5E.
"""
import os
from PIL import Image, ImageDraw

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BG = "#1E1E5E"
TOP = "#7D82E8"
LEFT = "#4E4BD6"
RIGHT = "#35308F"

# S path on an isometric grid (i = east step, j = south step).
CELLS = [(0,0),(1,0),(2,0),(0,1),(0,2),(1,2),(2,2),(2,3),(0,4),(1,4),(2,4)]

def cube_polys(cx, cy, a, d, shrink=0.94):
    """Return (top, left, right) polygons for one isometric cube.
    a = half top-face width, d = side depth. Shrink leaves seams."""
    s = shrink
    top = [(cx, cy-a*0.5*s), (cx+a*s, cy), (cx, cy+a*0.5*s), (cx-a*s, cy)]
    left = [(cx-a*s, cy), (cx, cy+a*0.5*s), (cx, cy+a*0.5*s+d), (cx-a*s, cy+d)]
    right = [(cx, cy+a*0.5*s), (cx+a*s, cy), (cx+a*s, cy+d), (cx, cy+a*0.5*s+d)]
    return top, left, right

def layout(size, pad_ratio=0.14):
    """Cube centres + metrics fitted into a size x size canvas."""
    a = 1.0
    d = 1.12
    centres = []
    for i, j in CELLS:
        # Column step goes east-southeast; row step goes mostly down
        # so the S stands tall like the approved artwork.
        x = i * a - j * 0.42 * a
        y = i * a * 0.5 + j * 1.02 * a
        centres.append((x, y))
    xs = [c[0] for c in centres]; ys = [c[1] for c in centres]
    minx, maxx = min(xs) - a, max(xs) + a
    miny, maxy = min(ys) - a * 0.5, max(ys) + a * 0.5 + d
    w, h = maxx - minx, maxy - miny
    scale = size * (1 - 2 * pad_ratio) / max(w, h)
    ox = size / 2 - (minx + maxx) / 2 * scale
    oy = size / 2 - (miny + maxy) / 2 * scale
    placed = [(x * scale + ox, y * scale + oy) for x, y in centres]
    # Painter order: back (small i+j) first.
    order = sorted(range(len(CELLS)), key=lambda k: (CELLS[k][1], CELLS[k][0]))
    return [(placed[k],) for k in order], a * scale, d * scale

def draw_png(size, bg=True, pad_ratio=0.14):
    ss = 4  # supersample
    img = Image.new("RGBA", (size * ss, size * ss),
                    BG if bg else (0, 0, 0, 0))
    dr = ImageDraw.Draw(img)
    placed, a, d = layout(size * ss, pad_ratio)
    for (cx, cy), in placed:
        top, left, right = cube_polys(cx, cy, a, d)
        dr.polygon(left, fill=LEFT)
        dr.polygon(right, fill=RIGHT)
        dr.polygon(top, fill=TOP)
    return img.resize((size, size), Image.LANCZOS)

def svg(size=512, bg=True, pad_ratio=0.14, radius=0):
    placed, a, d = layout(size, pad_ratio)
    parts = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" '
             f'width="{size}" height="{size}" role="img" aria-label="OpenBizStock">']
    if bg:
        parts.append(f'<rect width="{size}" height="{size}" rx="{radius}" fill="{BG}"/>')
    for (cx, cy), in placed:
        top, left, right = cube_polys(cx, cy, a, d)
        for poly, fill in ((left, LEFT), (right, RIGHT), (top, TOP)):
            pts = " ".join(f"{x:.1f},{y:.1f}" for x, y in poly)
            parts.append(f'<polygon points="{pts}" fill="{fill}"/>')
    parts.append("</svg>")
    return "\n".join(parts) + "\n"

def save(img, *rel):
    path = os.path.join(ROOT, *rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    img.save(path)
    print("wrote", os.path.relpath(path, ROOT))

def write(text, *rel):
    path = os.path.join(ROOT, *rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)
    print("wrote", os.path.relpath(path, ROOT))

if __name__ == "__main__":
    # Master vector + site assets.
    write(svg(), "site", "assets", "logo.svg")
    write(svg(radius=112), "site", "assets", "favicon.svg")
    save(draw_png(512), "site", "assets", "icon-512.png")
    save(draw_png(192), "site", "assets", "icon-192.png")
    save(draw_png(180), "site", "assets", "apple-touch-icon.png")
    save(draw_png(48), "site", "assets", "favicon-48.png")
    save(draw_png(32), "site", "assets", "favicon-32.png")
    # Android legacy mipmaps.
    for density, px in [("mdpi",48),("hdpi",72),("xhdpi",96),
                        ("xxhdpi",144),("xxxhdpi",192)]:
        save(draw_png(px), "android", "app", "src", "main", "res",
             f"mipmap-{density}", "ic_launcher.png")
        save(draw_png(px), "android", "app", "src", "main", "res",
             f"mipmap-{density}", "ic_launcher_round.png")
    # Android adaptive icon: foreground (transparent, safe-zone padding)
    # over a solid deep-purple background.
    for density, px in [("mdpi",108),("hdpi",162),("xhdpi",216),
                        ("xxhdpi",324),("xxxhdpi",432)]:
        save(draw_png(px, bg=False, pad_ratio=0.24),
             "android", "app", "src", "main", "res",
             f"mipmap-{density}", "ic_launcher_foreground.png")
    write('<?xml version="1.0" encoding="utf-8"?>\n<resources>\n'
          '    <color name="ic_launcher_background">#1E1E5E</color>\n</resources>\n',
          "android", "app", "src", "main", "res", "values", "ic_launcher_background.xml")
    adaptive = ('<?xml version="1.0" encoding="utf-8"?>\n'
                '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
                '    <background android:drawable="@color/ic_launcher_background"/>\n'
                '    <foreground android:drawable="@mipmap/ic_launcher_foreground"/>\n'
                '</adaptive-icon>\n')
    for name in ("ic_launcher.xml", "ic_launcher_round.xml"):
        write(adaptive, "android", "app", "src", "main", "res",
              "mipmap-anydpi-v26", name)
    # Inline header mark for the admin page (transparent, tight padding).
    write(svg(size=96, bg=False, pad_ratio=0.02),
          "crates", "stock-server", "assets", "logo-mark.svg")
