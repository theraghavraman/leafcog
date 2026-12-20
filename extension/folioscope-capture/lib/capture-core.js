// Folioscope Capture: how a capture is taken, with every browser call passed in (`deps`) so the
// same code runs in the service worker and in Node tests with a simulated tab.
//
// deps: {
//   injectAgent(tabId), agent(tabId, method, args) → result,
//   captureVisible(windowId) → PNG Blob of the tab's visible area,
//   getTab(tabId) → {id, windowId, active, url, discarded},
//   imageSize(blob) → {width, height},
//   putBlob(key, blob), putCapture(record),
//   sleep(ms), now() → ms, newId() → string,
//   onProgress({phase, done, total, message}),
// }
// A record lists sections {key, sx, sy, w, h, dx, dy}: copy (sx, sy, w, h) of the stored image
// `key` to (dx, dy) in an output `width` × `height` pixels. Pixels are copied, never resampled.

import { LIMITS, fullPagePlan, placeSection, sectionStops } from './layout.js';

export class TabChanged extends Error {}

function sameTab(start, now) {
  return now && !now.discarded && now.active && now.windowId === start.windowId && now.url === start.url;
}

async function ensureTab(deps, start) {
  const now = await deps.getTab(start.id).catch(() => null);
  if (!sameTab(start, now)) {
    const why = !now ? 'the tab was closed' : now.url !== start.url ? 'the tab moved to another page' : 'another tab became active';
    throw new TabChanged(why);
  }
}

/** captureVisibleTab, keeping under Chrome's two-per-second limit and retrying once if hit. */
async function shoot(deps, windowId, state) {
  const wait = state.lastShot + LIMITS.minCaptureIntervalMs - deps.now();
  if (wait > 0) await deps.sleep(wait);
  try {
    const blob = await deps.captureVisible(windowId);
    state.lastShot = deps.now();
    return blob;
  } catch (e) {
    if (!/MAX_CAPTURE_VISIBLE_TAB_CALLS_PER_SECOND|quota/i.test(String(e && e.message))) throw e;
    await deps.sleep(1000);
    const blob = await deps.captureVisible(windowId);
    state.lastShot = deps.now();
    return blob;
  }
}

function baseRecord(deps, kind, m, tab) {
  return { id: deps.newId(), kind, url: tab.url, title: m.title || tab.title || '', createdAt: deps.now(), partial: null, sections: [] };
}

/** The visible area of the tab as it is now (without the vertical scrollbar). */
export async function captureVisibleArea(deps, tab) {
  await deps.injectAgent(tab.id);
  const m = await deps.agent(tab.id, 'measure');
  await ensureTab(deps, tab);
  const state = { lastShot: 0 };
  const blob = await shoot(deps, tab.windowId, state);
  const size = await deps.imageSize(blob);
  const scale = size.width / m.innerWidth;
  const w = Math.min(size.width, Math.round(m.clientWidth * scale));
  const h = Math.min(size.height, Math.round(m.clientHeight * scale));
  const key = deps.newId();
  await deps.putBlob(key, blob);
  const rec = { ...baseRecord(deps, 'visible', m, tab), scale, dpr: m.dpr, cssWidth: m.clientWidth, cssHeight: m.clientHeight, width: w, height: h };
  rec.sections = [{ key, sx: 0, sy: 0, w, h, dx: 0, dy: 0 }];
  rec.visibleKey = key;
  rec.scrollY = m.scrollY;
  await deps.putCapture(rec);
  return rec;
}

/** A region the user drags on the visible page. Resolves to null when they press Esc. */
export async function captureRegion(deps, tab) {
  await deps.injectAgent(tab.id);
  const rect = await deps.agent(tab.id, 'selectRegion');
  if (!rect) return null;
  await deps.agent(tab.id, 'waitForFrames');
  const m = await deps.agent(tab.id, 'measure');
  await ensureTab(deps, tab);
  const blob = await shoot(deps, tab.windowId, { lastShot: 0 });
  const size = await deps.imageSize(blob);
  const scale = size.width / m.innerWidth;
  const sx = Math.max(0, Math.round(rect.x * scale));
  const sy = Math.max(0, Math.round(rect.y * scale));
  const w = Math.max(1, Math.min(size.width - sx, Math.round(rect.width * scale)));
  const h = Math.max(1, Math.min(size.height - sy, Math.round(rect.height * scale)));
  const key = deps.newId();
  await deps.putBlob(key, blob);
  const rec = { ...baseRecord(deps, 'region', m, tab), scale, dpr: m.dpr, cssWidth: rect.width, cssHeight: rect.height, width: w, height: h };
  rec.sections = [{ key, sx, sy, w, h, dx: 0, dy: 0 }];
  rec.visibleKey = key;
  rec.region = rect;
  await deps.putCapture(rec);
  return rec;
}

/**
 * The full scrollable page: a visible-area snapshot first (the fallback), then lazy images
 * loaded, then one section per viewport height, fixed and sticky elements hidden after the
 * first. The page's scroll position and every style change are restored in all cases.
 * `token.cancelled` stops it between sections; the result is then labelled partial.
 */
export async function captureFullPage(deps, tab, token = { cancelled: false }) {
  await deps.injectAgent(tab.id);
  const state = { lastShot: 0 };
  const m0 = await deps.agent(tab.id, 'measure');
  await ensureTab(deps, tab);
  deps.onProgress?.({ phase: 'visible', done: 0, total: 1, message: 'Capturing the visible area' });
  const visible = await shoot(deps, tab.windowId, state);
  const vsize = await deps.imageSize(visible);
  const scale = vsize.width / m0.innerWidth;
  const visibleKey = deps.newId();
  await deps.putBlob(visibleKey, visible);
  const rec = {
    ...baseRecord(deps, 'full', m0, tab),
    scale,
    dpr: m0.dpr,
    visibleKey,
    visibleSize: { width: Math.min(vsize.width, Math.round(m0.clientWidth * scale)), height: Math.min(vsize.height, Math.round(m0.clientHeight * scale)) },
    startScroll: { x: m0.scrollX, y: m0.scrollY },
  };
  let restoredAt = null;
  try {
    deps.onProgress?.({ phase: 'prepare', done: 0, total: 1, message: 'Loading lazy images' });
    const m = await deps.agent(tab.id, 'prepare', { lazyPass: true });
    await deps.agent(tab.id, 'watchEsc');
    rec.cssWidth = m.clientWidth;
    rec.cssHeight = m.scrollHeight;
    if (!m.canScroll) {
      rec.partial = "This page doesn't scroll as a whole (its content may sit in an inner scrolling area), so only the visible area was captured.";
      rec.width = rec.visibleSize.width;
      rec.height = rec.visibleSize.height;
      rec.sections = [{ key: visibleKey, sx: 0, sy: 0, w: rec.width, h: rec.height, dx: 0, dy: 0 }];
      return rec;
    }
    const plan = fullPagePlan({ cssWidth: m.clientWidth, cssHeight: m.scrollHeight, viewportHeightCss: m.clientHeight, scale });
    rec.width = plan.width;
    rec.planned = plan.height;
    if (plan.partialReason) rec.partial = plan.partialReason;
    const stops = sectionStops(plan.cssHeightAllowed, m.clientHeight);
    const captureHeight = Math.round(m.clientHeight * scale);
    let covered = 0;
    for (let i = 0; i < stops.length; i++) {
      if (token.cancelled) {
        rec.partial = `Cancelled after ${i} of ${stops.length} sections; the top ${covered} pixels were captured.`;
        break;
      }
      try {
        await ensureTab(deps, tab);
      } catch (e) {
        rec.partial = `Stopped after ${i} of ${stops.length} sections because ${e.message}; the top ${covered} pixels were captured.`;
        break;
      }
      if (i === 1) await deps.agent(tab.id, 'hideFixed');
      const at = await deps.agent(tab.id, 'scrollToY', stops[i]);
      deps.onProgress?.({ phase: 'sections', done: i, total: stops.length, message: `Section ${i + 1} of ${stops.length}` });
      const blob = await shoot(deps, tab.windowId, state);
      // The shot must be of the intended tab: check again after it.
      try {
        await ensureTab(deps, tab);
      } catch (e) {
        rec.partial = `Stopped after ${i} of ${stops.length} sections because ${e.message}; the top ${covered} pixels were captured.`;
        break;
      }
      const size = await deps.imageSize(blob);
      const place = placeSection({ scrollYCss: at.scrollY, scale, captureHeight: Math.min(captureHeight, size.height), coveredTo: covered, outputHeight: plan.height });
      if (place) {
        const key = deps.newId();
        await deps.putBlob(key, blob);
        rec.sections.push({ key, sx: 0, sy: place.srcY, w: Math.min(plan.width, size.width), h: place.height, dx: 0, dy: place.destY });
        covered = place.destY + place.height;
      }
      if (covered >= plan.height) break;
    }
    if (!rec.partial && covered < plan.height) {
      rec.partial = `The page stopped scrolling early; the top ${covered} of ${plan.height} pixels were captured.`;
    }
    rec.height = covered;
    deps.onProgress?.({ phase: 'sections', done: stops.length, total: stops.length, message: 'Done' });
  } finally {
    try {
      restoredAt = await deps.agent(tab.id, 'restore');
    } catch {
      restoredAt = null;
    }
    rec.restored = restoredAt;
    if (rec.sections.length === 0 && rec.kind === 'full') {
      // Nothing beyond the snapshot: offer the visible area.
      rec.width = rec.visibleSize.width;
      rec.height = rec.visibleSize.height;
      rec.sections = [{ key: visibleKey, sx: 0, sy: 0, w: rec.width, h: rec.height, dx: 0, dy: 0 }];
      rec.partial = rec.partial || 'Only the visible area could be captured.';
      rec.onlyVisible = true;
    }
    await deps.putCapture(rec);
  }
  return rec;
}
