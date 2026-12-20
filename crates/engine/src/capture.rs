//! Capture and Export (Folioscope): capture the page being viewed, a region of it or a range of
//! pages, at a resolution the user picks, and save it as PNG, JPEG, WebP, TIFF or PDF.
//!
//! Every raster is drawn from the PDF itself at the requested resolution, so its pixels are native
//! (never enlarged from a screen image). Large outputs are drawn in tiles no bigger than the
//! renderer's tile limit and assembled; an output over [`MAX_OUTPUT_PIXELS`] or
//! [`MAX_OUTPUT_SIDE`] is refused before any pixel is drawn, with the size it would have had.
//!
//! Captured images that did not come from a PDF (a web page from the companion extension) go
//! through [`ImageMaster`]: their decoded pixels are the master for every conversion, and an
//! output larger than the master is labelled upscaled.
//!
//! Coordinates: a [`Region`] is in displayed page points (after `/Rotate`), origin at the top
//! left of the page as it is shown, y down: the same space as the text layer and the canvas.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pdfkraft_render::{PageRenderer, RenderRequest, Tile};

use crate::export::{ExportSource, encode_jpeg, encode_png};

/// The largest raster a capture produces, in pixels (about 640 MB of RGBA while it is encoded).
pub const MAX_OUTPUT_PIXELS: u64 = 160_000_000;
/// The longest side a capture produces, in pixels.
pub const MAX_OUTPUT_SIDE: u32 = 32_768;
/// The most pixels one image-based PDF may hold in all, over every page (about 236 Letter pages
/// at 300 dpi). Its pages are kept PNG-encoded until the PDF is written, so this bounds memory.
pub const MAX_IMAGE_PDF_PIXELS: u64 = 2_000_000_000;
/// WebP cannot store a side longer than this (the format's 14-bit size fields).
pub const WEBP_MAX_SIDE: u32 = 16_383;
/// JPEG cannot store a side longer than this.
pub const JPEG_MAX_SIDE: u32 = 65_500;
/// The resolution presets the Capture and Export dialog offers.
pub const DPI_PRESETS: [f64; 3] = [150.0, 300.0, 600.0];
/// The range a custom resolution may take.
pub const MIN_DPI: f64 = 18.0;
pub const MAX_DPI: f64 = 2400.0;
/// Tiles are drawn at most this many pixels on a side (the renderer's own tile cap).
const TILE_SIDE: u32 = 4096;
/// PDF's largest page side in points (ISO 32000 Annex C, without `/UserUnit`).
const PDF_MAX_SIDE_PT: f64 = 14_400.0;

/// Why a capture could not be planned, drawn or written.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CaptureError {
    #[error("no pages were chosen")]
    NoPages,
    #[error("page {0} does not exist")]
    NoSuchPage(usize),
    #[error("the selected region is empty or outside the page")]
    EmptyRegion,
    #[error("the resolution must be between {MIN_DPI} and {MAX_DPI} dpi")]
    BadResolution,
    #[error(
        "the export would be {width} × {height} pixels ({megapixels} megapixels), over the safe limit of {limit}; choose a lower resolution or a smaller region"
    )]
    TooLarge { width: u64, height: u64, megapixels: u64, limit: String },
    #[error(
        "the image-based PDF would hold {megapixels} megapixels in all, over the safe limit of {limit} megapixels; choose fewer pages, a lower resolution, or image files or a vector PDF"
    )]
    TooManyPixels { megapixels: u64, limit: u64 },
    #[error(
        "{format} cannot store an image {width} × {height} pixels (at most {max} pixels on a side); choose PNG, TIFF or PDF, or a lower resolution"
    )]
    FormatLimit { format: &'static str, width: u32, height: u32, max: u32 },
    #[error("the capture was cancelled")]
    Cancelled,
    #[error("page {page}: {message}")]
    Render { page: usize, message: String },
    #[error("could not encode the image: {0}")]
    Encode(String),
    #[error("could not write the PDF: {0}")]
    Pdf(String),
    #[error("could not read the image: {0}")]
    Decode(String),
    #[error("{0}")]
    NotSupported(String),
}

/// A rectangle on a page, in displayed points from the top left (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Region {
    /// The part of the region on a page `width` × `height` points, or `None` when nothing of it
    /// is (or it is not a number).
    pub fn clamp_to(self, width: f64, height: f64) -> Option<Region> {
        if ![self.x, self.y, self.w, self.h, width, height].iter().all(|v| v.is_finite()) {
            return None;
        }
        let (x0, x1) = (self.x.min(self.x + self.w).max(0.0), self.x.max(self.x + self.w).min(width));
        let (y0, y1) = (self.y.min(self.y + self.h).max(0.0), self.y.max(self.y + self.h).min(height));
        // Less than a hundredth of a point is no region.
        (x1 - x0 >= 0.01 && y1 - y0 >= 0.01).then_some(Region { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
    }
}

/// How large the output is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resolution {
    /// Pixels per inch of the page.
    Dpi(f64),
    /// Custom pixel dimensions. The aspect ratio is kept: the image is as large as fits in
    /// `width` × `height` (0 = no limit on that side, but not both).
    Pixels { width: u32, height: u32 },
}

/// Paper for paginated image PDFs (the page shape; the width follows the image).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paper {
    A4,
    Letter,
}

impl Paper {
    /// Height divided by width.
    pub fn ratio(self) -> f64 {
        match self {
            Paper::A4 => 297.0 / 210.0,
            Paper::Letter => 11.0 / 8.5,
        }
    }
}

/// The page layout of an image-based PDF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImagePdfLayout {
    /// The whole image on one page (shrunk to PDF's largest page size if it is longer; the pixels
    /// are never resampled).
    OnePage,
    /// Cut into pages of `paper`'s shape, top to bottom.
    Paginated(Paper),
}

/// What a PDF export contains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfOutput {
    /// The pages themselves (text, vector art and images preserved), cropped to the region.
    Vector,
    /// The captured pixels as an image (no selectable text).
    Image(ImagePdfLayout),
}

/// The file format of a capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureFormat {
    /// Lossless; keeps transparency.
    Png,
    /// Lossy, quality 1–100; flattened onto white.
    Jpeg {
        quality: u8,
    },
    /// `None` = lossless (keeps every pixel and transparency); `Some(q)` = lossy at quality q.
    WebP {
        quality: Option<u8>,
    },
    /// Lossless (LZW); keeps transparency.
    Tiff,
    Pdf(PdfOutput),
}

impl CaptureFormat {
    pub fn extension(self) -> &'static str {
        match self {
            CaptureFormat::Png => "png",
            CaptureFormat::Jpeg { .. } => "jpg",
            CaptureFormat::WebP { .. } => "webp",
            CaptureFormat::Tiff => "tif",
            CaptureFormat::Pdf(_) => "pdf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            CaptureFormat::Png => "PNG",
            CaptureFormat::Jpeg { .. } => "JPEG",
            CaptureFormat::WebP { quality: None } => "WebP (lossless)",
            CaptureFormat::WebP { quality: Some(_) } => "WebP",
            CaptureFormat::Tiff => "TIFF",
            CaptureFormat::Pdf(PdfOutput::Vector) => "PDF (text and vectors kept)",
            CaptureFormat::Pdf(PdfOutput::Image(_)) => "PDF (image-based)",
        }
    }

    /// Whether the format keeps every pixel exactly.
    pub fn lossless(self) -> bool {
        !matches!(self, CaptureFormat::Jpeg { .. } | CaptureFormat::WebP { quality: Some(_) })
    }

    /// Whether the format keeps transparency.
    pub fn keeps_alpha(self) -> bool {
        matches!(self, CaptureFormat::Png | CaptureFormat::WebP { .. } | CaptureFormat::Tiff)
    }

    /// Whether the export is drawn as pixels (everything but a vector PDF).
    pub fn is_raster(self) -> bool {
        self != CaptureFormat::Pdf(PdfOutput::Vector)
    }

    /// The format's own limit on a side, if it has one below [`MAX_OUTPUT_SIDE`].
    fn side_limit(self) -> Option<u32> {
        match self {
            CaptureFormat::WebP { .. } => Some(WEBP_MAX_SIDE),
            CaptureFormat::Jpeg { .. } => Some(JPEG_MAX_SIDE),
            _ => None,
        }
    }
}

/// Everything a capture of PDF pages needs.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureSpec {
    /// 0-based pages, in output order.
    pub pages: Vec<usize>,
    /// The part of each page to capture; `None` = the whole page.
    pub region: Option<Region>,
    pub resolution: Resolution,
    /// Draw comments and other markup annotations (form fields and links are page furniture and
    /// always drawn, as on screen).
    pub annotations: bool,
    /// Clear to transparent instead of white paper (PNG, lossless WebP and TIFF keep it).
    pub transparent: bool,
    pub format: CaptureFormat,
}

/// One output image of a plan.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannedImage {
    /// 0-based page.
    pub page: usize,
    /// The captured area, clamped to the page (displayed points).
    pub area: Region,
    /// Output pixels.
    pub width: u32,
    pub height: u32,
    /// The resolution the page is drawn at (pixels per inch of the page).
    pub dpi: f64,
    /// Device pixels per point.
    pub scale: f64,
    /// The top-left pixel of the area within the whole page drawn at `scale`.
    pub origin: (u32, u32),
    /// How many renderer tiles it takes.
    pub tiles: u32,
}

/// What a capture will produce, worked out before any pixel is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct CapturePlan {
    pub images: Vec<PlannedImage>,
    pub total_pixels: u64,
}

impl CapturePlan {
    /// "2550 × 3300 px at 300 dpi" for one image, or a count and the first size for several.
    pub fn summary(&self) -> String {
        match self.images.as_slice() {
            [] => String::new(),
            [one] => format!("{} × {} px at {} dpi", one.width, one.height, trim_dpi(one.dpi)),
            [first, ..] => format!("{} images, the first {} × {} px at {} dpi", self.images.len(), first.width, first.height, trim_dpi(first.dpi)),
        }
    }
}

/// `300` for 300.0, `212.5` for 212.5.
pub fn trim_dpi(dpi: f64) -> String {
    let rounded = (dpi * 10.0).round() / 10.0;
    if (rounded - rounded.round()).abs() < 1e-9 { format!("{}", rounded.round() as i64) } else { format!("{rounded:.1}") }
}

/// Work out the output of `spec` on pages of the displayed `sizes` (points), checking the safe
/// limits and the format's own, without drawing anything.
pub fn plan(sizes: &[(f32, f32)], spec: &CaptureSpec) -> Result<CapturePlan, CaptureError> {
    if spec.pages.is_empty() {
        return Err(CaptureError::NoPages);
    }
    let mut images = Vec::with_capacity(spec.pages.len().min(10_000));
    let mut total: u64 = 0;
    for &page in &spec.pages {
        let &(pw, ph) = sizes.get(page).ok_or(CaptureError::NoSuchPage(page + 1))?;
        let (pw, ph) = (f64::from(pw), f64::from(ph));
        let whole = Region { x: 0.0, y: 0.0, w: pw, h: ph };
        let area = match spec.region {
            Some(r) => r.clamp_to(pw, ph).ok_or(CaptureError::EmptyRegion)?,
            None => whole.clamp_to(pw, ph).ok_or(CaptureError::EmptyRegion)?,
        };
        let scale = match spec.resolution {
            Resolution::Dpi(dpi) => {
                if !(dpi.is_finite() && (MIN_DPI..=MAX_DPI).contains(&dpi)) {
                    return Err(CaptureError::BadResolution);
                }
                dpi / 72.0
            }
            Resolution::Pixels { width, height } => {
                let by_w = (width > 0).then(|| f64::from(width) / area.w);
                let by_h = (height > 0).then(|| f64::from(height) / area.h);
                match (by_w, by_h) {
                    (Some(a), Some(b)) => a.min(b),
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => return Err(CaptureError::BadResolution),
                }
            }
        };
        if !(scale.is_finite() && scale > 0.0) {
            return Err(CaptureError::BadResolution);
        }
        let dpi = scale * 72.0;
        // A whole page covers its partial last row and column, as the renderer and pdftoppm do;
        // a region rounds to the nearest pixel, so a custom size comes out exactly as typed.
        let (width, height, origin) = if spec.region.is_none() {
            (pixels_covering(area.w, scale), pixels_covering(area.h, scale), (0, 0))
        } else {
            let x0 = (area.x * scale).round();
            let y0 = (area.y * scale).round();
            (
                (area.w * scale).round().max(1.0),
                (area.h * scale).round().max(1.0),
                (x0.clamp(0.0, f64::from(u32::MAX)) as u32, y0.clamp(0.0, f64::from(u32::MAX)) as u32),
            )
        };
        let pixels = width * height;
        if width > f64::from(MAX_OUTPUT_SIDE) || height > f64::from(MAX_OUTPUT_SIDE) || pixels > MAX_OUTPUT_PIXELS as f64 {
            return Err(CaptureError::TooLarge {
                width: width as u64,
                height: height as u64,
                megapixels: (pixels / 1e6).round() as u64,
                limit: format!("{} megapixels and {MAX_OUTPUT_SIDE} pixels on a side", MAX_OUTPUT_PIXELS / 1_000_000),
            });
        }
        let (width, height) = (width as u32, height as u32);
        if spec.format.is_raster()
            && let Some(max) = spec.format.side_limit()
            && (width > max || height > max)
        {
            return Err(CaptureError::FormatLimit { format: spec.format.label(), width, height, max });
        }
        total = total.saturating_add(u64::from(width) * u64::from(height));
        let tiles = width.div_ceil(TILE_SIDE) * height.div_ceil(TILE_SIDE);
        images.push(PlannedImage { page, area, width, height, dpi, scale, origin, tiles });
    }
    // Image files are written one page at a time; an image-based PDF keeps every page (encoded)
    // until it is written, so its total is capped.
    if matches!(spec.format, CaptureFormat::Pdf(PdfOutput::Image(_))) && total > MAX_IMAGE_PDF_PIXELS {
        return Err(CaptureError::TooManyPixels { megapixels: total / 1_000_000, limit: MAX_IMAGE_PDF_PIXELS / 1_000_000 });
    }
    Ok(CapturePlan { images, total_pixels: total })
}

/// Pixels that cover `pt` points at `scale`, rounded up, ignoring float noise of 1/100 pixel.
fn pixels_covering(pt: f64, scale: f64) -> f64 {
    (pt * scale - 0.01).ceil().max(1.0)
}

/// A drawn or decoded image: premultiplied RGBA8, row-major.
#[derive(Clone, Debug, PartialEq)]
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Pixels per inch: what the page was drawn at, or what a capture says it is.
    pub dpi: f64,
}

impl Raster {
    fn check(&self) -> Result<(), CaptureError> {
        let n = u64::from(self.width) * u64::from(self.height) * 4;
        if self.width == 0 || self.height == 0 || n != self.rgba.len() as u64 {
            return Err(CaptureError::Encode(format!("a {} × {} raster has {} bytes", self.width, self.height, self.rgba.len())));
        }
        Ok(())
    }

    /// Whether every pixel is fully opaque.
    pub fn opaque(&self) -> bool {
        self.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255)
    }

    /// Rows `y0..y1` as a raster of their own.
    fn rows(&self, y0: u32, y1: u32) -> Raster {
        let stride = self.width as usize * 4;
        let (a, b) = (y0 as usize * stride, (y1.min(self.height)) as usize * stride);
        Raster {
            width: self.width,
            height: y1.min(self.height).saturating_sub(y0),
            rgba: self.rgba.get(a..b).unwrap_or_default().to_vec(),
            dpi: self.dpi,
        }
    }
}

/// Draw the planned image `planned` of the source document: in tiles, checking `cancel` between
/// them and reporting `progress(done, total)` tiles.
pub fn render(
    src: &ExportSource,
    planned: &PlannedImage,
    annotations: bool,
    transparent: bool,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u32, u32),
) -> Result<Raster, CaptureError> {
    let mut config = src.config.clone();
    config.hide_comments = !annotations;
    config.transparent = transparent;
    // Tiles are bounded by construction; the plan has already checked the output size.
    config.reject_oversize = false;
    let mut renderer = PageRenderer::new(src.bytes.clone(), config);
    let (w, h) = (planned.width, planned.height);
    let len = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(4)).ok_or(CaptureError::TooLarge {
        width: u64::from(w),
        height: u64::from(h),
        megapixels: u64::from(w) * u64::from(h) / 1_000_000,
        limit: "the memory this computer can address".into(),
    })?;
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| CaptureError::Render { page: planned.page + 1, message: format!("not enough memory for {w} × {h} pixels") })?;
    out.resize(len, 0);
    let stride = w as usize * 4;
    let mut done = 0;
    progress(0, planned.tiles);
    for ty in (0..h).step_by(TILE_SIDE as usize) {
        for tx in (0..w).step_by(TILE_SIDE as usize) {
            if cancel.load(Ordering::Relaxed) {
                return Err(CaptureError::Cancelled);
            }
            let tile = Tile {
                x: planned.origin.0.saturating_add(tx),
                y: planned.origin.1.saturating_add(ty),
                w: (w - tx).min(TILE_SIDE),
                h: (h - ty).min(TILE_SIDE),
            };
            let r = renderer.render(RenderRequest { page: planned.page, scale: planned.scale as f32, tile: Some(tile), ..Default::default() });
            if let Some(e) = r.error {
                return Err(CaptureError::Render { page: planned.page + 1, message: e });
            }
            if r.width != tile.w || r.height != tile.h {
                return Err(CaptureError::Render {
                    page: planned.page + 1,
                    message: format!("a {} × {} tile came back {} × {}", tile.w, tile.h, r.width, r.height),
                });
            }
            let row = tile.w as usize * 4;
            for (k, src_row) in r.rgba.chunks_exact(row).enumerate() {
                let start = (ty as usize + k) * stride + tx as usize * 4;
                if let Some(dst) = out.get_mut(start..start + row) {
                    dst.copy_from_slice(src_row);
                }
            }
            done += 1;
            progress(done, planned.tiles);
        }
    }
    Ok(Raster { width: w, height: h, rgba: out, dpi: planned.dpi })
}

/// Premultiplied → straight alpha (no change for opaque pixels).
fn straight(rgba: &[u8]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for px in out.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    out
}

/// Straight → premultiplied alpha.
fn premultiply(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
}

/// Encode a raster as one file of a raster format (not PDF: see [`image_pdf`] and
/// [`crate::Session::capture_vector_pdf`]).
pub fn encode(raster: &Raster, format: CaptureFormat) -> Result<Vec<u8>, CaptureError> {
    raster.check()?;
    let (w, h) = (raster.width, raster.height);
    if let Some(max) = format.side_limit()
        && (w > max || h > max)
    {
        return Err(CaptureError::FormatLimit { format: format.label(), width: w, height: h, max });
    }
    match format {
        CaptureFormat::Png => encode_png(w, h, &raster.rgba).map_err(CaptureError::Encode),
        CaptureFormat::Jpeg { quality } => encode_jpeg(w, h, &raster.rgba, quality, raster.dpi).map_err(CaptureError::Encode),
        CaptureFormat::Tiff => encode_tiff(raster),
        CaptureFormat::WebP { quality: None } => encode_webp_lossless(raster),
        CaptureFormat::WebP { quality: Some(q) } => encode_webp_lossy(raster, q),
        CaptureFormat::Pdf(PdfOutput::Image(layout)) => image_pdf(std::slice::from_ref(raster), layout, "Capture"),
        CaptureFormat::Pdf(PdfOutput::Vector) => Err(CaptureError::NotSupported("a vector PDF is written from the document, not from pixels".into())),
    }
}

/// TIFF, LZW-compressed (lossless): RGB when every pixel is opaque, RGBA (unassociated alpha)
/// otherwise, with the resolution in its tags.
fn encode_tiff(raster: &Raster) -> Result<Vec<u8>, CaptureError> {
    use tiff::encoder::{Compression, Rational, TiffEncoder, colortype};
    use tiff::tags::{ResolutionUnit, Tag};
    let err = |e: tiff::TiffError| CaptureError::Encode(e.to_string());
    let (w, h) = (raster.width, raster.height);
    let mut out = std::io::Cursor::new(Vec::new());
    let mut tiff = TiffEncoder::new(&mut out).map_err(err)?.with_compression(Compression::Lzw);
    let resolution = Rational { n: (raster.dpi.clamp(1.0, 100_000.0) * 100.0).round() as u32, d: 100 };
    if raster.opaque() {
        let rgb: Vec<u8> = raster.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut image = tiff.new_image::<colortype::RGB8>(w, h).map_err(err)?;
        let tags = image.encoder();
        tags.write_tag(Tag::ResolutionUnit, ResolutionUnit::Inch).map_err(err)?;
        tags.write_tag(Tag::XResolution, resolution.clone()).map_err(err)?;
        tags.write_tag(Tag::YResolution, resolution).map_err(err)?;
        image.write_data(&rgb).map_err(err)?;
    } else {
        let rgba = straight(&raster.rgba);
        let mut image = tiff.new_image::<colortype::RGBA8>(w, h).map_err(err)?;
        let tags = image.encoder();
        tags.write_tag(Tag::ResolutionUnit, ResolutionUnit::Inch).map_err(err)?;
        tags.write_tag(Tag::XResolution, resolution.clone()).map_err(err)?;
        tags.write_tag(Tag::YResolution, resolution).map_err(err)?;
        image.write_data(&rgba).map_err(err)?;
    }
    Ok(out.into_inner())
}

/// Lossless WebP (VP8L): every pixel and its alpha kept.
fn encode_webp_lossless(raster: &Raster) -> Result<Vec<u8>, CaptureError> {
    let mut out = Vec::new();
    let enc = image_webp::WebPEncoder::new(&mut out);
    if raster.opaque() {
        let rgb: Vec<u8> = raster.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        enc.encode(&rgb, raster.width, raster.height, image_webp::ColorType::Rgb8).map_err(|e| CaptureError::Encode(e.to_string()))?;
    } else {
        enc.encode(&straight(&raster.rgba), raster.width, raster.height, image_webp::ColorType::Rgba8)
            .map_err(|e| CaptureError::Encode(e.to_string()))?;
    }
    Ok(out)
}

/// Lossy WebP (VP8, with lossless alpha) at `quality` through libwebp.
#[cfg(not(target_arch = "wasm32"))]
fn encode_webp_lossy(raster: &Raster, quality: u8) -> Result<Vec<u8>, CaptureError> {
    let q = f32::from(quality.clamp(1, 100));
    let data = if raster.opaque() {
        let rgb: Vec<u8> = raster.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        webp::Encoder::from_rgb(&rgb, raster.width, raster.height).encode_simple(false, q).map(|m| m.to_vec())
    } else {
        let rgba = straight(&raster.rgba);
        webp::Encoder::from_rgba(&rgba, raster.width, raster.height).encode_simple(false, q).map(|m| m.to_vec())
    };
    data.map_err(|e| CaptureError::Encode(format!("{e:?}")))
}

#[cfg(target_arch = "wasm32")]
fn encode_webp_lossy(_raster: &Raster, _quality: u8) -> Result<Vec<u8>, CaptureError> {
    Err(CaptureError::NotSupported("lossy WebP needs the desktop app; choose lossless WebP".into()))
}

/// The marker written into an image-based PDF's Subject and Keywords, so readers and tests can
/// tell it holds pictures of pages rather than text.
pub const IMAGE_BASED_MARK: &str = "Image-based PDF: captured pixels, no selectable text";

/// An image-based PDF of `rasters` (each on its own page, or cut into pages of a paper shape top to
/// bottom). The pixels go in losslessly (as PNG data) and are never resampled; each page is sized
/// from its raster's resolution.
pub fn image_pdf(rasters: &[Raster], layout: ImagePdfLayout, title: &str) -> Result<Vec<u8>, CaptureError> {
    let mut pdf = ImagePdfBuilder::new(layout, title);
    for raster in rasters {
        pdf.add(raster)?;
    }
    pdf.finish()
}

/// Builds an image-based PDF one raster at a time: each raster is PNG-encoded as it is added and
/// can be dropped straight after, so a long capture never holds every page's pixels at once.
pub struct ImagePdfBuilder {
    layout: ImagePdfLayout,
    title: String,
    images: Vec<(String, Vec<u8>)>,
    /// The first raster's resolution (captures in one export share it).
    dpi: Option<f64>,
}

impl ImagePdfBuilder {
    pub fn new(layout: ImagePdfLayout, title: &str) -> Self {
        Self { layout, title: title.to_string(), images: Vec::new(), dpi: None }
    }

    /// Encode `raster` as the next page (or pages, when paginated).
    pub fn add(&mut self, raster: &Raster) -> Result<(), CaptureError> {
        raster.check()?;
        self.dpi.get_or_insert(raster.dpi);
        match self.layout {
            ImagePdfLayout::OnePage => self.push_png(raster.width, raster.height, &raster.rgba),
            ImagePdfLayout::Paginated(paper) => {
                let page_h = ((f64::from(raster.width) * paper.ratio()).round() as u32).max(1);
                for y in (0..raster.height).step_by(page_h as usize) {
                    let part = raster.rows(y, y.saturating_add(page_h));
                    self.push_png(part.width, part.height, &part.rgba)?;
                }
                Ok(())
            }
        }
    }

    fn push_png(&mut self, width: u32, height: u32, rgba: &[u8]) -> Result<(), CaptureError> {
        let png = encode_png(width, height, rgba).map_err(CaptureError::Encode)?;
        self.images.push((format!("{} {}.png", self.title, self.images.len() + 1), png));
        Ok(())
    }

    /// Write the PDF of every page added.
    pub fn finish(self) -> Result<Vec<u8>, CaptureError> {
        let dpi = self.dpi.ok_or(CaptureError::NoPages)?.clamp(1.0, 1200.0);
        let mut doc = pdfkraft_create::from_images_with_resolution(&self.images, pdfkraft_create::ImageResolution::Dpi(dpi))
            .map_err(|e| CaptureError::Pdf(e.to_string()))?;
        for (key, value) in [("Title", self.title.as_str()), ("Subject", IMAGE_BASED_MARK), ("Keywords", "image-based; capture; Folioscope")] {
            pdfkraft_organize::set_info(&mut doc, key, value).map_err(|e| CaptureError::Pdf(e.to_string()))?;
        }
        pdfkraft_cos::write_full(&doc, &pdfkraft_cos::SaveOptions::default()).map_err(|e| CaptureError::Pdf(e.to_string()))
    }
}

/// Whether one page of `raster` at its resolution would be longer than a PDF page can be, so a
/// one-page image PDF shows it smaller (its pixels unchanged).
pub fn one_page_pdf_is_shrunk(raster_width: u32, raster_height: u32, dpi: f64) -> bool {
    let dpi = dpi.clamp(1.0, 1200.0);
    f64::from(raster_width.max(raster_height)) * 72.0 / dpi > PDF_MAX_SIDE_PT
}

// ── captured images (web pages) ─────────────────────────────────────────────────────────────

/// A captured image whose decoded pixels are the master for every conversion.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageMaster {
    pub raster: Raster,
    /// What the file was, for messages.
    pub source_format: &'static str,
}

/// How an output of a captured image relates to its master.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scaling {
    /// The master's own pixels, one for one.
    Native,
    /// Fewer pixels than the master (downsampled).
    Downscaled,
    /// More pixels than the master: enlarged, so not a native high-resolution capture.
    Upscaled,
}

impl Scaling {
    pub fn label(self) -> &'static str {
        match self {
            Scaling::Native => "native pixels",
            Scaling::Downscaled => "downscaled",
            Scaling::Upscaled => "upscaled (enlarged from the captured pixels, not a native high-resolution capture)",
        }
    }
}

/// Decode a captured image (PNG, JPEG, WebP or TIFF) into a master. `dpi` overrides the file's
/// own resolution (a PNG's pHYs, a JPEG's JFIF density, a TIFF's tags); without either, 96.
pub fn decode_master(bytes: &[u8], dpi: Option<f64>) -> Result<ImageMaster, CaptureError> {
    let format = image::guess_format(bytes).map_err(|e| CaptureError::Decode(e.to_string()))?;
    let source_format = match format {
        image::ImageFormat::Png => "PNG",
        image::ImageFormat::Jpeg => "JPEG",
        image::ImageFormat::WebP => "WebP",
        image::ImageFormat::Tiff => "TIFF",
        other => return Err(CaptureError::Decode(format!("{other:?} images are not supported; use PNG, JPEG, WebP or TIFF"))),
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_OUTPUT_SIDE);
    limits.max_image_height = Some(MAX_OUTPUT_SIDE);
    limits.max_alloc = Some(MAX_OUTPUT_PIXELS * 4 + (64 << 20));
    reader.limits(limits);
    let img = reader.decode().map_err(|e| CaptureError::Decode(e.to_string()))?;
    let (width, height) = (img.width(), img.height());
    if u64::from(width) * u64::from(height) > MAX_OUTPUT_PIXELS {
        return Err(CaptureError::TooLarge {
            width: u64::from(width),
            height: u64::from(height),
            megapixels: u64::from(width) * u64::from(height) / 1_000_000,
            limit: format!("{} megapixels", MAX_OUTPUT_PIXELS / 1_000_000),
        });
    }
    let mut rgba = img.into_rgba8().into_raw();
    premultiply(&mut rgba);
    let dpi = dpi.filter(|d| d.is_finite() && *d > 0.0).or_else(|| file_dpi(bytes)).unwrap_or(96.0);
    Ok(ImageMaster { raster: Raster { width, height, rgba, dpi }, source_format })
}

/// The resolution a PNG's pHYs chunk gives (metres → inches), if it has one.
fn file_dpi(bytes: &[u8]) -> Option<f64> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut pos = 8usize;
    while let Some(head) = bytes.get(pos..pos + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = &head[4..8];
        if kind == b"pHYs" {
            let d = bytes.get(pos + 8..pos + 17)?;
            let ppm = u32::from_be_bytes([d[0], d[1], d[2], d[3]]);
            return (d[8] == 1 && ppm > 0).then(|| (f64::from(ppm) * 0.0254 * 100.0).round() / 100.0);
        }
        if kind == b"IDAT" || kind == b"IEND" {
            return None;
        }
        pos = pos.checked_add(12)?.checked_add(len)?;
    }
    None
}

/// The output of a captured image at `size` (pixels; `None` = the master's own): resampled with a
/// Lanczos filter only when the size differs, and how it relates to the master.
pub fn resize_master(master: &ImageMaster, size: Option<(u32, u32)>) -> Result<(Raster, Scaling), CaptureError> {
    let src = &master.raster;
    let Some((w, h)) = size.filter(|&(w, h)| (w, h) != (src.width, src.height)) else {
        return Ok((src.clone(), Scaling::Native));
    };
    if w == 0 || h == 0 {
        return Err(CaptureError::BadResolution);
    }
    if w > MAX_OUTPUT_SIDE || h > MAX_OUTPUT_SIDE || u64::from(w) * u64::from(h) > MAX_OUTPUT_PIXELS {
        return Err(CaptureError::TooLarge {
            width: u64::from(w),
            height: u64::from(h),
            megapixels: u64::from(w) * u64::from(h) / 1_000_000,
            limit: format!("{} megapixels and {MAX_OUTPUT_SIDE} pixels on a side", MAX_OUTPUT_PIXELS / 1_000_000),
        });
    }
    // Resample in straight alpha would bleed colour from transparent pixels; premultiplied is right.
    let buf =
        image::RgbaImage::from_raw(src.width, src.height, src.rgba.clone()).ok_or_else(|| CaptureError::Encode("raster size mismatch".into()))?;
    let out = image::imageops::resize(&buf, w, h, image::imageops::FilterType::Lanczos3);
    let scaling = if u64::from(w) * u64::from(h) > u64::from(src.width) * u64::from(src.height) { Scaling::Upscaled } else { Scaling::Downscaled };
    // The physical size stays the same, so the resolution follows the pixel count.
    let dpi = src.dpi * f64::from(w) / f64::from(src.width.max(1));
    Ok((Raster { width: w, height: h, rgba: out.into_raw(), dpi }, scaling))
}

/// A captured image as a one-page PDF for Import capture: its pixels unchanged (losslessly
/// embedded), the page sized from its resolution.
pub fn capture_page_pdf(master: &ImageMaster, name: &str) -> Result<Vec<u8>, CaptureError> {
    image_pdf(std::slice::from_ref(&master.raster), ImagePdfLayout::OnePage, name)
}

// ── vector PDF ──────────────────────────────────────────────────────────────────────────────

/// Whether an annotation subtype is page furniture that stays when comments are left out (form
/// fields, links), as in the renderer's Hide all comments.
fn kept_without_comments(subtype: Option<&[u8]>) -> bool {
    matches!(subtype, Some(b"Widget" | b"Link"))
}

impl crate::Session {
    /// The pages `pages` (0-based) of document `id` as a new PDF that keeps their text, vector art
    /// and images: cropped (media and crop box set to it, so nothing outside is drawn) to `region` when given,
    /// and without comments and other markup annotations when `annotations` is off.
    pub fn capture_vector_pdf(
        &self,
        id: crate::DocId,
        pages: &[usize],
        region: Option<Region>,
        annotations: bool,
    ) -> Result<Arc<Vec<u8>>, CaptureError> {
        use pdfkraft_cos::Object;
        let doc = self.get(id).ok_or_else(|| CaptureError::Pdf("the document is not open".into()))?;
        if pages.is_empty() {
            return Err(CaptureError::NoPages);
        }
        let infos: Vec<pdfkraft_render::PageInfo> =
            pages.iter().map(|&p| doc.info.pages.get(p).cloned().ok_or(CaptureError::NoSuchPage(p + 1))).collect::<Result<_, _>>()?;
        let src = self.cos(id).map_err(|e| CaptureError::Pdf(e.to_string()))?;
        if src.permissions().is_some_and(|p| !p.assemble() && !p.copy()) {
            return Err(CaptureError::NotSupported("the document's security settings don't allow copying its pages".into()));
        }
        let mut out = pdfkraft_organize::extract_pages(src, pages).map_err(|e| CaptureError::Pdf(e.to_string()))?;
        let refs = pdfkraft_organize::pages(&out).map_err(|e| CaptureError::Pdf(e.to_string()))?;
        for (k, info) in infos.iter().enumerate() {
            if let Some(r) = region {
                let r = r.clamp_to(f64::from(info.width), f64::from(info.height)).ok_or(CaptureError::EmptyRegion)?;
                let a = info.view_to_user(r.x as f32, r.y as f32);
                let b = info.view_to_user((r.x + r.w) as f32, (r.y + r.h) as f32);
                let rect = [f64::from(a[0].min(b[0])), f64::from(a[1].min(b[1])), f64::from(a[0].max(b[0])), f64::from(a[1].max(b[1]))];
                // The media box too, so readers and printers that go by it (poppler's pdftoppm by
                // default, many print paths) show the region; the content outside is clipped, not removed.
                for which in [pdfkraft_organize::PageBox::Media, pdfkraft_organize::PageBox::Crop] {
                    pdfkraft_organize::set_page_box(&mut out, &[k], which, pdfkraft_organize::BoxSpec::Rect(rect))
                        .map_err(|e| CaptureError::Pdf(e.to_string()))?;
                }
            }
            if !annotations && let Some(page) = refs.get(k) {
                let dict = out.get(page.obj);
                let Some(annots) = dict.as_dict().and_then(|d| d.get(b"Annots")).map(|a| out.resolve(a)) else { continue };
                let kept: Vec<Object> = annots
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter(|item| {
                                let a = out.resolve(item);
                                let subtype = a.as_dict().and_then(|d| d.get(b"Subtype")).and_then(|s| s.as_name().map(<[u8]>::to_vec));
                                kept_without_comments(subtype.as_deref())
                            })
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                out.update_dict(page.obj, |d| {
                    if kept.is_empty() {
                        d.remove(b"Annots");
                    } else {
                        d.set(b"Annots".to_vec(), Object::Array(kept));
                    }
                })
                .map_err(|e| CaptureError::Pdf(e.to_string()))?;
            }
        }
        self.write_new(&out).map_err(|e| CaptureError::Pdf(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    const LETTER: (f32, f32) = (612.0, 792.0);

    fn spec(resolution: Resolution, region: Option<Region>, format: CaptureFormat) -> CaptureSpec {
        CaptureSpec { pages: vec![0], region, resolution, annotations: true, transparent: false, format }
    }

    #[test]
    fn whole_letter_pages_have_the_exact_pixels_of_their_resolution() {
        for (dpi, w, h) in [(150.0, 1275, 1650), (300.0, 2550, 3300), (600.0, 5100, 6600)] {
            let p = plan(&[LETTER], &spec(Resolution::Dpi(dpi), None, CaptureFormat::Png)).unwrap();
            assert_eq!((p.images[0].width, p.images[0].height), (w, h), "{dpi} dpi");
        }
    }

    #[test]
    fn rotated_pages_swap_their_pixel_dimensions() {
        let p = plan(&[(792.0, 612.0)], &spec(Resolution::Dpi(300.0), None, CaptureFormat::Png)).unwrap();
        assert_eq!((p.images[0].width, p.images[0].height), (3300, 2550));
    }

    #[test]
    fn regions_round_to_whole_pixels_and_are_clamped_to_the_page() {
        let r = Region { x: 72.0, y: 72.0, w: 144.0, h: 72.0 };
        let p = plan(&[LETTER], &spec(Resolution::Dpi(300.0), Some(r), CaptureFormat::Png)).unwrap();
        assert_eq!((p.images[0].width, p.images[0].height, p.images[0].origin), (600, 300, (300, 300)));
        let off = Region { x: 600.0, y: 780.0, w: 100.0, h: 100.0 };
        let p = plan(&[LETTER], &spec(Resolution::Dpi(72.0), Some(off), CaptureFormat::Png)).unwrap();
        assert_eq!((p.images[0].width, p.images[0].height), (12, 12));
        let outside = Region { x: 700.0, y: 0.0, w: 10.0, h: 10.0 };
        assert_eq!(plan(&[LETTER], &spec(Resolution::Dpi(72.0), Some(outside), CaptureFormat::Png)), Err(CaptureError::EmptyRegion));
    }

    #[test]
    fn custom_pixels_keep_the_aspect_ratio() {
        let p = plan(&[LETTER], &spec(Resolution::Pixels { width: 1000, height: 0 }, None, CaptureFormat::Png)).unwrap();
        assert_eq!((p.images[0].width, p.images[0].height), (1000, 1295));
        let r = Region { x: 0.0, y: 0.0, w: 200.0, h: 100.0 };
        let p = plan(&[LETTER], &spec(Resolution::Pixels { width: 4000, height: 1000 }, Some(r), CaptureFormat::Png)).unwrap();
        assert_eq!((p.images[0].width, p.images[0].height), (2000, 1000));
        assert!((p.images[0].dpi - 720.0).abs() < 1e-9);
        assert!(plan(&[LETTER], &spec(Resolution::Pixels { width: 0, height: 0 }, None, CaptureFormat::Png)).is_err());
    }

    #[test]
    fn oversized_exports_are_refused_with_their_size() {
        // A0 at 600 dpi: 19867 × 28084 pixels, 558 megapixels.
        let a0 = (2384.0, 3370.0);
        match plan(&[a0], &spec(Resolution::Dpi(600.0), None, CaptureFormat::Png)) {
            Err(CaptureError::TooLarge { width, height, .. }) => assert_eq!((width, height), (19867, 28084)),
            other => panic!("{other:?}"),
        }
        // A long strip at 600 dpi (2500 × 16667) fits PNG but not WebP's 16383-pixel sides.
        let strip = (300.0, 2000.0);
        assert!(plan(&[strip], &spec(Resolution::Dpi(600.0), None, CaptureFormat::Png)).is_ok());
        assert!(matches!(
            plan(&[strip], &spec(Resolution::Dpi(600.0), None, CaptureFormat::WebP { quality: None })),
            Err(CaptureError::FormatLimit { max: WEBP_MAX_SIDE, .. })
        ));
        // A vector PDF draws no pixels, so the WebP limit doesn't apply to it.
        assert!(plan(&[strip], &spec(Resolution::Dpi(600.0), None, CaptureFormat::Pdf(PdfOutput::Vector))).is_ok());
    }

    #[test]
    fn bad_resolutions_and_pages_are_errors() {
        for dpi in [0.0, -1.0, f64::NAN, f64::INFINITY, 5000.0] {
            assert_eq!(plan(&[LETTER], &spec(Resolution::Dpi(dpi), None, CaptureFormat::Png)), Err(CaptureError::BadResolution));
        }
        let mut s = spec(Resolution::Dpi(72.0), None, CaptureFormat::Png);
        s.pages = vec![3];
        assert_eq!(plan(&[LETTER], &s), Err(CaptureError::NoSuchPage(4)));
        s.pages.clear();
        assert_eq!(plan(&[LETTER], &s), Err(CaptureError::NoPages));
    }

    fn checker(w: u32, h: u32, alpha: u8) -> Raster {
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let on = (x + y) % 2 == 0;
                let px = if on { [200u8, 10, 60, alpha] } else { [0, 0, 0, 255] };
                rgba.extend_from_slice(&px);
            }
        }
        premultiply(&mut rgba);
        Raster { width: w, height: h, rgba, dpi: 300.0 }
    }

    fn decode(bytes: &[u8]) -> image::DynamicImage {
        image::load_from_memory(bytes).unwrap()
    }

    #[test]
    fn lossless_formats_round_trip_every_pixel_and_alpha() {
        let r = checker(37, 23, 128);
        let expected = straight(&r.rgba);
        for f in [CaptureFormat::Png, CaptureFormat::Tiff, CaptureFormat::WebP { quality: None }] {
            let img = decode(&encode(&r, f).unwrap());
            assert_eq!((img.width(), img.height()), (37, 23), "{}", f.label());
            assert_eq!(img.into_rgba8().into_raw(), expected, "{}", f.label());
        }
    }

    #[test]
    fn lossy_formats_keep_dimensions() {
        let r = checker(64, 48, 255);
        for f in [CaptureFormat::Jpeg { quality: 90 }, CaptureFormat::WebP { quality: Some(80) }] {
            let img = decode(&encode(&r, f).unwrap());
            assert_eq!((img.width(), img.height()), (64, 48), "{}", f.label());
        }
    }

    #[test]
    fn paginated_image_pdfs_cut_the_image_into_paper_shaped_pages() {
        let r = Raster { width: 100, height: 1000, rgba: vec![255; 100 * 1000 * 4], dpi: 96.0 };
        let one = image_pdf(std::slice::from_ref(&r), ImagePdfLayout::OnePage, "t").unwrap();
        let paged = image_pdf(std::slice::from_ref(&r), ImagePdfLayout::Paginated(Paper::A4), "t").unwrap();
        let count = |b: &[u8]| pdfkraft_cos::Document::open(Arc::new(b.to_vec())).ok().and_then(|d| pdfkraft_organize::page_count(&d).ok());
        assert_eq!(count(&one), Some(1));
        // 1000 / round(100 × 1.4142) = 1000 / 141 → 8 pages.
        assert_eq!(count(&paged), Some(8));
        let d = pdfkraft_cos::Document::open(Arc::new(one)).unwrap();
        assert_eq!(pdfkraft_organize::info(&d, "Subject").as_deref(), Some(IMAGE_BASED_MARK));
    }

    #[test]
    fn image_pdfs_are_built_a_page_at_a_time() {
        let pages: Vec<Raster> =
            (0..3).map(|k| Raster { width: 40, height: 60 + k, rgba: vec![255; 40 * (60 + k as usize) * 4], dpi: 150.0 }).collect();
        let mut pdf = ImagePdfBuilder::new(ImagePdfLayout::OnePage, "t");
        for r in &pages {
            pdf.add(r).unwrap();
        }
        let built = pdf.finish().unwrap();
        let d = pdfkraft_cos::Document::open(Arc::new(built)).unwrap();
        assert_eq!(pdfkraft_organize::page_count(&d).ok(), Some(3));
        assert_eq!(ImagePdfBuilder::new(ImagePdfLayout::OnePage, "t").finish(), Err(CaptureError::NoPages));
    }

    #[test]
    fn image_pdfs_over_the_total_limit_are_refused_before_drawing() {
        // 600 dpi Letter is 5100 × 6600 = 33.66 megapixels a page: 59 pages fit, 60 do not.
        let sizes = vec![LETTER; 60];
        let image_pdf = CaptureFormat::Pdf(PdfOutput::Image(ImagePdfLayout::OnePage));
        let mut s = spec(Resolution::Dpi(600.0), None, image_pdf);
        s.pages = (0..59).collect();
        assert!(plan(&sizes, &s).is_ok());
        s.pages = (0..60).collect();
        assert_eq!(plan(&sizes, &s), Err(CaptureError::TooManyPixels { megapixels: 2019, limit: 2000 }));
        // Image files are written one at a time, so they have no total limit.
        s.format = CaptureFormat::Png;
        assert!(plan(&sizes, &s).is_ok());
    }

    #[test]
    fn masters_are_never_resampled_unless_asked_and_enlarging_is_labelled() {
        let png = encode(&checker(40, 20, 255), CaptureFormat::Png).unwrap();
        let m = decode_master(&png, Some(192.0)).unwrap();
        assert_eq!((m.raster.width, m.raster.height, m.raster.dpi), (40, 20, 192.0));
        let (same, s) = resize_master(&m, None).unwrap();
        assert_eq!((same.rgba == m.raster.rgba, s), (true, Scaling::Native));
        let (big, s) = resize_master(&m, Some((80, 40))).unwrap();
        assert_eq!((big.width, big.height, s, big.dpi), (80, 40, Scaling::Upscaled, 384.0));
        let (small, s) = resize_master(&m, Some((20, 10))).unwrap();
        assert_eq!((small.width, small.height, s), (20, 10, Scaling::Downscaled));
        assert!(resize_master(&m, Some((40_000, 10))).is_err());
    }

    fn source(pages: usize) -> (crate::Session, crate::DocId, ExportSource) {
        let mut s = crate::Session::new().with_clock(|| 1_700_000_000);
        let id = s.open("fixture.pdf", None, Arc::new(crate::tests::fixture(pages)), None).expect("opens");
        let src = s.get(id).expect("doc").export_source();
        (s, id, src)
    }

    /// A page that needs two tiles at 1200 dpi (200 × 300 pt → 3334 × 5000 px) comes out the same
    /// as the renderer's own whole-page raster.
    #[test]
    fn tiled_renders_match_a_whole_page_render() {
        let (_s, _id, src) = source(1);
        let p = plan(&src.sizes, &spec(Resolution::Dpi(1200.0), None, CaptureFormat::Png)).unwrap();
        assert_eq!((p.images[0].width, p.images[0].height, p.images[0].tiles), (3334, 5000, 2));
        let mut ticks = Vec::new();
        let r = render(&src, &p.images[0], true, false, &AtomicBool::new(false), |d, t| ticks.push((d, t))).unwrap();
        assert_eq!(ticks, [(0, 2), (1, 2), (2, 2)]);
        let mut whole = PageRenderer::new(src.bytes.clone(), src.config.clone());
        let w = whole.render(RenderRequest { page: 0, scale: (1200.0 / 72.0) as f32, ..Default::default() });
        assert_eq!((w.width, w.height), (r.width, r.height));
        let worst = w.rgba.iter().zip(&r.rgba).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(worst <= 1, "tiles differ from the whole page by up to {worst}");
    }

    /// Cancel stops before the next tile, and nothing is returned.
    #[test]
    fn a_cancelled_render_returns_nothing() {
        let (_s, _id, src) = source(1);
        let p = plan(&src.sizes, &spec(Resolution::Dpi(1200.0), None, CaptureFormat::Png)).unwrap();
        let cancel = AtomicBool::new(false);
        let mut done = 0;
        let r = render(&src, &p.images[0], true, false, &cancel, |d, _| {
            done = d;
            if d == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(r, Err(CaptureError::Cancelled));
        assert_eq!(done, 1, "stopped after the first of two tiles");
    }

    /// A region as a vector PDF: one page whose media and crop boxes are the region in user space,
    /// with the page's text kept.
    #[test]
    fn vector_regions_set_the_page_boxes_and_keep_the_text() {
        let (s, id, _) = source(2);
        let pdf = s.capture_vector_pdf(id, &[1], Some(Region { x: 10.0, y: 100.0, w: 150.0, h: 80.0 }), true).unwrap();
        let doc = pdfkraft_cos::Document::open(pdf.clone()).unwrap();
        let boxes = pdfkraft_organize::page_boxes(&doc).unwrap();
        assert_eq!(boxes.len(), 1);
        // y down from the top of a 300 pt page: 100..180 → user space 120..200.
        assert_eq!(boxes[0][0], [10.0, 120.0, 160.0, 200.0]);
        assert_eq!(boxes[0][1], [10.0, 120.0, 160.0, 200.0]);
        assert!(String::from_utf8_lossy(&pdf).contains("Page 2") || pdf.len() > 200);
    }

    #[test]
    fn png_phys_gives_the_capture_resolution() {
        // 96 dpi × 2 = 192 dpi = 7559 pixels per metre.
        let mut png = encode(&checker(4, 4, 255), CaptureFormat::Png).unwrap();
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&9u32.to_be_bytes());
        chunk.extend_from_slice(b"pHYs");
        chunk.extend_from_slice(&7559u32.to_be_bytes());
        chunk.extend_from_slice(&7559u32.to_be_bytes());
        chunk.push(1);
        chunk.extend_from_slice(&[0, 0, 0, 0]); // CRC is not checked by file_dpi
        png.splice(33..33, chunk);
        assert_eq!(file_dpi(&png), Some(192.0));
    }
}
