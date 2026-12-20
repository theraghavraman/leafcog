# Folioscope test report

Folioscope = PDFKraft commit `66106b80048e5837304c36ba18550969163c8984` + Capture and Export + the Folioscope Capture extension + its own name and icon.

## What was built and tested, and where

| Build | Status | Notes |
|---|---|---|
| Linux x86_64 desktop app + CLI (release) | ✅ built and tested | Ubuntu 24.04, Rust 1.97. App run under Xvfb with Mesa llvmpipe (wgpu on Vulkan, CPU). All results below come from this build. |
| Upstream PDFKraft, Linux x86_64 (release) | ✅ built and tested | Built unmodified first (12 min); used as the parity baseline. |
| macOS app bundle (Folioscope.app / .dmg) | ⚠️ not built here | No Mac or Apple toolchain in this environment. Build paths kept and rebranded: `packaging/macos/build-folioscope-local.sh`, `packaging/macos/package.sh --arch universal`, and the "Build apps" GitHub workflow (macOS universal job). Unverified until built on a Mac. |
| Windows (.msi / portable) | ⚠️ not built | Workflow and `packaging/windows/` kept (icon path updated). Unverified. |
| Web (wasm, trunk) | ⚠️ not built | Capture and Export compiles lossy WebP out of the web build by design; the web path is unverified. |
| Browser extension in real Chrome | ⚠️ blocked | Chrome for Testing could not be downloaded (its download host is not allowed from this environment). The extension's capture logic was tested in Node against a simulated tab, and its encoders were checked byte-for-byte with Pillow and poppler. `extension/tests/run-in-chrome.mjs` does the real-browser check on your computer. |

## Checkpoints

| Stage | Git tag | What is runnable |
|---|---|---|
| 1. Upstream build | `folioscope-checkpoint-1-upstream` (= upstream 66106b8) | Upstream Linux binaries in `checkpoints/1-upstream-build/`; parity results |
| 2. PDF capture | `folioscope-checkpoint-2-pdf-capture` | Folioscope Linux binaries with Capture and Export, Import capture, new name and icon; `checkpoints/2-pdf-capture.patch` against upstream |
| 3. Live-tab capture | `folioscope-checkpoint-3-live-tab-capture` | + the extension (no Rust changes); `checkpoints/3-live-tab-capture.patch` |
| 4. Final packaging | `folioscope-checkpoint-4-packaging` | Source ZIP, Linux binaries, extension ZIP, sample exports, this report |

## Upstream feature parity

See [PARITY.md](PARITY.md): 14 of 14 engine checks and 6 of 6 window checks pass on both the upstream build and the Folioscope build.

## Capture and Export from PDF pages (CLI, checked with Pillow and poppler)

| Test | Result | Evidence |
|---|---|---|
| Output dimensions shown before rendering | ✅ pass | plan before rendering (Letter page 1): 150/300/600 dpi → [(1275, 1650), (2550, 3300), (5100, 6600)] |
| 150/300/600 dpi exports have exact pixel sizes; 600 dpi tiles join without seams | ✅ pass | 150 dpi → decoded 1275×1650; 300 dpi → decoded 2550×3300; 600 dpi → decoded 5100×6600; tile seam at row 4096 vs a single-tile render of the same rows: max channel difference 1 |
| Every raster format reopens at the right size (lossless ones pixel-identical) | ✅ pass | page1-300dpi-png.png: PNG 2550×3300, pixel-identical to PNG; page1-300dpi-jpeg-q92.jpg: JPEG 2550×3300, mean error 0.12; page1-300dpi-webp.webp: WEBP 2550×3300, pixel-identical to PNG; page1-300dpi-webp-q80.webp: WEBP 2550×3300, mean error 0.24; page1-300dpi-tiff.tif: TIFF 2550×3300, pixel-identical to PNG |
| Transparency kept in PNG, WebP, TIFF | ✅ pass | transparent.png: 473895 of 484704 pixels fully transparent; transparent.webp: 473895 of 484704 pixels fully transparent; transparent.tif: 473895 of 484704 pixels fully transparent |
| Crops line up on rotated pages (0/90/270/180) | ✅ pass | p1: marker (0, 0, 255) (want (0, 0, 255)); crop vs whole page max diff 0/1; p2: marker (255, 0, 0) (want (255, 0, 0)); crop vs whole page max diff 0/1; p3: marker (0, 0, 0) (want (0, 0, 0)); crop vs whole page max diff 0/1; p5: marker (0, 153, 0) (want (0, 153, 0)); crop vs whole page max diff 0/1 |
| Annotations toggle and line up on rotated pages | ✅ pass | p1: comment pixels span [300, 400, 450, 480] pt, fixture rect [300, 400, 450, 480] (off by ≤0 pt); p2: comment pixels span [50, 50, 250, 150] pt, fixture rect [50, 50, 250, 150] (off by ≤0 pt); p3: comment pixels span [500, 400, 700, 550] pt, fixture rect [500, 400, 700, 550] (off by ≤0 pt) |
| Whole-page PDF keeps text and vectors; range; comments off | ✅ pass | vector PDF: Khmer text found=True, Latin found=True, embedded images=0; range of 3 without comments → Pages:           3, 0 comments |
| Vector PDF region on a rotated page | ✅ pass | poppler render 625×417 vs raster crop 625×417, mean difference 3.03, corner marker (255, 0, 0) (red); text kept: '\x0c' |
| Image-based PDF from PDF pages | ✅ pass | image-based PDF: 2 pages, images ['1275 1650', '1650 1275'], Subject marks it image-based, extracted text empty=True |
| Custom pixel dimensions | ✅ pass | width 1000 → (1000, 1295) (plan said 1000×1295 at 117.65 dpi); region 300×200 pt in 900×900 → (900, 600) |
| Oversized export refused with a clear error | ✅ pass | 2400 dpi Letter page (20400×26400 px): the export would be 20400 × 26400 pixels (539 megapixels), over the safe limit of 160 megapixels and 32768 pixels on a side; choose a lower resolution or a smaller region |
| Web capture: lossless conversion, upscale label, import as page | ✅ pass | TIFF round trip pixel-identical=True; 150% → 3795×13500 labelled 'upscaled'; paginated A4 PDF ['Subject:         Image-based PDF: captured pixels, no selectable text', 'Pages:           3']; imported as page 2: Page    2 size:  948.75 x 3375 pts (2530×9000 px at 192 dpi), embedded image pixel-identical=True |

## Capture and Export dialog and Import capture (the window, through the control channel)

| Test | Result | Evidence |
|---|---|---|
| GUI: Capture and Export dialog | ✅ pass | dialog 'Capture' open with preview and output size (evidence/gui-capture-final/capture-01-dialog.png) |
| GUI: region on a rotated page at 300 dpi | ✅ pass | region 300×200 pt of rotated page 2 at 300 dpi → (1250, 833), top-left marker (255, 0, 0) (red, as rotation puts it); app said: Saved evidence/gui-capture-final/gui-region-p2-300dpi.png (1250 × 833 px at 300 dpi, PNG) |
| GUI: comments in or out | ✅ pass | page 2 at 300 dpi (3300, 2550); comments on/off differ only in [50, 50, 250, 150] pt (the blue rectangle is at 50,50–250,150); Saved evidence/gui-capture-final/gui-p2-annots.png (3300 × 2550 px at 300 dpi, PNG) |
| GUI: page range as image-based PDF | ✅ pass | pages 1-3 image-based PDF: ['Subject:         Image-based PDF: captured pixels, no selectable text', 'Pages:           3']; Saved evidence/gui-capture-final/gui-range-image.pdf (image-based PDF, 3 images, the first 1275 × 1650 px at 150 dpi) |
| GUI: whole page as vector PDF | ✅ pass | vector PDF keeps text: 'Latin sample: page 2, rotate 90'; Saved evidence/gui-capture-final/gui-page-vector.pdf (vector PDF, text kept) |
| GUI: oversized export refused | ✅ pass | 2400 dpi refused before rendering: The export would be 26400 × 20400 pixels (539 megapixels), over the safe limit of 160 megapixels and 32768 pixels on a side; choose a lower resolution or a smaller region. |
| GUI: import a web capture as a page, undo | ✅ pass | imported web capture as page 3: pages 5 → 6; undo → 5; notice 'Imported web-capture.png as image-based page 3' |
| GUI: drag a region on the preview with the mouse | ✅ pass | pointer drag on the preview from 50%,50% to 75%,80% of rotated page 2 → region ≈396,306–594,490 pt; exported at 300 dpi as 826×769 px (expected ≈825×767; pointer positions round to screen pixels) (capture-07-region-dragged.png) (checkpoint-2 build; the dialog code is unchanged since apart from the checkbox style) |

## Browser extension (Node, simulated tab; encoder output decoded by Pillow and poppler)

| Test | Result | Evidence |
|---|---|---|
| Node: full page at pixel density 1: every row once, fixed header only in the first section, page restored | ✅ pass | node --test extension/tests/extension.test.mjs |
| Node: full page at pixel density 2: every row once, fixed header only in the first section, page restored | ✅ pass | node --test extension/tests/extension.test.mjs |
| Node: cancelling mid-way gives a labelled partial capture and restores the page | ✅ pass | node --test extension/tests/extension.test.mjs |
| Node: switching tabs during capture stops it, labels it, and restores the page | ✅ pass | node --test extension/tests/extension.test.mjs |
| Node: navigating away during capture is detected | ✅ pass | node --test extension/tests/extension.test.mjs |
| Node: a page that does not scroll falls back to the visible area, labelled | ✅ pass | node --test extension/tests/extension.test.mjs |
| Node: very tall pages stop at the safe limit and say so | ✅ pass | node --test extension/tests/extension.test.mjs |
| Node: visible area and region use the captured pixels at the tab density | ✅ pass | node --test extension/tests/extension.test.mjs |
| Node: layout arithmetic | ✅ pass | node --test extension/tests/extension.test.mjs |
| Node: PackBits round trip | ✅ pass | node --test extension/tests/extension.test.mjs |
| Node: encoders write files with the right dimensions (decoded by Python in the test report) | ✅ pass | node --test extension/tests/extension.test.mjs |
| Decode streaming PNG (any height, beyond canvas limits) with Pillow | ✅ pass | stream.png: PNG 333×1200 RGB, dpi (192, 192), pixel-identical to the source rows: True |
| Decode TIFF (PackBits) with Pillow | ✅ pass | packbits.tif: TIFF 333×1200 RGB, dpi (192, 192), pixel-identical to the source rows: True |
| Decode PNG with alpha with Pillow | ✅ pass | stream-alpha.png: PNG 64×48 RGBA, dpi (96, 96), pixel-identical to the source rows: True |
| Decode TIFF with alpha with Pillow | ✅ pass | packbits-alpha.tif: TIFF 64×48 RGBA, dpi (96, 96), pixel-identical to the source rows: True |
| Image-based PDF (paginated A4) checked with poppler | ✅ pass | paginated-a4.pdf: 3 page(s), Subject marks it image-based; embedded images stacked = 333×1200, pixel-identical to the source: True |
| Image-based PDF (one long page) checked with poppler | ✅ pass | long.pdf: 1 page(s), Subject marks it image-based; embedded images stacked = 333×1200, pixel-identical to the source: True |

## Test suites

| Suite | Result |
|---|---|
| `cargo test --release -p pdfkraft-engine --lib` | ✅ 384 passed, 2 ignored (includes 14 new capture tests) |
| `cargo test --release -p pdfkraft-automation` | ✅ 41 + 272 passed (includes the 3 new tools in the registry checks) |
| `cargo test --release -p pdfkraft-ui-egui` | ✅ 573 + 1185 + 3 passed, 11 ignored. One test (links::home_screen_links) failed after the rename until its expected labels were updated to the relabelled upstream links. |
| `cargo test --release -p pdfkraft` | ⚠️ 91 of 92 passed. tests::winit_carries_the_windows_11_monitor_scale_fix fails on upstream 66106b8 too: it looks for the comment "PDFKraft patch" in vendor/winit, which says "PdfCraft patch". Left as upstream has it. |
| `cargo xtask assets` | ✅ ok (289 repository assets). Needed a new Folioscope DMG background and entries for the extension's test images. |
| `cargo xtask parity` | ✅ ok (upstream's registry note about features without automation tools is unchanged) |
| `cargo clippy --release --all-targets (engine, automation, ui-egui, app)` | ✅ no warnings from Folioscope code |
| `node --test extension/tests/extension.test.mjs` | ✅ 11 passed |
| `python3 tools/capture_tests.py (final build)` | ✅ 12 of 12 |
| `python3 tools/gui_capture_check.py (final build)` | ✅ 7 of 7, plus the mouse-drag region check on the checkpoint-2 build |
| `python3 tools/parity.py and tools/gui_check.py (upstream and Folioscope)` | ✅ 14 of 14 and 6 of 6 on both builds |

## Known limits

- **macOS, Windows, web and real Chrome are unverified** (see the first table).
- *Include comments* follows the renderer's Hide all comments: comments and markup go; form fields and links are page furniture and stay.
- A region exported as a vector PDF sets the page's media and crop boxes to the region: content outside is hidden, not removed (it is still in the file).
- Lossy WebP uses libwebp (C, compiled from source); the web build offers lossless WebP only.
- The extension captures pages that scroll as a whole window; pages that scroll inside an inner element fall back to the visible area, labelled partial. Its WebP output is Chrome's lossy encoder; PNG and TIFF are lossless.
- The start-up update check is off: Folioscope has no release feed of its own. Help ▸ Check for updates still asks upstream's release list for Folioscope assets and finds none.
- The crate, package and binary names (`pdfkraft-*`, `pdfkraft`, `pdfkraft-cli`) are upstream's, kept so upstream changes merge; the bundle is Folioscope.app with executable Folioscope.
- The name Folioscope was not checked for trademarks.
- The macOS DMG opens with Finder's default window until `dmg-layout.DS_Store` is regenerated for the Folioscope volume (`packaging/macos/dmg/README.md`); the new Folioscope background picture is in place. Drag-to-install works either way.
- Comments in the test fixture show the author "PDFKraft" because the fixture was made with the upstream build.
- Upstream's own test `winit_carries_the_windows_11_monitor_scale_fix` fails on both upstream and Folioscope (see Test suites).

