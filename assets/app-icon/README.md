# Folioscope app icon

<img src="folioscope.svg" alt="Folioscope app icon: a folded page framed by amber viewfinder brackets on a teal tile" width="128">

A geometric mark made for Folioscope: a sheet of paper with a folded corner and three text lines,
framed by four amber viewfinder brackets (Capture and Export), on a teal tile with a darker lower
band. No font, no traced artwork, nothing from the PDFKraft or PdfCraft marks.

| Colour | Hex | Used for |
|---|---|---|
| Teal | `#0F5E6E` / `#0B4754` | the tile and its lower band |
| Paper | `#F7F5EF` / `#D6D0C2` | the sheet and its fold |
| Slate | `#5B7F88` | the text lines |
| Amber | `#F2A93B` | the viewfinder brackets |

**Tile:** `viewBox="0 0 512 512"`, a rounded square with `rx=112`. Windows and Linux icons use the
full-bleed tile; macOS icons put it on Apple's grid (an 824 px body centred on a transparent
1024 px canvas).

**Provenance:** contributor-original, defined by the numbers in `folioscope.svg` and restated in
`packaging/folioscope_icons.py`, which draws every PNG, the `.ico` files and the `.icns` with
Pillow. Licence: [LICENSE-folioscope.txt](LICENSE-folioscope.txt) (`MIT OR Apache-2.0`).

## Files

| File | What it is |
|---|---|
| `folioscope.svg` | the master vector |
| `folioscope-1024.png` | 1024 px on Apple's grid; also the runtime Dock icon on macOS |
| `folioscope.icns` | macOS bundle icon, 16-1024 px |
| `folioscope.ico`, `folioscope-document.ico` | Windows app and document icons, 16-256 px |
| `hicolor/<n>x<n>/apps/io.folioscope.Folioscope.png`, `hicolor/scalable/…svg` | Linux icon theme |

The extension icons (`extension/folioscope-capture/icons/`) come from the same script.
