# Leafcog app icon

<img src="leafcog.svg" alt="Leafcog app icon: a leaf-shaped page with a centre vein and text lines, framed by gold crop marks on a forest-green tile" width="128">

A geometric mark made for Leafcog: a page shaped like a leaf, with a centre vein and three text
lines, framed by two gold crop marks (Capture and Export), on a forest-green tile. No font, no
traced artwork, nothing from the PDFKraft or PdfCraft marks.

| Colour | Hex | Used for |
|---|---|---|
| Forest green | `#1F4D3A` | the tile and the vein |
| Paper | `#F3F0E6` | the leaf-shaped page |
| Sage | `#9BBF8A` | the text lines |
| Gold | `#E9C46A` | the crop marks |

**Tile:** `viewBox="0 0 512 512"`, a rounded square with `rx=112`. Windows and Linux icons use the
full-bleed tile; macOS icons put it on Apple's grid (an 824 px body centred on a transparent
1024 px canvas).

**Provenance:** contributor-original, defined by `leafcog.svg` (the one source), which
`packaging/leafcog_icons.py` renders with CairoSVG and Pillow into every PNG, the `.ico` files and
the `.icns`. Licence: [LICENSE-leafcog.txt](LICENSE-leafcog.txt) (`MIT OR Apache-2.0`).

## Files

| File | What it is |
|---|---|
| `leafcog.svg` | the master vector |
| `leafcog-1024.png` | 1024 px on Apple's grid; also the runtime Dock icon on macOS |
| `leafcog.icns` | macOS bundle icon, 16-1024 px |
| `leafcog.ico`, `leafcog-document.ico` | Windows app and document icons, 16-256 px |
| `hicolor/<n>x<n>/apps/io.leafcog.Leafcog.png`, `hicolor/scalable/…svg` | Linux icon theme |

The extension icons (`extension/leafcog-capture/icons/`) come from the same script.
