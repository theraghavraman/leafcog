# Feature parity: upstream PDFKraft vs Folioscope

Built and run on Linux x86_64 (Ubuntu 24.04, Rust 1.97, X virtual framebuffer with Mesa llvmpipe). **Engine** = the feature driven headlessly through each build's own `pdfkraft-cli` automation tools, the result saved, reopened in a fresh process and, where useful, checked with poppler (an independent reader). **Window** = the desktop app itself, started under the virtual display and driven through its control channel (`--control`), with screenshots. Both columns were run twice: on the upstream build (commit 66106b8) and on the Folioscope build, with the same scripts (`tools/parity.py`, `tools/gui_check.py`).

| Feature | Upstream engine | Upstream window | Folioscope engine | Folioscope window | Evidence (Folioscope run) |
|---|---|---|---|---|---|
| Open PDF | ✅ pass | ✅ pass | ✅ pass | ✅ pass | doc_open: 5 pages, editable=True; window: window shows gui-fixture.pdf with 5 pages (folioscope-01-open.png) |
| Page navigation | ✅ pass | ✅ pass | ✅ pass | ✅ pass | page_render pages 1-5 at 72 dpi: [(612, 792), (792, 612), (792, 612), (612, 792), (612, 792)] (rotated pages swap); window: set page 3 → current page 3 (folioscope-02-page3.png) |
| Zoom | ✅ pass | ✅ pass | ✅ pass | ✅ pass | page 1 at 36/72/144/288 dpi: [(306, 396), (612, 792), (1224, 1584), (2448, 3168)]; window: zoom set to 200% → 200.0% (folioscope-03-zoom200.png) |
| Search (Latin and Khmer) | ✅ pass | ✅ pass | ✅ pass | ✅ pass | 'quick brown' on pages [1, 2, 3, 5]; Khmer 'ខ្មែរ' on pages [1]; window: find bar open with 'quick brown' typed and Enter pressed (folioscope-05-search.png) |
| Page thumbnails | ✅ pass | ✅ pass | ✅ pass | ✅ pass | render_preview (thumbnail size, 128 px) returned images for pages 1 and 2; window: Pages panel open, 5 thumbnails drawn (folioscope-04-thumbnails.png) |
| Reorder pages | ✅ pass | — (engine only) | ✅ pass | — (engine only) | moved page 5 (rotate 180) to 1; reopened rotations [180, 0, 90, 270, 0] |
| Rotate pages | ✅ pass | ✅ pass | ✅ pass | ✅ pass | rotated pages 1 and 4 by 90; reopened rotations [90, 90, 270, 90, 180]; window: rotate → dirty=True; undo → dirty=False; rotate + save → dirty=False, saved page 1 rotation (pdfinfo) = 90 |
| Merge files | ✅ pass | — (engine only) | ✅ pass | — (engine only) | combined fixture (5) + base (5): 10 pages (pdfinfo) |
| Split file | ✅ pass | — (engine only) | ✅ pass | — (engine only) | split every 2: ['fixture-part1.pdf', 'fixture-part2.pdf', 'fixture-part3.pdf'] with [2, 2, 1] pages |
| Annotations (comments) | ✅ pass | — (engine only) | ✅ pass | — (engine only) | comments before 6, after add + save + reopen 7 |
| Text insertion, Khmer, save + reopen | ✅ pass | — (engine only) | ✅ pass | — (engine only) | Khmer 'សាកល្បងរក្សាទុក ក្រុមហ៊ុន ស្ត្រី' added, saved, reopened: found by text_extract=True, by poppler pdftotext=True |
| Forms (fill, save, reopen) | ✅ pass | — (engine only) | ✅ pass | — (engine only) | reopened field values {'full_name': 'Dara Sok', 'agree': True} |
| Undo | ✅ pass | ✅ pass | ✅ pass | ✅ pass | rotate page 1 then undo ('Rotate page'); saved rotation of page 1: 0; window: rotate → dirty=True; undo → dirty=False; rotate + save → dirty=False, saved page 1 rotation (pdfinfo) = 90 |
| Save (incremental and full) | ✅ pass | ✅ pass | ✅ pass | ✅ pass | incremental and full saves reopen in poppler with 5 and 5 pages; added text present=True; window: rotate → dirty=True; undo → dirty=False; rotate + save → dirty=False, saved page 1 rotation (pdfinfo) = 90 |

The Khmer sample (`ភាសាខ្មែរ សួស្តី ពិភពលោក`, `ជើង ក្រុង ស្ត្រី ឯកសារ`, and `សាកល្បងរក្សាទុក ក្រុមហ៊ុន ស្ត្រី` in the save test) is written with PDFKraft's bundled Noto Sans Khmer and Khmer OS Battambang, saved, reopened, and found again by both the app's own text extraction and poppler's `pdftotext`.

Not claimed: reorder, merge, split, annotations, text insertion and forms were verified at engine level only (the same engine the window calls), not by clicking through their window panels. Upstream's own interface test suite (`pdfkraft-ui-egui`) was also run on the Folioscope build; see TEST_REPORT.md.
