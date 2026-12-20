// Real-browser check of Folioscope Capture in Chrome for Testing, for your own computer.
// It was NOT run in the build environment (no Chrome could be downloaded there).
//
//   cd extension/tests && npm install puppeteer@24 && node run-in-chrome.mjs
//
// What it does, at device pixel ratio 1 and 2:
//   1. loads the extension from a temporary copy whose manifest adds "<all_urls>" host access
//      (test only: a script can't click the toolbar button, which is what grants activeTab);
//   2. serves fixture-page/ (a 17,000 px page with a fixed header, a sticky bar, a fixed button,
//      native and JavaScript lazy images) on localhost and scrolls it to y = 1500;
//   3. takes a visible-area and a full-page capture through the service worker, hands the full
//      page over as a lossless PNG (the "Send to Folioscope" path) and checks its decoded size;
//   4. checks the page is back at y = 1500 with no inline styles left on the fixed header;
//   5. starts another full-page capture and cancels it, expecting a labelled partial result.
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import puppeteer from 'puppeteer';

const here = path.dirname(fileURLToPath(import.meta.url));
const src = path.join(here, '..', 'folioscope-capture');
const ext = fs.mkdtempSync(path.join(os.tmpdir(), 'folioscope-ext-'));
fs.cpSync(src, ext, { recursive: true });
const manifest = JSON.parse(fs.readFileSync(path.join(ext, 'manifest.json'), 'utf8'));
manifest.host_permissions = ['<all_urls>'];
fs.writeFileSync(path.join(ext, 'manifest.json'), JSON.stringify(manifest, null, 2));

const root = path.join(here, 'fixture-page');
const server = http.createServer((req, res) => {
  const p = path.join(root, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/$/, '/index.html'));
  if (!p.startsWith(root) || !fs.existsSync(p)) return res.writeHead(404).end();
  res.writeHead(200, { 'content-type': p.endsWith('.png') ? 'image/png' : 'text/html; charset=utf-8' }).end(fs.readFileSync(p));
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const url = `http://127.0.0.1:${server.address().port}/`;
const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'} ${name}: ${detail}`);
};

for (const dpr of [1, 2]) {
  const downloads = fs.mkdtempSync(path.join(os.tmpdir(), 'folioscope-dl-'));
  const browser = await puppeteer.launch({
    headless: 'new',
    args: [`--disable-extensions-except=${ext}`, `--load-extension=${ext}`, `--force-device-scale-factor=${dpr}`, '--window-size=1280,800'],
    defaultViewport: null,
  });
  try {
    const page = await browser.newPage();
    await page.goto(url, { waitUntil: 'load' });
    await page.evaluate(() => window.scrollTo(0, 1500));
    const sw = await (await browser.waitForTarget((t) => t.type() === 'service_worker' && t.url().includes('background.js'))).worker();
    const cdp = await browser.target().createCDPSession();
    await cdp.send('Browser.setDownloadBehavior', { behavior: 'allow', downloadPath: downloads, eventsEnabled: true });
    const tabId = await sw.evaluate(async (u) => (await chrome.tabs.query({ url: u + '*' }))[0].id, url);
    const m = await page.evaluate(() => ({ cw: document.documentElement.clientWidth, ch: document.documentElement.clientHeight, sh: document.documentElement.scrollHeight }));

    const vis = await sw.evaluate((id) => globalThis.__folioscopeStart({ mode: 'visible', tabId: id }), tabId);
    const visRec = vis.ok && (await readRecord(browser, vis.id));
    check(`visible area @${dpr}x`, !!visRec && visRec.width === Math.round(m.cw * dpr) && visRec.height === Math.round(m.ch * dpr), JSON.stringify(visRec && { w: visRec.width, h: visRec.height }));

    const full = await sw.evaluate((id) => globalThis.__folioscopeStart({ mode: 'full', tabId: id }), tabId);
    const rec = full.ok && (await readRecord(browser, full.id));
    check(`full page @${dpr}x`, !!rec && !rec.partial && rec.width === Math.round(m.cw * dpr) && rec.height === Math.round(m.sh * dpr), JSON.stringify(rec && { w: rec.width, h: rec.height, partial: rec.partial, sections: rec.sections.length }));
    const after = await page.evaluate(() => ({ y: window.scrollY, header: document.querySelector('header').getAttribute('style'), nav: document.querySelector('nav').getAttribute('style') }));
    check(`page restored @${dpr}x`, after.y === 1500 && !after.header && !after.nav, JSON.stringify(after));

    // Hand it over (lossless PNG) from the preview page and check the decoded size.
    const preview = await (await browser.waitForTarget((t) => t.url().includes(`preview.html#${full.id}`))).page();
    await preview.waitForFunction(() => document.getElementById('src-dims').textContent.length > 0, { timeout: 60000 });
    await preview.click('#handoff');
    const png = await waitForFile(path.join(downloads, 'Folioscope Captures'), '.png');
    const buf = fs.readFileSync(png);
    const size = { w: buf.readUInt32BE(16), h: buf.readUInt32BE(20) };
    check(`handoff PNG @${dpr}x`, size.w === rec.width && size.h === rec.height, `${path.basename(png)} ${size.w}×${size.h}`);

    // Cancel a capture part-way.
    await page.bringToFront();
    const pending = sw.evaluate((id) => globalThis.__folioscopeStart({ mode: 'full', tabId: id }), tabId);
    await new Promise((r) => setTimeout(r, 4000));
    await sw.evaluate(() => globalThis.__folioscopeCancel());
    const cancelled = await pending;
    const crec = cancelled.ok && (await readRecord(browser, cancelled.id));
    const after2 = await page.evaluate(() => window.scrollY);
    check(`cancel @${dpr}x`, !!crec && /Cancelled/.test(crec.partial || '') && after2 === 1500, JSON.stringify(crec && { partial: crec.partial, h: crec.height, scrollY: after2 }));
  } finally {
    await browser.close();
  }
}
server.close();
fs.writeFileSync(path.join(here, 'chrome-results.json'), JSON.stringify(results, null, 1));
console.log(`${results.filter((r) => r.ok).length}/${results.length} passed`);

async function readRecord(browser, id) {
  const target = await browser.waitForTarget((t) => t.url().includes(`preview.html#${id}`), { timeout: 60000 });
  const p = await target.page();
  return p.evaluate(
    (key) =>
      new Promise((resolve) => {
        const req = indexedDB.open('folioscope-captures', 1);
        req.onsuccess = () => {
          const get = req.result.transaction('captures').objectStore('captures').get(key);
          get.onsuccess = () => resolve(get.result);
        };
      }),
    id,
  );
}

async function waitForFile(dir, ext) {
  for (let i = 0; i < 120; i++) {
    if (fs.existsSync(dir)) {
      const f = fs.readdirSync(dir).find((n) => n.endsWith(ext));
      if (f) return path.join(dir, f);
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error('no download');
}
