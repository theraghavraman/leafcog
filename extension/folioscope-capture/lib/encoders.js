// Folioscope Capture: file encoders that run locally, in the extension pages and in Node tests.
//
// Everything here works on straight-alpha RGBA rows (what canvas getImageData returns) and writes
// lossless output: PNG (zlib through CompressionStream), TIFF (PackBits) and image-based PDF
// (Flate-compressed RGB). Nothing is sent anywhere.

const CRC_TABLE = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();

export function crc32(bytes, crc = 0xffffffff) {
  for (let i = 0; i < bytes.length; i++) crc = CRC_TABLE[(crc ^ bytes[i]) & 0xff] ^ (crc >>> 8);
  return crc;
}

const ascii = (s) => new TextEncoder().encode(s);

function concat(parts) {
  const n = parts.reduce((a, p) => a + p.length, 0);
  const out = new Uint8Array(n);
  let o = 0;
  for (const p of parts) {
    out.set(p, o);
    o += p.length;
  }
  return out;
}

function u32be(v) {
  return new Uint8Array([(v >>> 24) & 255, (v >>> 16) & 255, (v >>> 8) & 255, v & 255]);
}

export function pngChunk(type, data) {
  const t = ascii(type);
  const crc = (crc32(data, crc32(t)) ^ 0xffffffff) >>> 0;
  return concat([u32be(data.length), t, data, u32be(crc)]);
}

/** Pixels per metre for `dpi`, as PNG's pHYs counts them. */
export function dpiToPpm(dpi) {
  return Math.round(dpi / 0.0254);
}

/** A pHYs chunk saying the image is `dpi` pixels per inch. */
export function physChunk(dpi) {
  const ppm = dpiToPpm(dpi);
  return pngChunk('pHYs', concat([u32be(ppm), u32be(ppm), new Uint8Array([1])]));
}

/** Insert (or replace) a pHYs chunk right after IHDR of a PNG file. */
export function withPhys(png, dpi) {
  const sig = png.subarray(0, 8);
  const out = [sig];
  let pos = 8;
  let inserted = false;
  while (pos + 8 <= png.length) {
    const len = ((png[pos] << 24) | (png[pos + 1] << 16) | (png[pos + 2] << 8) | png[pos + 3]) >>> 0;
    const type = String.fromCharCode(...png.subarray(pos + 4, pos + 8));
    const end = pos + 12 + len;
    if (type !== 'pHYs') out.push(png.subarray(pos, end));
    if (type === 'IHDR' && !inserted) {
      out.push(physChunk(dpi));
      inserted = true;
    }
    pos = end;
  }
  return concat(out);
}

/** Read a PNG's IHDR: {width, height, bitDepth, colorType}. */
export function pngInfo(png) {
  const v = new DataView(png.buffer, png.byteOffset, png.byteLength);
  return { width: v.getUint32(16), height: v.getUint32(20), bitDepth: png[24], colorType: png[25] };
}

async function streamToBytes(stream) {
  const chunks = [];
  const reader = stream.getReader();
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    chunks.push(value);
  }
  return concat(chunks);
}

/** zlib-compress (RFC 1950, what PNG IDAT and PDF FlateDecode both expect) a sequence of byte blocks. */
export async function zlib(blocks) {
  const cs = new CompressionStream('deflate');
  const writer = cs.writable.getWriter();
  const done = streamToBytes(cs.readable);
  for await (const b of blocks) await writer.write(b);
  await writer.close();
  return done;
}

/**
 * A PNG of `width` × `height` pixels whose rows come from `rows(y0, y1)` (an async function
 * returning straight RGBA bytes for rows y0..y1), written band by band so it can exceed any
 * canvas size limit. RGB when `opaque`, RGBA otherwise. `onProgress(doneRows)` is optional.
 */
export async function encodePngStreaming({ width, height, rows, opaque, dpi, band = 512, onProgress, signal }) {
  const channels = opaque ? 3 : 4;
  async function* scanlines() {
    for (let y = 0; y < height; y += band) {
      if (signal?.aborted) throw new DOMException('cancelled', 'AbortError');
      const y1 = Math.min(height, y + band);
      const rgba = await rows(y, y1);
      const stride = width * channels + 1;
      const out = new Uint8Array((y1 - y) * stride);
      for (let r = 0; r < y1 - y; r++) {
        out[r * stride] = 0; // filter: none (fast, lossless)
        const src = r * width * 4;
        let o = r * stride + 1;
        if (opaque) {
          for (let x = 0; x < width; x++) {
            out[o++] = rgba[src + x * 4];
            out[o++] = rgba[src + x * 4 + 1];
            out[o++] = rgba[src + x * 4 + 2];
          }
        } else {
          out.set(rgba.subarray(src, src + width * 4), o);
        }
      }
      onProgress?.(y1);
      yield out;
    }
  }
  const idat = await zlib(scanlines());
  const ihdr = concat([u32be(width), u32be(height), new Uint8Array([8, opaque ? 2 : 6, 0, 0, 0])]);
  const parts = [new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]), pngChunk('IHDR', ihdr)];
  if (dpi) parts.push(physChunk(dpi));
  // IDAT in 1 MiB chunks, as most writers do.
  for (let o = 0; o < idat.length; o += 1 << 20) parts.push(pngChunk('IDAT', idat.subarray(o, Math.min(idat.length, o + (1 << 20)))));
  parts.push(pngChunk('IEND', new Uint8Array(0)));
  return concat(parts);
}

/** PackBits (TIFF compression 32773), lossless. */
export function packBits(src) {
  const out = [];
  let i = 0;
  const n = src.length;
  while (i < n) {
    // A run of 3 or more equal bytes.
    let run = 1;
    while (i + run < n && run < 128 && src[i + run] === src[i]) run++;
    if (run >= 3) {
      out.push(257 - run, src[i]);
      i += run;
      continue;
    }
    // A literal stretch up to the next run of 3.
    let lit = 0;
    while (i + lit < n && lit < 128) {
      if (i + lit + 2 < n && src[i + lit] === src[i + lit + 1] && src[i + lit] === src[i + lit + 2]) break;
      lit++;
    }
    out.push(lit - 1);
    for (let k = 0; k < lit; k++) out.push(src[i + k]);
    i += lit;
  }
  return Uint8Array.from(out);
}

/** Undo PackBits (for tests). */
export function unpackBits(src, expected) {
  const out = new Uint8Array(expected);
  let i = 0;
  let o = 0;
  while (i < src.length && o < expected) {
    const h = src[i++];
    if (h < 128) {
      out.set(src.subarray(i, i + h + 1), o);
      o += h + 1;
      i += h + 1;
    } else if (h > 128) {
      out.fill(src[i++], o, o + 257 - h);
      o += 257 - h;
    }
  }
  return out;
}

/**
 * A baseline TIFF (little endian, one strip per `band` rows, PackBits), RGB when `opaque`, RGBA
 * with unassociated alpha otherwise, saying it is `dpi` pixels per inch. Lossless.
 */
export async function encodeTiff({ width, height, rows, opaque, dpi = 96, band = 64, signal }) {
  const spp = opaque ? 3 : 4;
  const strips = [];
  for (let y = 0; y < height; y += band) {
    if (signal?.aborted) throw new DOMException('cancelled', 'AbortError');
    const y1 = Math.min(height, y + band);
    const rgba = await rows(y, y1);
    const raw = new Uint8Array((y1 - y) * width * spp);
    // PackBits works row by row in TIFF (a run must not cross a row).
    const packed = [];
    for (let r = 0; r < y1 - y; r++) {
      const row = new Uint8Array(width * spp);
      for (let x = 0; x < width; x++) {
        const s = (r * width + x) * 4;
        row[x * spp] = rgba[s];
        row[x * spp + 1] = rgba[s + 1];
        row[x * spp + 2] = rgba[s + 2];
        if (spp === 4) row[x * spp + 3] = rgba[s + 3];
      }
      raw.set(row, r * width * spp);
      packed.push(packBits(row));
    }
    strips.push(concat(packed));
  }
  const rowsPerStrip = band;
  const entries = [];
  // tag, type (3 SHORT, 4 LONG, 5 RATIONAL), count, value (number or {offset placeholder})
  const ifdCount = 14 + (spp === 4 ? 1 : 0);
  const headerLen = 8;
  const ifdLen = 2 + ifdCount * 12 + 4;
  let extra = headerLen + ifdLen;
  const extraBlocks = [];
  function block(bytes) {
    const off = extra;
    extraBlocks.push(bytes);
    extra += bytes.length + (bytes.length & 1);
    if (bytes.length & 1) extraBlocks.push(new Uint8Array(1));
    return off;
  }
  const le16 = (v) => new Uint8Array([v & 255, (v >> 8) & 255]);
  const le32 = (v) => new Uint8Array([v & 255, (v >>> 8) & 255, (v >>> 16) & 255, (v >>> 24) & 255]);
  const bitsOff = block(concat(Array.from({ length: spp }, () => le16(8))));
  const res = Math.round(dpi * 100);
  const xresOff = block(concat([le32(res), le32(100)]));
  const yresOff = block(concat([le32(res), le32(100)]));
  const stripOffsetsPos = block(new Uint8Array(strips.length * 4));
  const stripCounts = block(concat(strips.map((s) => le32(s.length))));
  const stripData = [];
  const offsets = [];
  for (const s of strips) {
    offsets.push(block(s));
  }
  entries.push([256, 4, 1, width]);
  entries.push([257, 4, 1, height]);
  entries.push([258, 3, spp, bitsOff]);
  entries.push([259, 3, 1, 32773]);
  entries.push([262, 3, 1, 2]);
  entries.push([273, 4, strips.length, strips.length === 1 ? offsets[0] : stripOffsetsPos]);
  entries.push([277, 3, 1, spp]);
  entries.push([278, 4, 1, rowsPerStrip]);
  entries.push([279, 4, strips.length, strips.length === 1 ? strips[0].length : stripCounts]);
  entries.push([282, 5, 1, xresOff]);
  entries.push([283, 5, 1, yresOff]);
  entries.push([284, 3, 1, 1]);
  entries.push([296, 3, 1, 2]);
  if (spp === 4) entries.push([338, 3, 1, 2]); // ExtraSamples: unassociated alpha
  entries.push([305, 2, 0, 0]); // placeholder replaced below (Software)
  entries.sort((a, b) => a[0] - b[0]);
  const software = ascii('Folioscope Capture\0');
  const swOff = block(software);
  const ifd = [le16(entries.length)];
  for (const [tag, type, count, value] of entries) {
    if (tag === 305) {
      ifd.push(le16(305), le16(2), le32(software.length), le32(swOff));
      continue;
    }
    ifd.push(le16(tag), le16(type));
    ifd.push(le32(count));
    if (type === 3 && count === 1) ifd.push(le16(value), le16(0));
    else ifd.push(le32(value));
  }
  ifd.push(le32(0));
  const ifdBytes = concat(ifd);
  // Fill the strip offsets table.
  const all = concat([ascii('II'), le16(42), le32(8), ifdBytes, ...extraBlocks]);
  if (strips.length > 1) {
    const view = new DataView(all.buffer);
    offsets.forEach((o, k) => view.setUint32(stripOffsetsPos + k * 4, o, true));
  }
  void stripData;
  return all;
}

function pdfNum(v) {
  return Number.isInteger(v) ? String(v) : v.toFixed(3).replace(/0+$/, '').replace(/\.$/, '');
}

/** The largest page side PDF allows without /UserUnit (points). */
export const PDF_MAX_SIDE = 14400;

export const IMAGE_BASED_MARK = 'Image-based PDF: captured pixels, no selectable text';

/**
 * An image-based PDF. `pages` is a list of {width, height, rows} (pixels; rows as for PNG), each
 * placed on its own page sized from `dpi` (shrunk to PDF's largest page if needed; pixels are
 * never resampled). Image data is RGB, Flate-compressed (lossless). Marked image-based in Info.
 */
export async function encodeImagePdf({ pages, dpi, title = 'Capture', signal, onProgress }) {
  const enc = new TextEncoder();
  const objects = []; // index = object number - 1
  const add = (bytes) => {
    objects.push(bytes);
    return objects.length;
  };
  const catalogNum = add(null);
  const pagesNum = add(null);
  const kids = [];
  let done = 0;
  for (const p of pages) {
    if (signal?.aborted) throw new DOMException('cancelled', 'AbortError');
    async function* rgbRows() {
      for (let y = 0; y < p.height; y += 256) {
        const y1 = Math.min(p.height, y + 256);
        const rgba = await p.rows(y, y1);
        const out = new Uint8Array((y1 - y) * p.width * 3);
        for (let i = 0, o = 0; i < rgba.length; i += 4) {
          // Transparent pixels go onto white paper, as a printed page would show them.
          const a = rgba[i + 3] / 255;
          out[o++] = Math.round(rgba[i] * a + 255 * (1 - a));
          out[o++] = Math.round(rgba[i + 1] * a + 255 * (1 - a));
          out[o++] = Math.round(rgba[i + 2] * a + 255 * (1 - a));
        }
        yield out;
      }
    }
    const data = await zlib(rgbRows());
    const img = add(
      concat([
        enc.encode(`<< /Type /XObject /Subtype /Image /Width ${p.width} /Height ${p.height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length ${data.length} >>\nstream\n`),
        data,
        enc.encode('\nendstream'),
      ]),
    );
    let w = (p.width * 72) / dpi;
    let h = (p.height * 72) / dpi;
    const k = Math.min(1, PDF_MAX_SIDE / Math.max(w, h));
    w *= k;
    h *= k;
    const content = enc.encode(`q ${pdfNum(w)} 0 0 ${pdfNum(h)} 0 0 cm /Im0 Do Q\n`);
    const cnum = add(concat([enc.encode(`<< /Length ${content.length} >>\nstream\n`), content, enc.encode('\nendstream')]));
    const pnum = add(
      enc.encode(`<< /Type /Page /Parent ${pagesNum} 0 R /MediaBox [0 0 ${pdfNum(w)} ${pdfNum(h)}] /Resources << /XObject << /Im0 ${img} 0 R >> >> /Contents ${cnum} 0 R >>`),
    );
    kids.push(pnum);
    onProgress?.(++done, pages.length);
  }
  const pdfString = (s) => '(' + s.replace(/[\\()]/g, (c) => '\\' + c).replace(/[^\x20-\x7e]/g, '?') + ')';
  const info = add(
    enc.encode(`<< /Title ${pdfString(title)} /Subject ${pdfString(IMAGE_BASED_MARK)} /Keywords (image-based; capture; Folioscope) /Producer (Folioscope Capture) /Creator (Folioscope Capture) >>`),
  );
  objects[catalogNum - 1] = enc.encode(`<< /Type /Catalog /Pages ${pagesNum} 0 R >>`);
  objects[pagesNum - 1] = enc.encode(`<< /Type /Pages /Count ${kids.length} /Kids [${kids.map((k) => `${k} 0 R`).join(' ')}] >>`);
  const parts = [enc.encode('%PDF-1.7\n%\xe2\xe3\xcf\xd3\n')];
  const offsets = [];
  let pos = parts[0].length;
  objects.forEach((body, i) => {
    const head = enc.encode(`${i + 1} 0 obj\n`);
    const tail = enc.encode('\nendobj\n');
    offsets.push(pos);
    parts.push(head, body, tail);
    pos += head.length + body.length + tail.length;
  });
  const xref = [`xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`, ...offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`)].join('');
  parts.push(enc.encode(xref));
  parts.push(enc.encode(`trailer\n<< /Size ${objects.length + 1} /Root ${catalogNum} 0 R /Info ${info} 0 R >>\nstartxref\n${pos}\n%%EOF\n`));
  return concat(parts);
}
