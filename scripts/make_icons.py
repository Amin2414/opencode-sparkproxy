# -*- coding: utf-8 -*-
"""Generates the application icons (assets/app.ico, app_idle.ico, app_err.ico).

Requires Pillow. Run from the repo root:  python scripts/make_icons.py
"""
import os
from PIL import Image, ImageDraw

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ASSETS = os.path.join(ROOT, "assets")


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


def draw_icon(size, dot_color):
    s = size * 4  # supersample
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)

    # rounded square background with vertical gradient
    top = (37, 99, 235)     # blue-600
    bottom = (6, 182, 212)  # cyan-500
    mask = Image.new("L", (s, s), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, s - 1, s - 1], radius=int(s * 0.22), fill=255)
    grad = Image.new("RGBA", (s, s))
    gd = ImageDraw.Draw(grad)
    for y in range(s):
        c = lerp(top, bottom, y / max(1, s - 1))
        gd.line([(0, y), (s, y)], fill=c + (255,))
    img.paste(grad, (0, 0), mask)

    # two white swap arrows (VPN rotation)
    w = (255, 255, 255, 255)
    bar = max(1, int(s * 0.085))
    # top arrow: pointing right
    y1 = int(s * 0.36)
    d.rounded_rectangle([int(s * 0.22), y1 - bar // 2, int(s * 0.66), y1 + bar // 2], radius=bar // 2, fill=w)
    d.polygon([(int(s * 0.60), y1 - int(s * 0.13)), (int(s * 0.60), y1 + int(s * 0.13)), (int(s * 0.80), y1)], fill=w)
    # bottom arrow: pointing left
    y2 = int(s * 0.64)
    d.rounded_rectangle([int(s * 0.34), y2 - bar // 2, int(s * 0.78), y2 + bar // 2], radius=bar // 2, fill=w)
    d.polygon([(int(s * 0.40), y2 - int(s * 0.13)), (int(s * 0.40), y2 + int(s * 0.13)), (int(s * 0.20), y2)], fill=w)

    # status dot bottom-right
    if dot_color is not None:
        r = int(s * 0.17)
        cx, cy = int(s * 0.74), int(s * 0.74)
        ring = int(s * 0.045)
        d.ellipse([cx - r - ring, cy - r - ring, cx + r + ring, cy + r + ring], fill=(15, 23, 42, 255))
        d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=dot_color)

    return img.resize((size, size), Image.LANCZOS)


def save_ico(name, dot_color):
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    frames = [draw_icon(sz, dot_color) for sz in sizes]
    big = frames[-1]
    path = os.path.join(ASSETS, name)
    big.save(path, format="ICO", sizes=[(sz, sz) for sz in sizes], append_images=frames[:-1])
    print("wrote", path)


def main():
    os.makedirs(ASSETS, exist_ok=True)
    save_ico("app.ico", (34, 197, 94, 255))       # active / working — green dot
    save_ico("app_idle.ico", (148, 163, 184, 255))  # idle (OpenCode closed) — gray dot
    save_ico("app_err.ico", (239, 68, 68, 255))     # error / all used — red dot


if __name__ == "__main__":
    main()
