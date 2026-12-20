// Folioscope Capture: the part that runs inside the captured tab (injected on demand, only after
// the user clicks the toolbar button, through activeTab). It measures the page, scrolls it,
// loads lazy images, hides fixed and sticky elements for the sections after the first, draws the
// region picker, and puts every change back afterwards. It never sends page content anywhere.
(() => {
  if (window.__folioscopeAgent) return;

  const saved = { styles: [], attrs: [], scroll: null, rootBehavior: null, keyHandler: null, active: false };
  const raf = () => new Promise((r) => requestAnimationFrame(() => r()));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  function scroller() {
    return document.scrollingElement || document.documentElement;
  }

  function measure() {
    const se = scroller();
    const de = document.documentElement;
    const body = document.body;
    const scrollHeight = Math.max(se.scrollHeight, de.scrollHeight, body ? body.scrollHeight : 0);
    const scrollWidth = Math.max(se.scrollWidth, de.scrollWidth, body ? body.scrollWidth : 0);
    return {
      url: location.href,
      title: document.title,
      dpr: window.devicePixelRatio || 1,
      innerWidth: window.innerWidth,
      innerHeight: window.innerHeight,
      clientWidth: de.clientWidth,
      clientHeight: de.clientHeight,
      scrollX: window.scrollX,
      scrollY: window.scrollY,
      scrollWidth,
      scrollHeight,
      canScroll: scrollHeight > de.clientHeight + 1,
    };
  }

  /** Remember an element's inline style property so restore() can put it back exactly. */
  function setStyle(el, prop, value) {
    saved.styles.push({ el, prop, value: el.style.getPropertyValue(prop), priority: el.style.getPropertyPriority(prop) });
    el.style.setProperty(prop, value, 'important');
  }

  function setAttr(el, name, value) {
    saved.attrs.push({ el, name, had: el.hasAttribute(name), value: el.getAttribute(name) });
    el.setAttribute(name, value);
  }

  async function waitForImages(inViewportOnly, timeoutMs) {
    const vh = window.innerHeight;
    const pending = [...document.images].filter((img) => {
      if (img.complete) return false;
      if (!inViewportOnly) return true;
      const r = img.getBoundingClientRect();
      return r.bottom > -vh && r.top < vh * 2;
    });
    if (!pending.length) return 0;
    await Promise.race([
      Promise.all(pending.map((img) => (img.decode ? img.decode().catch(() => {}) : new Promise((r) => img.addEventListener('load', r, { once: true }))))),
      sleep(timeoutMs),
    ]);
    return pending.filter((i) => !i.complete).length;
  }

  /** Get ready for a full-page capture: smooth scrolling off, lazy images loaded. */
  async function prepare({ lazyPass = true, stepDelayMs = 120, maxPassMs = 8000 } = {}) {
    saved.active = true;
    saved.scroll = { x: window.scrollX, y: window.scrollY };
    const root = document.documentElement;
    saved.rootBehavior = { value: root.style.getPropertyValue('scroll-behavior'), priority: root.style.getPropertyPriority('scroll-behavior') };
    root.style.setProperty('scroll-behavior', 'auto', 'important');
    for (const el of document.querySelectorAll('img[loading="lazy"], iframe[loading="lazy"]')) setAttr(el, 'loading', 'eager');
    let unloaded = 0;
    if (lazyPass) {
      // Scroll through once so loaders that watch the viewport (IntersectionObserver) fetch.
      const start = performance.now();
      const vh = window.innerHeight;
      for (let y = 0; y < measure().scrollHeight && performance.now() - start < maxPassMs; y += vh) {
        window.scrollTo(saved.scroll.x, y);
        await raf();
        await sleep(stepDelayMs);
      }
      window.scrollTo(saved.scroll.x, 0);
      await raf();
      unloaded = await waitForImages(false, 3000);
    }
    return { ...measure(), unloadedImages: unloaded };
  }

  async function scrollToY(y) {
    window.scrollTo(saved.scroll ? saved.scroll.x : window.scrollX, y);
    await raf();
    await raf();
    await waitForImages(true, 1500);
    await sleep(60);
    return { scrollY: window.scrollY, scrollHeight: measure().scrollHeight };
  }

  /** Hide fixed elements and pin sticky ones in place, for every section after the first. */
  function hideFixed() {
    let n = 0;
    for (const el of document.querySelectorAll('body *')) {
      const cs = getComputedStyle(el);
      if (cs.position === 'fixed' || cs.position === 'sticky') {
        const r = el.getBoundingClientRect();
        if (r.width === 0 || r.height === 0 || cs.visibility === 'hidden' || cs.display === 'none') continue;
        if (cs.position === 'fixed') setStyle(el, 'visibility', 'hidden');
        else setStyle(el, 'position', 'relative');
        n++;
      }
    }
    return n;
  }

  /** Put back every style, attribute and the scroll position this script changed. Idempotent. */
  function restore() {
    for (const s of saved.styles.reverse()) {
      if (s.value) s.el.style.setProperty(s.prop, s.value, s.priority);
      else s.el.style.removeProperty(s.prop);
    }
    saved.styles = [];
    for (const a of saved.attrs.reverse()) {
      if (a.had) a.el.setAttribute(a.name, a.value);
      else a.el.removeAttribute(a.name);
    }
    saved.attrs = [];
    const root = document.documentElement;
    if (saved.rootBehavior) {
      if (saved.rootBehavior.value) root.style.setProperty('scroll-behavior', saved.rootBehavior.value, saved.rootBehavior.priority);
      else root.style.removeProperty('scroll-behavior');
      saved.rootBehavior = null;
    }
    if (saved.scroll) window.scrollTo(saved.scroll.x, saved.scroll.y);
    const at = { x: window.scrollX, y: window.scrollY };
    saved.scroll = null;
    stopEscWatch();
    saved.active = false;
    return { restored: true, scrollX: at.x, scrollY: at.y };
  }

  function watchEsc() {
    stopEscWatch();
    saved.keyHandler = (e) => {
      if (e.key === 'Escape') chrome.runtime.sendMessage({ type: 'cancel', from: 'page' });
    };
    window.addEventListener('keydown', saved.keyHandler, true);
  }

  function stopEscWatch() {
    if (saved.keyHandler) window.removeEventListener('keydown', saved.keyHandler, true);
    saved.keyHandler = null;
  }

  /** Let the user drag a rectangle on the visible page; resolves to it in CSS pixels, or null. */
  function selectRegion() {
    return new Promise((resolve) => {
      const host = document.createElement('div');
      host.setAttribute('data-folioscope', 'region-picker');
      const shadow = host.attachShadow({ mode: 'closed' });
      shadow.innerHTML = `<style>
        .veil{position:fixed;inset:0;z-index:2147483647;cursor:crosshair;background:rgba(15,94,110,.18)}
        .box{position:fixed;border:2px solid #F2A93B;background:rgba(242,169,59,.12);pointer-events:none;display:none}
        .tip{position:fixed;top:12px;left:50%;transform:translateX(-50%);font:13px system-ui,sans-serif;background:#0F5E6E;color:#fff;padding:6px 12px;border-radius:6px;pointer-events:none}
      </style><div class="veil"></div><div class="box"></div><div class="tip">Drag to choose the region · Esc cancels</div>`;
      const veil = shadow.querySelector('.veil');
      const box = shadow.querySelector('.box');
      let start = null;
      const done = (rect) => {
        window.removeEventListener('keydown', onKey, true);
        host.remove();
        resolve(rect);
      };
      const onKey = (e) => {
        if (e.key === 'Escape') {
          e.preventDefault();
          done(null);
        }
      };
      window.addEventListener('keydown', onKey, true);
      veil.addEventListener('pointerdown', (e) => {
        start = { x: e.clientX, y: e.clientY };
        veil.setPointerCapture(e.pointerId);
      });
      veil.addEventListener('pointermove', (e) => {
        if (!start) return;
        const x = Math.min(start.x, e.clientX), y = Math.min(start.y, e.clientY);
        Object.assign(box.style, { display: 'block', left: x + 'px', top: y + 'px', width: Math.abs(e.clientX - start.x) + 'px', height: Math.abs(e.clientY - start.y) + 'px' });
      });
      veil.addEventListener('pointerup', (e) => {
        if (!start) return;
        const r = { x: Math.min(start.x, e.clientX), y: Math.min(start.y, e.clientY), width: Math.abs(e.clientX - start.x), height: Math.abs(e.clientY - start.y) };
        done(r.width >= 4 && r.height >= 4 ? r : null);
      });
      document.documentElement.appendChild(host);
    });
  }

  window.__folioscopeAgent = { measure, prepare, scrollToY, hideFixed, restore, watchEsc, selectRegion, waitForFrames: async () => { await raf(); await raf(); return true; } };
})();
