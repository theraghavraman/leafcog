// Folioscope Capture service worker: takes captures of the tab the user is viewing when they use
// the toolbar button (activeTab gives temporary access to that tab only), then opens the preview.
// Everything stays on this computer: no network request is made.

import { captureFullPage, captureRegion, captureVisibleArea, TabChanged } from './lib/capture-core.js';
import { prune, putBlob, putCapture } from './lib/store.js';

let job = null; // { mode, tabId, token, progress }

function setBadge(text) {
  chrome.action.setBadgeBackgroundColor({ color: '#0F5E6E' }).catch(() => {});
  chrome.action.setBadgeText({ text }).catch(() => {});
}

function broadcast(msg) {
  chrome.runtime.sendMessage(msg).catch(() => {}); // the popup may be closed
}

const deps = {
  injectAgent: (tabId) => chrome.scripting.executeScript({ target: { tabId }, files: ['agent.js'] }),
  agent: async (tabId, method, args) => {
    const [r] = await chrome.scripting.executeScript({
      target: { tabId },
      func: (m, a) => window.__folioscopeAgent[m](a),
      args: [method, args ?? null],
    });
    return r?.result;
  },
  captureVisible: async (windowId) => {
    const url = await chrome.tabs.captureVisibleTab(windowId, { format: 'png' });
    return (await fetch(url)).blob(); // a data: URL, decoded locally
  },
  getTab: (tabId) => chrome.tabs.get(tabId),
  imageSize: async (blob) => {
    const bmp = await createImageBitmap(blob);
    const size = { width: bmp.width, height: bmp.height };
    bmp.close();
    return size;
  },
  putBlob,
  putCapture,
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  now: () => Date.now(),
  newId: () => crypto.randomUUID(),
  onProgress: (p) => {
    if (!job) return;
    job.progress = p;
    if (p.total > 1) setBadge(`${Math.round((100 * p.done) / p.total)}%`);
    broadcast({ type: 'progress', progress: p });
  },
};

async function start({ mode, tabId }) {
  if (job) return { ok: false, error: 'A capture is already running.' };
  const tab = await chrome.tabs.get(tabId);
  if (!/^(https?|file):/.test(tab.url || '')) {
    return { ok: false, error: "Chrome doesn't let extensions capture this kind of page (browser pages, the Web Store, other extensions)." };
  }
  job = { mode, tabId, token: { cancelled: false }, progress: null };
  broadcast({ type: 'started', mode });
  try {
    let rec;
    if (mode === 'visible') rec = await captureVisibleArea(deps, tab);
    else if (mode === 'region') rec = await captureRegion(deps, tab);
    else rec = await captureFullPage(deps, tab, job.token);
    if (!rec) return { ok: false, cancelled: true };
    await prune(5);
    await chrome.tabs.create({ url: chrome.runtime.getURL(`preview.html#${rec.id}`), index: tab.index + 1, openerTabId: tab.id });
    return { ok: true, id: rec.id, partial: rec.partial };
  } catch (e) {
    const error = e instanceof TabChanged ? `The capture stopped because ${e.message}.` : String(e?.message || e);
    return { ok: false, error };
  } finally {
    job = null;
    setBadge('');
    broadcast({ type: 'finished' });
  }
}

// For the real-browser test harness (extension/tests/run-in-chrome.mjs), which cannot click the
// toolbar button: the same start and cancel the popup uses.
globalThis.__folioscopeStart = start;
globalThis.__folioscopeCancel = () => {
  if (job) job.token.cancelled = true;
};

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (msg?.type === 'start') {
    start(msg).then(reply);
    return true;
  }
  if (msg?.type === 'cancel') {
    if (job) job.token.cancelled = true;
    reply({ ok: true });
    return false;
  }
  if (msg?.type === 'status') {
    reply(job ? { running: true, mode: job.mode, progress: job.progress } : { running: false });
    return false;
  }
  if (msg?.type === 'print') {
    // Print to PDF keeps selectable text: Chrome's own print dialog, "Save as PDF".
    chrome.scripting
      .executeScript({ target: { tabId: msg.tabId }, func: () => window.print() })
      .then(() => reply({ ok: true }))
      .catch((e) => reply({ ok: false, error: String(e?.message || e) }));
    return true;
  }
  return false;
});
