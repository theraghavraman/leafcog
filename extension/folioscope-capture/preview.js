// Folioscope Capture preview: shows the capture, its real pixel dimensions, and saves it locally
// in the chosen format. The captured pixels are the master for every conversion.
import { encodeImagePdf, encodePngStreaming, encodeTiff, withPhys, IMAGE_BASED_MARK } from './lib/encoders.js';
import { LIMITS, PAPER_RATIO, SCALING_LABEL, fileStem, fitsCanvas, formatProblem, outputSize, paginate, scalingOf, tiles } from './lib/layout.js';
import { deleteCapture, getBlob, getCapture } from './lib/store.js';

const $ = (id) => document.getElementById(id);
let record = null;
let master = null; // { width, height, tiles: [{y, height, canvas}], cssWidth, opaque }
let full = null; // the full capture's master, kept while the visible area is shown instead
let abort = null;

function status(text, error = false) {
  $('status').textContent = text;
  $('status').className = error ? 'error' : '';
}

/** Assemble the master from the stored sections: whole pixels copied, never resampled. */
async function buildMaster(rec, sections, width, height) {
  const bitmaps = new Map();
  for (const s of sections) if (!bitmaps.has(s.key)) bitmaps.set(s.key, await createImageBitmap(await getBlob(s.key)));
  const out = [];
  for (const t of tiles(height)) {
    const c = document.createElement('canvas');
    c.width = width;
    c.height = t.height;
    const g = c.getContext('2d', { willReadFrequently: true });
    g.imageSmoothingEnabled = false;
    for (const s of sections) {
      const top = Math.max(t.y, s.dy);
      const bottom = Math.min(t.y + t.height, s.dy + s.h);
      if (bottom <= top) continue;
      g.drawImage(bitmaps.get(s.key), s.sx, s.sy + (top - s.dy), s.w, bottom - top, s.dx, top - t.y, s.w, bottom - top);
    }
    out.push({ y: t.y, height: t.height, canvas: c });
  }
  for (const b of bitmaps.values()) b.close();
  let opaque = true;
  for (const t of out) {
    const d = t.canvas.getContext('2d').getImageData(0, 0, width, t.height).data;
    for (let i = 3; i < d.length; i += 4) if (d[i] !== 255) { opaque = false; break; }
    if (!opaque) break;
  }
  return { width, height, tiles: out, cssWidth: rec.cssWidth || width / (rec.scale || 1), opaque };
}

/** Straight RGBA rows y0..y1 of a tiled image. */
function rowsOf(img) {
  return async (y0, y1) => {
    const out = new Uint8ClampedArray((y1 - y0) * img.width * 4);
    for (const t of img.tiles) {
      const top = Math.max(y0, t.y);
      const bottom = Math.min(y1, t.y + t.height);
      if (bottom <= top) continue;
      const d = t.canvas.getContext('2d').getImageData(0, top - t.y, img.width, bottom - top).data;
      out.set(d, (top - y0) * img.width * 4);
    }
    return out;
  };
}

/** The master resampled to `size` (only when it differs), tile by tile. */
function resized(img, size) {
  if (size.width === img.width && size.height === img.height) return img;
  const ky = size.height / img.height;
  const out = [];
  for (const t of tiles(size.height)) {
    const c = document.createElement('canvas');
    c.width = size.width;
    c.height = t.height;
    const g = c.getContext('2d', { willReadFrequently: true });
    g.imageSmoothingEnabled = true;
    g.imageSmoothingQuality = 'high';
    for (const m of img.tiles) {
      const dy = m.y * ky - t.y;
      const dh = m.height * ky;
      if (dy + dh <= 0 || dy >= t.height) continue;
      g.drawImage(m.canvas, 0, 0, img.width, m.height, 0, dy, size.width, dh);
    }
    out.push({ y: t.y, height: t.height, canvas: c });
  }
  return { width: size.width, height: size.height, tiles: out, cssWidth: img.cssWidth, opaque: img.opaque };
}

function oneCanvas(img) {
  if (img.tiles.length === 1) return img.tiles[0].canvas;
  const c = document.createElement('canvas');
  c.width = img.width;
  c.height = img.height;
  const g = c.getContext('2d');
  for (const t of img.tiles) g.drawImage(t.canvas, 0, t.y);
  return c;
}

const toBlob = (canvas, type, q) => new Promise((r) => canvas.toBlob(r, type, q));

function settings() {
  const format = $('format').value;
  const sizeMode = $('size').value;
  const size = sizeMode === 'custom' ? outputSize(master, { width: Number($('width').value) || master.width }) : outputSize(master, { factor: Number(sizeMode) });
  return { format, size, quality: Number($('quality').value) / 100, layout: $('layout').value };
}

function refresh() {
  if (!master) return;
  const s = settings();
  $('quality-row').hidden = !(s.format === 'jpeg' || s.format === 'webp');
  $('quality-value').textContent = $('quality').value;
  $('layout-row').hidden = s.format !== 'pdf';
  $('width-row').hidden = $('size').value !== 'custom';
  const scaling = scalingOf(master, s.size);
  const dpi = (96 * s.size.width) / master.cssWidth;
  $('out-dims').textContent = `${s.size.width} × ${s.size.height} px (${(s.size.width * s.size.height / 1e6).toFixed(1)} MP, ${dpi.toFixed(0)} dpi at CSS size)`;
  $('scaling').textContent = SCALING_LABEL[scaling];
  $('scaling').className = scaling === 'upscaled' ? 'warn' : '';
  const kind = s.format === 'pdf' ? IMAGE_BASED_MARK + (s.layout === 'long' ? ' · one long page' : ` · paginated (${s.layout.toUpperCase()})`) : { png: 'PNG · lossless', jpeg: 'JPEG · lossy', webp: 'WebP · lossy', tiff: 'TIFF · lossless (PackBits)' }[s.format];
  $('kind').textContent = kind;
  const problem = formatProblem(s.format, s.size);
  $('save').disabled = $('handoff').disabled = !!problem;
  status(problem || '', !!problem);
}

async function encode(img, s, signal) {
  const dpi = (96 * img.width) / img.cssWidth;
  const rows = rowsOf(img);
  const progress = (y) => status(`Encoding… ${Math.round((100 * y) / img.height)}%`);
  if (s.format === 'png') {
    if (fitsCanvas(img.width, img.height)) {
      const blob = await toBlob(oneCanvas(img), 'image/png');
      return new Blob([withPhys(new Uint8Array(await blob.arrayBuffer()), dpi)], { type: 'image/png' });
    }
    return new Blob([await encodePngStreaming({ width: img.width, height: img.height, rows, opaque: img.opaque, dpi, onProgress: progress, signal })], { type: 'image/png' });
  }
  if (s.format === 'jpeg' || s.format === 'webp') return toBlob(oneCanvas(img), `image/${s.format}`, s.quality);
  if (s.format === 'tiff') return new Blob([await encodeTiff({ width: img.width, height: img.height, rows, opaque: img.opaque, dpi, signal })], { type: 'image/tiff' });
  const bands = s.layout === 'long' ? [{ y: 0, height: img.height }] : paginate(img.width, img.height, PAPER_RATIO[s.layout]);
  const pages = bands.map((b) => ({ width: img.width, height: b.height, rows: (y0, y1) => rows(b.y + y0, b.y + y1) }));
  return new Blob([await encodeImagePdf({ pages, dpi, title: record.title || 'Capture', signal, onProgress: (d, n) => status(`Writing page ${d} of ${n}…`) })], { type: 'application/pdf' });
}

async function save(handoff) {
  const s = handoff ? { format: 'png', size: { width: master.width, height: master.height } } : settings();
  abort = new AbortController();
  $('cancel-encode').hidden = false;
  try {
    const img = resized(master, s.size);
    const blob = await encode(img, s, abort.signal);
    const ext = { png: 'png', jpeg: 'jpg', webp: 'webp', tiff: 'tif', pdf: 'pdf' }[s.format];
    const stem = fileStem(record.title, new Date(record.createdAt)) + (record.partial ? ' (partial)' : '');
    const url = URL.createObjectURL(blob);
    if (handoff) {
      // The workbench's Pages ▸ Import capture as page opens this folder.
      await chrome.downloads.download({ url, filename: `Folioscope Captures/${stem}.png`, saveAs: false, conflictAction: 'uniquify' });
      const meta = { source: record.url, title: record.title, kind: record.kind, capturedAt: new Date(record.createdAt).toISOString(), width: master.width, height: master.height, scale: record.scale, partial: record.partial, imageBased: true };
      const murl = URL.createObjectURL(new Blob([JSON.stringify(meta, null, 1)], { type: 'application/json' }));
      await chrome.downloads.download({ url: murl, filename: `Folioscope Captures/${stem}.json`, saveAs: false, conflictAction: 'uniquify' });
      status(`Handed over to Folioscope: Downloads/Folioscope Captures/${stem}.png (lossless). In the workbench, choose Pages ▸ Import capture as page.`);
    } else {
      await chrome.downloads.download({ url, filename: `Folioscope/${stem}.${ext}`, saveAs: true, conflictAction: 'uniquify' });
      status(`Saved ${img.width} × ${img.height} px ${s.format.toUpperCase()}${s.format === 'pdf' ? ' (image-based)' : ''}.`);
    }
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  } catch (e) {
    status(e.name === 'AbortError' ? 'Cancelled; nothing was saved.' : `Couldn't save: ${e.message}`, true);
  } finally {
    $('cancel-encode').hidden = true;
    abort = null;
  }
}

function show(img) {
  const host = $('canvas-host');
  host.replaceChildren(...img.tiles.map((t) => t.canvas));
  for (const t of img.tiles) t.canvas.style.width = '100%';
  $('src-dims').textContent = `${img.width} × ${img.height} px`;
  refresh();
}

async function init() {
  const id = location.hash.slice(1);
  record = await getCapture(id);
  if (!record) {
    status('This capture is no longer available.', true);
    return;
  }
  document.title = `Capture · ${record.title || record.url}`;
  $('page-title').textContent = record.title || record.url;
  $('source').textContent = record.url;
  const kindName = { visible: 'Visible area', region: 'Selected region', full: 'Full page' }[record.kind];
  $('capture-kind').textContent = `${kindName} · captured at ${record.scale.toFixed(2)}× pixel density (device pixel ratio ${record.dpr})`;
  master = await buildMaster(record, record.sections, record.width, record.height);
  if (record.partial) {
    $('partial').hidden = false;
    $('partial-text').textContent = `Partial capture: ${record.partial}`;
    $('use-visible').hidden = record.onlyVisible || !record.visibleKey;
  }
  show(master);
}

$('use-visible').addEventListener('click', async () => {
  const v = record.visibleSize;
  if (!full) {
    full = master;
    master = await buildMaster({ ...record, cssWidth: v.width / record.scale }, [{ key: record.visibleKey, sx: 0, sy: 0, w: v.width, h: v.height, dx: 0, dy: 0 }], v.width, v.height);
    $('use-visible').textContent = 'Back to the partial full-page capture';
    $('partial-text').textContent = 'Showing the visible area captured before scrolling.';
  } else {
    [master, full] = [full, null];
    $('use-visible').textContent = 'Save the visible area instead';
    $('partial-text').textContent = `Partial capture: ${record.partial}`;
  }
  show(master);
});
for (const id of ['format', 'size', 'quality', 'layout', 'width']) $(id).addEventListener('input', refresh);
$('save').addEventListener('click', () => save(false));
$('handoff').addEventListener('click', () => save(true));
$('cancel-encode').addEventListener('click', () => abort?.abort());
$('discard').addEventListener('click', async () => {
  if (record) await deleteCapture(record);
  window.close();
});
void LIMITS;
init().catch((e) => status(`Couldn't open the capture: ${e.message}`, true));
