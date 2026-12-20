#!/usr/bin/env python3
"""Draw the Folioscope DMG window background (background.tiff) with Pillow alone.

The design is background.svg; this script draws the same shapes, so no SVG renderer is needed.
The app mark comes from assets/app-icon/folioscope-1024.png (made by packaging/folioscope_icons.py).
The TIFF layout matches what generate.py writes: a 1x (72 dpi) and a 2x (144 dpi) page, a
16-colour palette, Deflate, and LittleCMS's built-in sRGB profile with a fixed date.

    python3 packaging/macos/dmg/folioscope_background.py

dmg-layout.DS_Store is still made by generate.py (it needs the ds_store and mac_alias packages).
"""

import datetime
import os
import sys

from PIL import Image, ImageCms, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
WIDTH, HEIGHT = 660, 400
PALETTE = 16
FIXED_DATE = datetime.datetime(2026, 10, 8, tzinfo=datetime.timezone.utc)

PAPER = (0xF3, 0xEF, 0xE6)
PANEL = (0x0B, 0x47, 0x54)
INK = (0x16, 0x2A, 0x30)
AMBER = (0xF2, 0xA9, 0x3B)


def draw(scale):
    ss = 4  # supersampling
    k = scale * ss
    im = Image.new("RGB", (WIDTH * k, HEIGHT * k), PAPER)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, 232 * k - 1, HEIGHT * k], fill=PANEL)
    # The mark, 512 pt wide, its centre at (122, 216), clipped to the panel.
    mark = Image.open(os.path.join(ROOT, "assets", "app-icon", "folioscope-1024.png")).convert("RGBA")
    mark = mark.resize((512 * k, 512 * k), Image.LANCZOS)
    panel = im.crop((0, 0, 232 * k, HEIGHT * k))
    panel.paste(mark, (-134 * k, -40 * k), mark)
    im.paste(panel, (0, 0))
    line = lambda x0, y0, x1, y1, w, c=INK: d.line([(x0 * k, y0 * k), (x1 * k, y1 * k)], fill=c, width=max(1, round(w * k)))
    line(232.5, 0, 232.5, HEIGHT, 1.2)
    line(236.5, 0, 236.5, HEIGHT, 0.5)
    line(267, 88.5, 624, 88.5, 0.6)
    d.polygon([(x * k, y * k) for x, y in [(271.5, 81.5), (276, 88.5), (271.5, 95.5), (267, 88.5)]], fill=AMBER)
    line(267, 335.5, 624, 335.5, 0.6)
    # The drag arrow between Folioscope.app (326, 205) and Applications (574, 205).
    d.rounded_rectangle([408 * k, 197 * k, 486 * k, 213 * k], radius=2 * k, fill=(0xF6, 0xD9, 0xA8))
    line(414, 205, 482, 205, 1.6)
    d.polygon([(x * k, y * k) for x, y in [(499.1, 205.0), (486.1, 211.0), (486.1, 199.0)]], fill=INK)
    return im.resize((WIDTH * scale, HEIGHT * scale), Image.LANCZOS)


def quantize(im):
    return im.quantize(PALETTE, method=Image.Quantize.FASTOCTREE, dither=Image.Dither.NONE)


def srgb_profile():
    icc = bytearray(ImageCms.ImageCmsProfile(ImageCms.createProfile("sRGB")).tobytes())
    d = FIXED_DATE
    icc[24:36] = b"".join(v.to_bytes(2, "big") for v in (d.year, d.month, d.day, 0, 0, 0))
    if icc[84:100] != bytes(16):
        sys.exit("error: the sRGB profile has an ID; recompute it after fixing the date")
    return bytes(icc)


def main():
    out = os.path.join(HERE, "background.tiff")
    one, two = (quantize(draw(s)) for s in (1, 2))
    two.encoderinfo = {"dpi": (144, 144)}
    one.save(out, "TIFF", save_all=True, append_images=[two], compression="tiff_adobe_deflate",  # brand-ok
             dpi=(72, 72), icc_profile=srgb_profile())
    with Image.open(out) as im:
        strips = []
        for page in (0, 1):
            im.seek(page)
            strips += zip(im.tag_v2[273], im.tag_v2[279])
    starts = {o for o, _ in strips}
    with open(out, "r+b") as f:
        for o, n in strips:
            if (o + n) % 2 and o + n not in starts:
                f.seek(o + n)
                f.write(bytes(1))
    print(out)


if __name__ == "__main__":
    main()
