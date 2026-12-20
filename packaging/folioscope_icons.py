#!/usr/bin/env python3
"""Regenerate the Folioscope app icon set from the geometry in assets/app-icon/folioscope.svg.

The mark is original to Folioscope: a sheet of paper with a folded corner on a teal tile, framed
by four amber viewfinder brackets (capture). This script restates the SVG's numbers and draws
them with Pillow (4x supersampled), so it needs `pip install pillow`; the outputs are committed,
so building and packaging never run it.

    python3 packaging/folioscope_icons.py

Writes, under assets/app-icon/:
  folioscope-1024.png                   1024 px on Apple's grid (824 px body, transparent margin)
  folioscope.icns                       macOS icon, 16-1024 px, each on Apple's grid
  folioscope.ico / folioscope-document.ico   Windows icons, 16-256 px, full bleed
  hicolor/<n>x<n>/apps/<app id>.png     Linux hicolor theme, 16-512 px, full bleed
and the browser extension's icons under extension/folioscope-capture/icons/.
"""

import hashlib
import io
import pathlib
import struct

from PIL import Image, ImageDraw

ROOT = pathlib.Path(__file__).resolve().parent.parent
DIR = ROOT / "assets" / "app-icon"
EXT = ROOT / "extension" / "folioscope-capture" / "icons"
APP_ID = "io.folioscope.Folioscope"

# Geometry in a 512-unit square (the same numbers as folioscope.svg).
TILE_RADIUS = 112
TEAL = (0x0F, 0x5E, 0x6E, 255)
TEAL_DARK = (0x0B, 0x47, 0x54, 255)
PAPER = (0xF7, 0xF5, 0xEF, 255)
FOLD = (0xD6, 0xD0, 0xC2, 255)
INK = (0x5B, 0x7F, 0x88, 255)
AMBER = (0xF2, 0xA9, 0x3B, 255)
PAGE = [(150, 92), (318, 92), (372, 146), (372, 420), (150, 420)]
FOLD_TRI = [(318, 92), (318, 146), (372, 146)]
LINES = [(184, 178, 300), (184, 214, 338), (184, 250, 338)]  # x0, y, x1 (stroke 14)
BRACKETS = (112, 284, 400, 452)  # x0, y0, x1, y1 of the viewfinder
ARM = 58
STROKE = 26


def draw_mark(px, full_bleed=True):
    """The mark at px × px (full bleed: the tile fills the square)."""
    s = px * 4 / 512.0
    img = Image.new("RGBA", (px * 4, px * 4), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    sc = lambda pts: [(x * s, y * s) for x, y in pts]
    d.rounded_rectangle([0, 0, 512 * s - 1, 512 * s - 1], radius=TILE_RADIUS * s, fill=TEAL)
    # A darker lower band gives the tile depth without a gradient.
    band = Image.new("RGBA", img.size, (0, 0, 0, 0))
    ImageDraw.Draw(band).rounded_rectangle([0, 0, 512 * s - 1, 512 * s - 1], radius=TILE_RADIUS * s, fill=TEAL_DARK)
    mask = Image.new("L", img.size, 0)
    ImageDraw.Draw(mask).rectangle([0, 360 * s, 512 * s, 512 * s], fill=255)
    img.paste(band, (0, 0), mask)
    d = ImageDraw.Draw(img)
    d.polygon(sc(PAGE), fill=PAPER)
    d.polygon(sc(FOLD_TRI), fill=FOLD)
    for x0, y, x1 in LINES:
        d.rounded_rectangle([x0 * s, (y - 7) * s, x1 * s, (y + 7) * s], radius=7 * s, fill=INK)
    x0, y0, x1, y1 = BRACKETS
    h = STROKE / 2
    for (cx, cy, dx, dy) in [(x0, y0, 1, 1), (x1, y0, -1, 1), (x0, y1, 1, -1), (x1, y1, -1, -1)]:
        d.rounded_rectangle(sorted_box(cx - h * dx, cy - h * dy, cx + (ARM) * dx, cy + h * dy, s), radius=h * s, fill=AMBER)
        d.rounded_rectangle(sorted_box(cx - h * dx, cy - h * dy, cx + h * dx, cy + ARM * dy, s), radius=h * s, fill=AMBER)
    img = img.resize((px, px), Image.LANCZOS)
    return img


def sorted_box(ax, ay, bx, by, s):
    return [min(ax, bx) * s, min(ay, by) * s, max(ax, bx) * s, max(ay, by) * s]


def apple_grid(px):
    """Apple's grid: the body is 824/1024 of the canvas, centred, on transparency."""
    body = max(1, round(px * 824 / 1024))
    canvas = Image.new("RGBA", (px, px), (0, 0, 0, 0))
    off = (px - body) // 2
    canvas.paste(draw_mark(body), (off, off))
    return canvas


def png_bytes(img):
    b = io.BytesIO()
    img.save(b, "PNG", optimize=True)
    return b.getvalue()


def write_icns(path):
    entries = [(b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024), (b"ic11", 32), (b"ic12", 64), (b"ic13", 256), (b"ic14", 512)]
    body = b""
    for kind, px in entries:
        data = png_bytes(apple_grid(px))
        body += kind + struct.pack(">I", len(data) + 8) + data
    path.write_bytes(b"icns" + struct.pack(">I", len(body) + 8) + body)


def main():
    DIR.mkdir(parents=True, exist_ok=True)
    written = []
    p = DIR / "folioscope-1024.png"
    p.write_bytes(png_bytes(apple_grid(1024)))
    written.append(p)
    p = DIR / "folioscope.icns"
    write_icns(p)
    written.append(p)
    for name in ("folioscope.ico", "folioscope-document.ico"):
        p = DIR / name
        draw_mark(256).save(p, sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
        written.append(p)
    for n in (16, 24, 32, 48, 64, 128, 256, 512):
        p = DIR / "hicolor" / f"{n}x{n}" / "apps" / f"{APP_ID}.png"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(png_bytes(draw_mark(n)))
        written.append(p)
    EXT.mkdir(parents=True, exist_ok=True)
    for n in (16, 32, 48, 128):
        p = EXT / f"icon{n}.png"
        p.write_bytes(png_bytes(draw_mark(n)))
        written.append(p)
    for p in written:
        print(hashlib.sha256(p.read_bytes()).hexdigest(), p.relative_to(ROOT))


if __name__ == "__main__":
    main()
