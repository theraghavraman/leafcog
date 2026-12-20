# Folioscope Capture (browser extension)

A small Chrome-compatible (Manifest V3) companion to the Folioscope PDF workbench. Click its button
to capture the **visible area**, a **selected region** or the **full scrollable page** of the tab you
are viewing, preview it, and save it on this computer as PNG (default, lossless), JPEG, WebP, TIFF
(lossless) or an image-based PDF. Or hand it to the workbench as a lossless PNG and import it as a
new page.

Nothing leaves your computer: the extension makes no network requests, has no analytics, and keeps
captures in its own local storage until you save or discard them (it keeps the newest five).

## Install (unpacked)

1. Unzip `folioscope-capture-extension.zip` somewhere permanent (Chrome loads it from there).
2. Open `chrome://extensions` (Edge: `edge://extensions`, Brave: `brave://extensions`).
3. Turn on **Developer mode** (top right).
4. Click **Load unpacked** and choose the unzipped `folioscope-capture` folder (the one that holds
   `manifest.json`).
5. Pin it: puzzle-piece icon ▸ pin **Folioscope Capture**. The shortcut **Alt+Shift+S** opens it.

## Use

- **Visible area**: what you see now, at your screen's pixel density, without the scrollbar.
- **Select a region**: the popup closes and you drag a rectangle on the page (Esc cancels).
- **Full page**: scrolls the page section by section. The toolbar badge shows progress; **Cancel**
  in the popup, or **Esc** on the page, stops it. Before scrolling it takes a visible-area
  snapshot, loads lazy images, hides fixed headers and pins sticky bars after the first section,
  and afterwards puts the page back exactly where it was. It checks before and after every shot
  that the same tab is still the active one on the same address; if you switch tabs or the page
  navigates, it stops and labels the result **partial**. A partial result can be saved as it is,
  or you can **Save the visible area instead**. Very tall pages stop at the safe limit
  (200 megapixels or 400 sections) and say so.
- **Print to PDF**: opens Chrome's print dialog for the page; choose **Save as PDF** for a PDF
  with selectable text. Capture-based PDFs are always labelled image-based.

The preview shows the captured pixel dimensions and the output dimensions. **Native** means the
captured pixels one for one; 200% or a larger custom width is labelled **upscaled** (enlarged, not a
native high-resolution capture). For more real pixels, capture at a higher pixel density (zoom the
browser in, or use a HiDPI display). JPEG and WebP have a quality slider; PNG and TIFF are lossless.
Image-based PDFs can be one long page or paginated (A4 or Letter). Outputs that a format can't hold
(WebP over 16,383 px on a side, a JPEG larger than a canvas) get a clear message and a suggestion.

### Into the workbench

**Send to Folioscope** saves the capture as a lossless PNG (with its resolution, 96 dpi × the pixel
density, in the file) plus a small `.json` note, in `Downloads/Folioscope Captures/`. In Folioscope,
choose **Pages ▸ Import capture as page…**: the file dialog opens in that folder, and each capture is
inserted after the current page as an image-based page sized from its resolution (undoable).

## Permissions

| Permission | Why |
|---|---|
| `activeTab` | Temporary access to the tab you clicked the button on, only then; no access to any other site. |
| `scripting` | Runs the capture helper (`agent.js`) in that tab: measure, scroll, hide fixed headers, region picker, restore. |
| `downloads` | Saves the file you choose (and the Send to Folioscope handoff) to your Downloads. |

Chrome does not let any extension capture its own pages (`chrome://…`, the Web Store, other
extensions' pages); the popup says so if you try.

## Known limits

- Pages that scroll inside an inner element (many web apps) instead of the whole window are captured
  as the visible area, labelled partial.
- WebP is lossy (Chrome's encoder); use PNG or TIFF when every pixel matters.
- Content that changes as you scroll (animations, auto-playing carousels, infinite feeds that keep
  growing) is captured as it was at each scroll position; the height is fixed after the lazy-image pass.

## Tests

`node --test tests/extension.test.mjs` runs the capture logic against a simulated tab (pixel
densities 1 and 2, fixed headers, lazy images, cancel, tab switch, navigation, non-scrolling and very
tall pages) and the encoders. `tests/run-in-chrome.mjs` checks the real extension in Chrome for
Testing (see the top of that file); it needs a Chrome download and was not run where this release
was built.
