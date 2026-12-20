// Node tests for Folioscope Capture's browser-independent parts: the capture orchestration
// against a simulated tab (scrolling, fixed headers, lazy images, cancel, tab switches, very tall
// pages, pixel density 1 and 2), the stitching arithmetic at pixel level, and the encoders.
// Run: node --test extension/tests/   (writes sample files to $FOLIOSCOPE_TEST_OUT if set)
import assert from 'node:assert/strict';
import { test } from 'node:test';
import fs from 'node:fs';
import path from 'node:path';

import { captureFullPage, captureRegion, captureVisibleArea } from '../folioscope-capture/lib/capture-core.js';
import { encodeImagePdf, encodePngStreaming, encodeTiff, packBits, unpackBits, withPhys, pngInfo, crc32 } from '../folioscope-capture/lib/encoders.js';
import { LIMITS, fullPagePlan, outputSize, paginate, placeSection, scalingOf, sectionStops, formatProblem } from '../folioscope-capture/lib/layout.js';

const OUT = process.env.FOLIOSCOPE_TEST_OUT;
if (OUT) fs.mkdirSync(OUT, { recursive: true });

/** A simulated tab: a page `height` CSS px tall with a fixed header and lazy images. */
function simulatedTab({ width = 1280, viewport = 720, height = 5000, dpr = 1, scrollbar = 15, startY = 1234, scrolls = true } = {}) {
  const page = {
    scrollX: 0,
    scrollY: startY,
    fixedHidden: false,
    stickyPinned: false,
    lazyLoaded: false,
    smoothOff: false,
    escWatch: false,
    styleChanges: 0,
    height,
  };
  const tab = { id: 7, windowId: 3, active: true, url: 'https://example.test/tall', title: 'Tall test page', index: 0 };
  const shots = [];
  const blobs = new Map();
  const records = [];
  let clock = 0;
  const maxY = () => Math.max(0, page.height - viewport);
  const agentImpl = {
    measure: () => ({ url: tab.url, title: tab.title, dpr, innerWidth: width, innerHeight: viewport, clientWidth: width - scrollbar, clientHeight: viewport, scrollX: page.scrollX, scrollY: page.scrollY, scrollWidth: width - scrollbar, scrollHeight: scrolls ? page.height : viewport, canScroll: scrolls }),
    prepare: () => {
      page.smoothOff = true;
      page.lazyLoaded = true;
      page.styleChanges++;
      page.scrollY = 0;
      return { ...agentImpl.measure(), unloadedImages: 0 };
    },
    watchEsc: () => (page.escWatch = true),
    hideFixed: () => {
      page.fixedHidden = true;
      page.stickyPinned = true;
      page.styleChanges += 2;
      return 2;
    },
    scrollToY: (y) => {
      page.scrollY = Math.min(Math.max(0, y), maxY());
      return { scrollY: page.scrollY, scrollHeight: page.height };
    },
    restore: () => {
      page.fixedHidden = false;
      page.stickyPinned = false;
      page.smoothOff = false;
      page.escWatch = false;
      page.styleChanges = 0;
      page.scrollY = startY;
      return { restored: true, scrollX: 0, scrollY: page.scrollY };
    },
    selectRegion: () => ({ x: 100, y: 50, width: 300, height: 200 }),
    waitForFrames: () => true,
  };
  const deps = {
    injectAgent: async () => {},
    agent: async (_id, m, a) => agentImpl[m](a),
    captureVisible: async () => {
      // A shot is the viewport at the current scroll, in device pixels, scrollbar included.
      const shot = { width: Math.round(width * dpr), height: Math.round(viewport * dpr), scrollY: page.scrollY, fixedVisible: !page.fixedHidden, lazyLoaded: page.lazyLoaded, at: clock };
      shots.push(shot);
      return shot;
    },
    getTab: async () => ({ ...tab }),
    imageSize: async (b) => ({ width: b.width, height: b.height }),
    putBlob: async (k, b) => blobs.set(k, b),
    putCapture: async (r) => records.push(r),
    sleep: async (ms) => {
      clock += ms;
    },
    now: () => clock,
    newId: (() => {
      let n = 0;
      return () => `id${++n}`;
    })(),
    onProgress: () => {},
  };
  return { page, tab, deps, shots, blobs, records, agentImpl };
}

/** Rebuild the output rows from the sections, as the preview's canvas copy does, and check each
 * output row came from the page row it should show. */
function checkStitch(rec, blobs, dpr) {
  const owner = new Array(rec.height).fill(null);
  for (const s of rec.sections) {
    const shot = blobs.get(s.key);
    for (let r = 0; r < s.h; r++) {
      const outRow = s.dy + r;
      assert.equal(owner[outRow], null, `output row ${outRow} drawn twice`);
      // Which page row (device px) this row of the shot shows.
      const pageRow = Math.round(shot.scrollY * dpr) + s.sy + r;
      owner[outRow] = pageRow;
    }
  }
  owner.forEach((p, row) => assert.equal(p, row, `output row ${row} shows page row ${p}`));
}

for (const dpr of [1, 2]) {
  test(`full page at pixel density ${dpr}: every row once, fixed header only in the first section, page restored`, async () => {
    const sim = simulatedTab({ dpr });
    const rec = await captureFullPage(sim.deps, sim.tab);
    assert.equal(rec.partial, null);
    assert.equal(rec.width, (1280 - 15) * dpr, 'scrollbar cropped');
    assert.equal(rec.height, 5000 * dpr);
    checkStitch(rec, sim.blobs, dpr);
    const sectionShots = rec.sections.map((s) => sim.blobs.get(s.key));
    assert.equal(sectionShots[0].fixedVisible, true);
    assert.ok(sectionShots.slice(1).every((s) => !s.fixedVisible), 'fixed header hidden after the first section');
    assert.ok(sectionShots.every((s) => s.lazyLoaded), 'lazy images loaded before the sections');
    assert.equal(sim.page.scrollY, 1234, 'scroll position restored');
    assert.equal(sim.page.styleChanges, 0, 'style changes undone');
    assert.equal(sim.page.fixedHidden, false);
    // Chrome allows two captureVisibleTab calls a second.
    for (let i = 1; i < sim.shots.length; i++) assert.ok(sim.shots[i].at - sim.shots[i - 1].at >= LIMITS.minCaptureIntervalMs);
    assert.equal(sim.blobs.get(rec.visibleKey).scrollY, 1234, 'visible-area fallback taken at the starting scroll');
  });
}

test('cancelling mid-way gives a labelled partial capture and restores the page', async () => {
  const sim = simulatedTab({ height: 20000 });
  const token = { cancelled: false };
  const realScroll = sim.agentImpl.scrollToY;
  let n = 0;
  sim.agentImpl.scrollToY = (y) => {
    if (++n === 4) token.cancelled = true;
    return realScroll(y);
  };
  const rec = await captureFullPage(sim.deps, sim.tab, token);
  assert.match(rec.partial, /^Cancelled after 4 of \d+ sections/);
  assert.equal(rec.height, 4 * 720);
  checkStitch(rec, sim.blobs, 1);
  assert.equal(sim.page.scrollY, 1234);
  assert.equal(sim.page.styleChanges, 0);
  assert.ok(rec.visibleKey);
});

test('switching tabs during capture stops it, labels it, and restores the page', async () => {
  const sim = simulatedTab({ height: 9000 });
  let calls = 0;
  sim.deps.getTab = async () => ({ ...sim.tab, active: ++calls < 6 });
  const rec = await captureFullPage(sim.deps, sim.tab);
  assert.match(rec.partial, /another tab became active/);
  checkStitch(rec, sim.blobs, 1);
  assert.equal(sim.page.scrollY, 1234);
});

test('navigating away during capture is detected', async () => {
  const sim = simulatedTab({ height: 9000 });
  let calls = 0;
  sim.deps.getTab = async () => ({ ...sim.tab, url: ++calls < 4 ? sim.tab.url : 'https://example.test/other' });
  const rec = await captureFullPage(sim.deps, sim.tab);
  assert.match(rec.partial, /moved to another page/);
});

test('a page that does not scroll falls back to the visible area, labelled', async () => {
  const sim = simulatedTab({ scrolls: false });
  const rec = await captureFullPage(sim.deps, sim.tab);
  assert.match(rec.partial, /doesn't scroll/);
  assert.equal(rec.sections.length, 1);
  assert.equal(rec.sections[0].key, rec.visibleKey);
});

test('very tall pages stop at the safe limit and say so', async () => {
  const sim = simulatedTab({ height: 400_000, dpr: 2 });
  const rec = await captureFullPage(sim.deps, sim.tab);
  assert.match(rec.partial, /safe limit/);
  assert.ok(rec.width * rec.height <= LIMITS.maxPixels);
  checkStitch(rec, sim.blobs, 2);
  assert.equal(sim.page.scrollY, 1234);
});

test('visible area and region use the captured pixels at the tab density', async () => {
  for (const dpr of [1, 2]) {
    const sim = simulatedTab({ dpr });
    const v = await captureVisibleArea(sim.deps, sim.tab);
    assert.deepEqual([v.width, v.height], [(1280 - 15) * dpr, 720 * dpr]);
    const r = await captureRegion(sim.deps, sim.tab);
    assert.deepEqual([r.width, r.height, r.sections[0].sx, r.sections[0].sy], [300 * dpr, 200 * dpr, 100 * dpr, 50 * dpr]);
  }
});

test('layout arithmetic', () => {
  assert.deepEqual(sectionStops(2000, 720), [0, 720, 1280]);
  assert.deepEqual(sectionStops(500, 720), [0]);
  assert.deepEqual(placeSection({ scrollYCss: 1280, scale: 2, captureHeight: 1440, coveredTo: 2880, outputHeight: 4000 }), { srcY: 320, destY: 2880, height: 1120 });
  assert.equal(placeSection({ scrollYCss: 0, scale: 1, captureHeight: 10, coveredTo: 10, outputHeight: 10 }), null);
  assert.equal(scalingOf({ width: 10, height: 10 }, { width: 20, height: 20 }), 'upscaled');
  assert.equal(scalingOf({ width: 10, height: 10 }, { width: 10, height: 10 }), 'native');
  assert.equal(scalingOf({ width: 10, height: 10 }, { width: 5, height: 5 }), 'downscaled');
  assert.deepEqual(outputSize({ width: 1000, height: 3000 }, { width: 500 }), { width: 500, height: 1500 });
  assert.deepEqual(paginate(100, 300, 1.414).map((b) => b.height), [141, 141, 18]);
  assert.match(formatProblem('webp', { width: 1000, height: 20000 }), /WebP/);
  assert.match(formatProblem('png', { width: 20000, height: 20000 }), /safe limit/);
  assert.equal(formatProblem('png', { width: 2000, height: 30000 }), null);
  const plan = fullPagePlan({ cssWidth: 1265, cssHeight: 100_000, viewportHeightCss: 720, scale: 2 });
  assert.ok(plan.partialReason && plan.height * plan.width <= LIMITS.maxPixels);
});

test('PackBits round trip', () => {
  for (const data of [new Uint8Array([1, 1, 1, 1, 2, 3, 4, 4, 4, 5]), new Uint8Array(1000).fill(7), Uint8Array.from({ length: 999 }, (_, i) => (i * 37) % 251)]) {
    assert.deepEqual(unpackBits(packBits(data), data.length), data);
  }
});

function gradient(width, height, alpha = 255) {
  const px = new Uint8ClampedArray(width * height * 4);
  for (let y = 0; y < height; y++)
    for (let x = 0; x < width; x++) {
      const i = (y * width + x) * 4;
      px[i] = x % 256;
      px[i + 1] = y % 256;
      px[i + 2] = (x * 7 + y * 3) % 256;
      px[i + 3] = alpha === 255 ? 255 : (x + y) % 256;
    }
  return { rows: async (y0, y1) => px.subarray(y0 * width * 4, y1 * width * 4), px };
}

test('encoders write files with the right dimensions (decoded by Python in the test report)', async () => {
  const w = 333, h = 1200;
  const g = gradient(w, h);
  const png = await encodePngStreaming({ width: w, height: h, rows: g.rows, opaque: true, dpi: 192, band: 100 });
  assert.deepEqual(pngInfo(png), { width: w, height: h, bitDepth: 8, colorType: 2 });
  const ga = gradient(64, 48, 0);
  const pnga = await encodePngStreaming({ width: 64, height: 48, rows: ga.rows, opaque: false, dpi: 96 });
  assert.equal(pngInfo(pnga).colorType, 6);
  const tif = await encodeTiff({ width: w, height: h, rows: g.rows, opaque: true, dpi: 192 });
  assert.equal(String.fromCharCode(tif[0], tif[1]), 'II');
  const tifa = await encodeTiff({ width: 64, height: 48, rows: ga.rows, opaque: false, dpi: 96 });
  const pages = paginate(w, h, 297 / 210).map((b) => ({ width: w, height: b.height, rows: (a, c) => g.rows(b.y + a, b.y + c) }));
  const pdf = await encodeImagePdf({ pages, dpi: 192, title: 'Test capture' });
  const long = await encodeImagePdf({ pages: [{ width: w, height: h, rows: g.rows }], dpi: 192, title: 'Test capture' });
  assert.equal(new TextDecoder().decode(pdf.subarray(0, 8)), '%PDF-1.7');
  // pHYs insertion keeps a valid file.
  const re = withPhys(png, 96);
  assert.deepEqual(pngInfo(re), pngInfo(png));
  assert.equal((crc32(new TextEncoder().encode('IEND')) ^ 0xffffffff) >>> 0, 0xae426082);
  if (OUT) {
    fs.writeFileSync(path.join(OUT, 'stream.png'), png);
    fs.writeFileSync(path.join(OUT, 'stream-alpha.png'), pnga);
    fs.writeFileSync(path.join(OUT, 'packbits.tif'), tif);
    fs.writeFileSync(path.join(OUT, 'packbits-alpha.tif'), tifa);
    fs.writeFileSync(path.join(OUT, 'paginated-a4.pdf'), pdf);
    fs.writeFileSync(path.join(OUT, 'long.pdf'), long);
    fs.writeFileSync(path.join(OUT, 'gradient.rgba'), Buffer.from(g.px));
    fs.writeFileSync(path.join(OUT, 'gradient-alpha.rgba'), Buffer.from(ga.px));
  }
});
