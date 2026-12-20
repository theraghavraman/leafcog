// Folioscope Capture: the arithmetic of a full-page capture, kept free of browser APIs so it can be
// tested in Node. Device pixels throughout unless a name says CSS.

/** Safe limits for one capture. */
export const LIMITS = {
  // About 800 MB of RGBA while it is assembled; beyond this a capture stops and is labelled partial.
  maxPixels: 200_000_000,
  maxSections: 400,
  // Chrome's canvas limits (a single canvas cannot be larger).
  canvasMaxSide: 32_767,
  canvasMaxArea: 268_435_456,
  webpMaxSide: 16_383,
  jpegMaxSide: 32_767,
  // Tiles the preview assembles the master into.
  tileHeight: 4096,
  // chrome.tabs.captureVisibleTab is limited to 2 calls per second.
  minCaptureIntervalMs: 550,
};

/**
 * Where to scroll for each section of a full-page capture: CSS scroll positions 0, vh, 2vh, ...
 * up to the last position that shows the bottom of the page.
 */
export function sectionStops(scrollHeightCss, viewportHeightCss) {
  const vh = Math.max(1, Math.floor(viewportHeightCss));
  const maxY = Math.max(0, Math.ceil(scrollHeightCss) - vh);
  const stops = [];
  for (let y = 0; y < maxY; y += vh) stops.push(y);
  stops.push(maxY);
  return [...new Set(stops)];
}

/**
 * How many device pixels a full capture would have, and whether it must be cut short to stay
 * under the limits: returns {width, height, cssHeightAllowed, partialReason}.
 */
export function fullPagePlan({ cssWidth, cssHeight, viewportHeightCss, scale, limits = LIMITS }) {
  const width = Math.round(cssWidth * scale);
  let height = Math.round(cssHeight * scale);
  let cssAllowed = cssHeight;
  let partialReason = null;
  const byPixels = Math.floor(limits.maxPixels / Math.max(1, width));
  const bySections = Math.floor(limits.maxSections * viewportHeightCss * scale);
  const maxH = Math.min(byPixels, bySections);
  if (height > maxH) {
    height = maxH;
    cssAllowed = Math.floor(maxH / scale);
    partialReason = `The page is ${Math.round(cssHeight * scale)} pixels tall, more than the safe limit; the top ${height} pixels were captured.`;
  }
  return { width, height, cssHeightAllowed: cssAllowed, partialReason };
}

/**
 * Where a section captured with the page scrolled to `scrollYCss` goes in the output, given what
 * earlier sections already covered: {srcY, destY, height} in device pixels, or null when it adds
 * nothing. Rows above `coveredTo` are skipped, so a last section that overlaps the one before is
 * not drawn twice, and nothing beyond `outputHeight` is drawn.
 */
export function placeSection({ scrollYCss, scale, captureHeight, coveredTo, outputHeight }) {
  const top = Math.round(scrollYCss * scale);
  const start = Math.max(top, coveredTo);
  const end = Math.min(top + captureHeight, outputHeight);
  if (end <= start) return null;
  return { srcY: start - top, destY: start, height: end - start };
}

/** The tiles a master of `height` rows is kept in: [{y, height}]. */
export function tiles(height, tileHeight = LIMITS.tileHeight) {
  const out = [];
  for (let y = 0; y < height; y += tileHeight) out.push({ y, height: Math.min(tileHeight, height - y) });
  return out;
}

/** Whether one canvas can hold `width` × `height`. */
export function fitsCanvas(width, height, limits = LIMITS) {
  return width <= limits.canvasMaxSide && height <= limits.canvasMaxSide && width * height <= limits.canvasMaxArea;
}

/**
 * How an output relates to the captured master: 'native' (same pixels), 'downscaled' or
 * 'upscaled' (enlarged, so not a native high-resolution capture).
 */
export function scalingOf(source, output) {
  if (source.width === output.width && source.height === output.height) return 'native';
  return output.width * output.height > source.width * source.height ? 'upscaled' : 'downscaled';
}

export const SCALING_LABEL = {
  native: 'Native pixels (exactly as captured)',
  downscaled: 'Downscaled from the captured pixels',
  upscaled: 'Upscaled: enlarged from the captured pixels, not a native high-resolution capture',
};

/** Output size for a scale factor or a target width (aspect kept). */
export function outputSize(source, { factor, width }) {
  if (width) {
    const w = Math.max(1, Math.round(width));
    return { width: w, height: Math.max(1, Math.round((source.height * w) / source.width)) };
  }
  const f = factor ?? 1;
  return { width: Math.max(1, Math.round(source.width * f)), height: Math.max(1, Math.round(source.height * f)) };
}

/** Why an output can't be written in a format, or null when it can. */
export function formatProblem(format, size, limits = LIMITS) {
  const side = Math.max(size.width, size.height);
  if (size.width * size.height > limits.maxPixels) return `The output would be ${size.width} × ${size.height} pixels, over the safe limit of ${limits.maxPixels / 1e6} megapixels.`;
  if (format === 'webp' && side > limits.webpMaxSide) return `WebP can't store more than ${limits.webpMaxSide} pixels on a side (this is ${side}). Choose PNG, TIFF or a paginated PDF.`;
  if (format === 'jpeg' && !fitsCanvas(size.width, size.height, limits))
    return `This browser can't encode a JPEG of ${size.width} × ${size.height} pixels. Choose PNG, TIFF or a paginated PDF.`;
  return null;
}

/** Page bands of a paginated image PDF: [{y, height}], each `width × ratio` tall. */
export function paginate(width, height, ratio) {
  const pageH = Math.max(1, Math.round(width * ratio));
  const out = [];
  for (let y = 0; y < height; y += pageH) out.push({ y, height: Math.min(pageH, height - y) });
  return out;
}

export const PAPER_RATIO = { a4: 297 / 210, letter: 11 / 8.5 };

/** A file name from a page title and time: letters, digits, spaces, dots, dashes. */
export function fileStem(title, date = new Date()) {
  const clean = (title || 'Capture').replace(/[^\p{L}\p{N} ._-]+/gu, ' ').replace(/\s+/g, ' ').trim().slice(0, 80) || 'Capture';
  const p = (n) => String(n).padStart(2, '0');
  return `${clean} ${date.getFullYear()}-${p(date.getMonth() + 1)}-${p(date.getDate())} ${p(date.getHours())}.${p(date.getMinutes())}.${p(date.getSeconds())}`;
}
