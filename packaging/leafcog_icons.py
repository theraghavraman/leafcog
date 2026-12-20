#!/usr/bin/env python3
"""Regenerate the Leafcog app icon set from assets/app-icon/leafcog.svg.

The mark is original to Leafcog: a leaf-shaped page with a centre vein and three text lines,
framed by two gold crop marks, on a forest-green tile. The SVG is the one source of the artwork:
this script renders it with CairoSVG (4x supersampled, then reduced with Pillow), so it needs
`pip install pillow cairosvg`; the outputs are committed, so building and packaging never run it.

    python3 packaging/leafcog_icons.py

Writes, under assets/app-icon/:
  leafcog-1024.png                   1024 px on Apple's grid (824 px body, transparent margin)
  leafcog.icns                       macOS icon, 16-1024 px, each on Apple's grid
  leafcog.ico / leafcog-document.ico   Windows icons, 16-256 px, full bleed
  hicolor/<n>x<n>/apps/<app id>.png     Linux hicolor theme, 16-512 px, full bleed
and the browser extension's icons under extension/leafcog-capture/icons/.
"""

import hashlib
import io
import pathlib
import struct

import cairosvg
from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent
DIR = ROOT / "assets" / "app-icon"
EXT = ROOT / "extension" / "leafcog-capture" / "icons"
APP_ID = "io.leafcog.Leafcog"

SVG = DIR / "leafcog.svg"


def draw_mark(px, full_bleed=True):
    """The mark at px × px (full bleed: the tile fills the square), rendered from the SVG."""
    big = cairosvg.svg2png(url=str(SVG), output_width=px * 4, output_height=px * 4)
    img = Image.open(io.BytesIO(big)).convert("RGBA")
    return img.resize((px, px), Image.LANCZOS)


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
    p = DIR / "leafcog-1024.png"
    p.write_bytes(png_bytes(apple_grid(1024)))
    written.append(p)
    p = DIR / "leafcog.icns"
    write_icns(p)
    written.append(p)
    for name in ("leafcog.ico", "leafcog-document.ico"):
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
