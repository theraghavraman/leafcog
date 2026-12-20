//! File ▸ Capture and Export (Leafcog): capture the current page, a region dragged on the
//! preview, or a range of pages, at 150/300/600 dpi, a custom resolution or custom pixel
//! dimensions, and save it as PNG, JPEG, WebP, TIFF or PDF.
//!
//! The dialog shows the output's pixel dimensions before anything is rendered (the engine's
//! [`capture::plan`]), and a preview of the page with or without its comments. Rendering runs
//! on a worker thread on the desktop (with progress and Cancel), in place on the web.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use egui::{Align, Color32, Layout, Pos2, Rect, Sense, Stroke, Vec2};
use pdfkraft_engine::capture::{self, CaptureError, CaptureFormat, CaptureSpec, ImagePdfLayout, Paper, PdfOutput, Region, Resolution};

use crate::marks_ui::PageRange;
use crate::theme::{self, Tokens};
use crate::{PDFKraftApp, widgets};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Page,
    Region,
    Range,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ResMode {
    Dpi(f64),
    Pixels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatChoice {
    Png,
    Jpeg,
    WebpLossless,
    WebpLossy,
    Tiff,
    PdfVector,
    PdfImage,
}

impl FormatChoice {
    const ALL: [FormatChoice; 7] = [
        FormatChoice::Png,
        FormatChoice::Jpeg,
        FormatChoice::WebpLossless,
        FormatChoice::WebpLossy,
        FormatChoice::Tiff,
        FormatChoice::PdfVector,
        FormatChoice::PdfImage,
    ];

    fn label(self) -> &'static str {
        match self {
            FormatChoice::Png => tl!("PNG (lossless)"),
            FormatChoice::Jpeg => tl!("JPEG"),
            FormatChoice::WebpLossless => tl!("WebP (lossless)"),
            FormatChoice::WebpLossy => tl!("WebP (lossy)"),
            FormatChoice::Tiff => tl!("TIFF (lossless)"),
            FormatChoice::PdfVector => tl!("PDF (keeps text and vectors)"),
            FormatChoice::PdfImage => tl!("PDF (image-based)"),
        }
    }
}

/// The preview's texture and what it shows (doc, page, annotations, transparent). Not part of
/// the settings: two drafts compare equal whatever their previews.
#[derive(Clone, Default)]
pub struct PreviewCache(Option<((u64, usize, bool, bool), egui::TextureHandle)>);

impl std::fmt::Debug for PreviewCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "PreviewCache(texture)" } else { "PreviewCache(none)" })
    }
}

impl PartialEq for PreviewCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The dialog's settings, kept between openings.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureDraft {
    pub scope: Scope,
    pub range: PageRange,
    /// The region, in displayed points of the previewed page; set by dragging on the preview.
    pub region: Option<Region>,
    pub res: ResMode,
    pub custom_dpi: f64,
    pub px_w: u32,
    pub px_h: u32,
    pub annotations: bool,
    pub transparent: bool,
    pub format: FormatChoice,
    pub quality: u8,
    pub paginate: bool,
    pub paper: Paper,
    /// The preview's texture and what it shows (doc, page, annotations, transparent).
    preview: PreviewCache,
    /// Where a drag on the preview started (fractions of the page).
    drag_from: Option<Pos2>,
    /// The page the capture was asked for from (the page's menu or the selection bar); `None`
    /// is the page being viewed.
    pub page: Option<usize>,
}

impl Default for CaptureDraft {
    fn default() -> Self {
        Self {
            scope: Scope::Page,
            range: PageRange::default(),
            region: None,
            res: ResMode::Dpi(300.0),
            custom_dpi: 300.0,
            px_w: 2000,
            px_h: 0,
            annotations: true,
            transparent: false,
            format: FormatChoice::Png,
            quality: 90,
            paginate: false,
            paper: Paper::A4,
            preview: PreviewCache(None),
            drag_from: None,
            page: None,
        }
    }
}

impl CaptureDraft {
    pub fn format(&self) -> CaptureFormat {
        let layout = if self.paginate { ImagePdfLayout::Paginated(self.paper) } else { ImagePdfLayout::OnePage };
        match self.format {
            FormatChoice::Png => CaptureFormat::Png,
            FormatChoice::Jpeg => CaptureFormat::Jpeg { quality: self.quality },
            FormatChoice::WebpLossless => CaptureFormat::WebP { quality: None },
            FormatChoice::WebpLossy => CaptureFormat::WebP { quality: Some(self.quality) },
            FormatChoice::Tiff => CaptureFormat::Tiff,
            FormatChoice::PdfVector => CaptureFormat::Pdf(PdfOutput::Vector),
            FormatChoice::PdfImage => CaptureFormat::Pdf(PdfOutput::Image(layout)),
        }
    }

    /// The engine's spec for the document's `count` pages, `current` being the page shown.
    pub fn spec(&self, current: usize, count: usize) -> CaptureSpec {
        let pages = match self.scope {
            Scope::Range => self.range.pages(count),
            Scope::Page | Scope::Region => vec![current],
        };
        let resolution = match self.res {
            ResMode::Dpi(d) => Resolution::Dpi(d),
            ResMode::Pixels => Resolution::Pixels { width: self.px_w, height: self.px_h },
        };
        CaptureSpec {
            pages,
            region: if self.scope == Scope::Region { self.region } else { None },
            resolution,
            annotations: self.annotations,
            transparent: self.transparent && self.format().keeps_alpha(),
            format: self.format(),
        }
    }
}

/// Progress of a running capture: tiles done of total, the page being drawn (1-based) of the
/// pages, and the final message once it has finished.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptureProgress {
    pub tiles: (u32, u32),
    pub page: (usize, usize),
    pub done: Option<String>,
}

pub struct CaptureJob {
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<Mutex<CaptureProgress>>,
}

/// An engine message as a sentence: capital first letter, final full stop.
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    let mut out: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

fn danger() -> Color32 {
    Color32::from_rgb(0xC8, 0x2A, 0x2A)
}

/// The dialog body: (export, close).
pub(crate) fn body(ui: &mut egui::Ui, app: &mut PDFKraftApp, t: &Tokens) -> (bool, bool) {
    let Some((i, id)) = app.active_ids() else { return (false, true) };
    let current = app.capture_draft.page.or_else(|| app.views.get(i).map(|v| v.current)).unwrap_or(0);
    let Some(doc) = app.session.get(id) else { return (false, true) };
    let count = doc.info.pages.len();
    let sizes: Vec<(f32, f32)> = doc.info.pages.iter().map(|p| (p.width, p.height)).collect();
    let preview_page =
        if app.capture_draft.scope == Scope::Range { app.capture_draft.range.pages(count).first().copied().unwrap_or(current) } else { current };
    let src = doc.export_source();
    let running = app.capture_job.is_some();

    ui.label(egui::RichText::new(tl!("Capture and Export")).font(theme::semibold(18.0)));
    ui.add_space(6.0);
    let mut export = false;
    let mut close = false;
    ui.horizontal_top(|ui| {
        // ── preview ──
        ui.vertical(|ui| {
            ui.set_width(380.0);
            preview(ui, app, t, id.0, preview_page, &src);
        });
        ui.add_space(12.0);
        // ── settings ──
        ui.vertical(|ui| {
            ui.set_width(400.0);
            let d = &mut app.capture_draft;
            ui.add_enabled_ui(!running, |ui| {
                ui.label(egui::RichText::new(tl!("Capture")).font(theme::semibold(12.5)));
                widgets::radio_value(
                    ui,
                    &mut d.scope,
                    Scope::Page,
                    crate::i18n::fmt(tl!("Current page ({n})"), &[("n", &(current + 1).to_string())]).as_str(),
                );
                ui.horizontal(|ui| {
                    widgets::radio_value(ui, &mut d.scope, Scope::Region, tl!("Selected region"));
                    if d.scope == Scope::Region {
                        let text = match d.region {
                            Some(r) => format!("{:.0}, {:.0} · {:.0} × {:.0} pt", r.x, r.y, r.w, r.h),
                            None => tl!("drag on the preview").to_string(),
                        };
                        ui.label(egui::RichText::new(text).small().color(t.text_faint));
                    }
                });
                widgets::radio_value(ui, &mut d.scope, Scope::Range, tl!("Page range"));
                if d.scope == Scope::Range {
                    d.range.ui(ui, count);
                }
                ui.add_space(6.0);
                ui.label(egui::RichText::new(tl!("Resolution")).font(theme::semibold(12.5)));
                ui.horizontal_wrapped(|ui| {
                    for dpi in capture::DPI_PRESETS {
                        let on = d.res == ResMode::Dpi(dpi);
                        if ui.selectable_label(on, format!("{} dpi", dpi as u32)).clicked() {
                            d.res = ResMode::Dpi(dpi);
                            d.custom_dpi = dpi;
                        }
                    }
                    let custom = matches!(d.res, ResMode::Dpi(x) if !capture::DPI_PRESETS.contains(&x));
                    if ui.selectable_label(custom, tl!("Custom dpi")).clicked() {
                        d.res = ResMode::Dpi(d.custom_dpi);
                    }
                    if ui.selectable_label(d.res == ResMode::Pixels, tl!("Pixel size")).clicked() {
                        d.res = ResMode::Pixels;
                    }
                });
                match d.res {
                    ResMode::Dpi(x) if !capture::DPI_PRESETS.contains(&x) || x != d.custom_dpi => {
                        ui.horizontal(|ui| {
                            ui.label(tl!("Pixels per inch"));
                            if ui.add(egui::DragValue::new(&mut d.custom_dpi).range(capture::MIN_DPI..=capture::MAX_DPI).speed(1.0)).changed() {
                                d.res = ResMode::Dpi(d.custom_dpi);
                            }
                        });
                    }
                    ResMode::Pixels => {
                        ui.horizontal(|ui| {
                            ui.label(tl!("Width"));
                            ui.add(egui::DragValue::new(&mut d.px_w).range(0..=capture::MAX_OUTPUT_SIDE).speed(10.0));
                            ui.label(tl!("Height"));
                            ui.add(egui::DragValue::new(&mut d.px_h).range(0..=capture::MAX_OUTPUT_SIDE).speed(10.0));
                        });
                        ui.label(egui::RichText::new(tl!("0 = follow the other side; the aspect ratio is kept.")).small().color(t.text_faint));
                    }
                    _ => {}
                }
                ui.add_space(6.0);
                ui.label(egui::RichText::new(tl!("Format")).font(theme::semibold(12.5)));
                egui::ComboBox::from_id_salt("capture-format").selected_text(d.format.label()).show_ui(ui, |ui| {
                    for f in FormatChoice::ALL {
                        ui.selectable_value(&mut d.format, f, f.label());
                    }
                });
                if matches!(d.format, FormatChoice::Jpeg | FormatChoice::WebpLossy) {
                    ui.horizontal(|ui| {
                        ui.label(tl!("Quality"));
                        ui.add(egui::Slider::new(&mut d.quality, 10..=100));
                    });
                }
                if d.format == FormatChoice::PdfImage {
                    ui.horizontal(|ui| {
                        widgets::radio_value(ui, &mut d.paginate, false, tl!("One page per capture"));
                        widgets::radio_value(ui, &mut d.paginate, true, tl!("Paginated"));
                        if d.paginate {
                            egui::ComboBox::from_id_salt("capture-paper").selected_text(if d.paper == Paper::A4 { "A4" } else { "Letter" }).show_ui(
                                ui,
                                |ui| {
                                    ui.selectable_value(&mut d.paper, Paper::A4, "A4");
                                    ui.selectable_value(&mut d.paper, Paper::Letter, "Letter");
                                },
                            );
                        }
                    });
                }
                ui.add(widgets::checkbox(&mut d.annotations, tl!("Include comments and markup")));
                if d.format().keeps_alpha() {
                    ui.add(widgets::checkbox(&mut d.transparent, tl!("Transparent background")));
                }
            });
            ui.add_space(8.0);
            // ── what it will produce, before anything is rendered ──
            let spec = app.capture_draft.spec(current, count);
            let format = spec.format;
            let planned = capture::plan(&sizes, &spec);
            let ok = match &planned {
                Ok(p) if format == CaptureFormat::Pdf(PdfOutput::Vector) => {
                    ui.label(crate::i18n::fmt(
                        tl!("Vector PDF, {n} page(s): text, vector art and images kept"),
                        &[("n", &p.images.len().to_string())],
                    ));
                    if spec.region.is_some() {
                        ui.label(
                            egui::RichText::new(tl!("Cropped to the region (page boxes set to it); content outside it is hidden, not removed."))
                                .small()
                                .color(t.text_faint),
                        );
                    }
                    true
                }
                Ok(p) => {
                    let mp = p.total_pixels as f64 / 1e6;
                    ui.label(egui::RichText::new(format!("{} · {:.1} MP", p.summary(), mp)).font(theme::semibold(13.0)));
                    ui.label(
                        egui::RichText::new(match format {
                            CaptureFormat::Pdf(PdfOutput::Image(_)) => {
                                tl!("Rendered natively from the PDF at this resolution; image-based PDF (no selectable text).")
                            }
                            f if f.lossless() => tl!("Rendered natively from the PDF at this resolution; saved without loss."),
                            _ => tl!("Rendered natively from the PDF at this resolution; lossy compression."),
                        })
                        .small()
                        .color(t.text_faint),
                    );
                    true
                }
                Err(CaptureError::EmptyRegion) if spec.region.is_none() => {
                    ui.label(egui::RichText::new(tl!("Drag on the preview to choose the region.")).color(t.text_faint));
                    false
                }
                Err(e) => {
                    ui.label(egui::RichText::new(sentence(&e.to_string())).color(danger()));
                    false
                }
            };
            ui.add_space(8.0);
            if let Some(job) = &app.capture_job {
                let p = job.progress.lock().map(|p| p.clone()).unwrap_or_default();
                let frac = if p.tiles.1 > 0 { p.tiles.0 as f32 / p.tiles.1 as f32 } else { 0.0 };
                ui.add(egui::ProgressBar::new(frac).text(crate::i18n::fmt(
                    tl!("Page {p} of {n} · tile {t} of {tt}"),
                    &[("p", &p.page.0.to_string()), ("n", &p.page.1.to_string()), ("t", &p.tiles.0.to_string()), ("tt", &p.tiles.1.to_string())],
                )));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if running {
                    if widgets::pill_button(ui, tl!("Cancel capture"), false).clicked()
                        && let Some(job) = &app.capture_job
                    {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                } else {
                    if ui.add_enabled_ui(ok, |ui| widgets::pill_button(ui, tl!("Export"), true)).inner.clicked() {
                        export = true;
                    }
                    if widgets::pill_button(ui, tl!("Close"), false).clicked() {
                        close = true;
                    }
                }
            });
        });
    });
    (export, close)
}

/// The page preview: rendered small from the same bytes the capture uses, with the region drawn
/// on it; dragging on it chooses the region.
fn preview(ui: &mut egui::Ui, app: &mut PDFKraftApp, t: &Tokens, doc: u64, page: usize, src: &pdfkraft_engine::export::ExportSource) {
    let Some(&(pw, ph)) = src.sizes.get(page) else { return };
    let d = &mut app.capture_draft;
    let key = (doc, page, d.annotations, d.transparent && d.format().keeps_alpha());
    if d.preview.0.as_ref().map(|(k, _)| *k) != Some(key) {
        let scale = (520.0 / pw.max(ph).max(1.0)).clamp(0.05, 4.0);
        let mut config = src.config.clone();
        config.hide_comments = !key.2;
        config.transparent = key.3;
        let mut r = pdfkraft_render::PageRenderer::new(src.bytes.clone(), config);
        let out = r.render(pdfkraft_render::RenderRequest { page, scale, ..Default::default() });
        if out.error.is_none() && out.width > 0 {
            let image = egui::ColorImage::from_rgba_premultiplied([out.width as usize, out.height as usize], &out.rgba);
            let tex = ui.ctx().load_texture("capture-preview", image, egui::TextureOptions::LINEAR);
            d.preview = PreviewCache(Some((key, tex)));
        }
    }
    let Some((_, tex)) = &d.preview.0 else { return };
    let avail = Vec2::new(380.0, 480.0);
    let k = (avail.x / pw).min(avail.y / ph);
    let size = Vec2::new(pw * k, ph * k);
    let (rect, response) = ui.allocate_exact_size(size, Sense::drag());
    let painter = ui.painter_at(rect);
    // A checkerboard shows transparency.
    if key.3 {
        let cell = 8.0;
        let mut y = rect.top();
        let mut row = 0;
        while y < rect.bottom() {
            let mut x = rect.left() + if row % 2 == 0 { 0.0 } else { cell };
            while x < rect.right() {
                painter.rect_filled(Rect::from_min_size(Pos2::new(x, y), Vec2::splat(cell)).intersect(rect), 0.0, Color32::from_gray(225));
                x += cell * 2.0;
            }
            y += cell;
            row += 1;
        }
    }
    painter.image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    painter.rect_stroke(rect, 0.0, Stroke::new(1.0, t.border), egui::StrokeKind::Outside);
    // Region drag, in fractions of the page.
    let frac = |p: Pos2| Pos2::new(((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0), ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0));
    if d.scope == Scope::Region {
        if response.drag_started()
            && let Some(p) = response.interact_pointer_pos()
        {
            d.drag_from = Some(frac(p));
        }
        if let (Some(a), Some(p)) = (d.drag_from, response.interact_pointer_pos())
            && response.dragged()
        {
            let b = frac(p);
            let (x0, y0, x1, y1) = (a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y));
            if x1 > x0 && y1 > y0 {
                d.region = Some(Region { x: f64::from(x0 * pw), y: f64::from(y0 * ph), w: f64::from((x1 - x0) * pw), h: f64::from((y1 - y0) * ph) });
            }
        }
        if response.drag_stopped() {
            d.drag_from = None;
        }
        if let Some(r) = d.region {
            let to_screen = |x: f64, y: f64| Pos2::new(rect.left() + (x as f32 / pw) * rect.width(), rect.top() + (y as f32 / ph) * rect.height());
            let sel = Rect::from_two_pos(to_screen(r.x, r.y), to_screen(r.x + r.w, r.y + r.h));
            painter.rect_filled(sel, 0.0, t.accent.gamma_multiply(0.12));
            painter.rect_stroke(sel, 0.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Middle);
        }
    }
    ui.label(
        egui::RichText::new(crate::i18n::fmt(
            tl!("Page {n} · {w} × {h} pt"),
            &[("n", &(page + 1).to_string()), ("w", &format!("{pw:.0}")), ("h", &format!("{ph:.0}"))],
        ))
        .small()
        .color(t.text_faint),
    );
}

/// Render, encode and write a capture: one file, or one per page into `folder` when several
/// images go out. Returns the message to show.
#[allow(clippy::too_many_arguments)]
fn run(
    src: pdfkraft_engine::export::ExportSource,
    spec: CaptureSpec,
    plan: capture::CapturePlan,
    vector: Option<Arc<Vec<u8>>>,
    stem: String,
    mut sink: impl FnMut(&str, Vec<u8>) -> Result<String, String>,
    cancel: &AtomicBool,
    progress: &Mutex<CaptureProgress>,
    lang: crate::i18n::Lang,
) -> String {
    crate::i18n::set_current(lang);
    let stopped = |e: String| crate::i18n::fmt(tl!("Capture stopped: {e}"), &[("e", &e)]);
    let ext = spec.format.extension();
    if let Some(pdf) = vector {
        return match sink(&format!("{stem}_capture.pdf"), pdf.to_vec()) {
            Ok(shown) => crate::i18n::fmt(tl!("Saved {f} (vector PDF, text kept)"), &[("f", &shown)]),
            Err(e) => stopped(e),
        };
    }
    let n = plan.images.len();
    let summary = plan.summary();
    // One page's pixels at a time: each raster is written (or added to the image PDF, PNG-encoded)
    // as soon as it is drawn, then dropped.
    let mut pdf = match spec.format {
        CaptureFormat::Pdf(PdfOutput::Image(layout)) => Some(capture::ImagePdfBuilder::new(layout, &stem)),
        _ => None,
    };
    let mut last = String::new();
    for (k, p) in plan.images.iter().enumerate() {
        let report = |done: u32, total: u32| {
            if let Ok(mut s) = progress.lock() {
                s.tiles = (done, total);
                s.page = (k + 1, n);
            }
        };
        let r = match capture::render(&src, p, spec.annotations, spec.transparent, cancel, report) {
            Ok(r) => r,
            Err(CaptureError::Cancelled) if pdf.is_some() || k == 0 => return tl!("Capture cancelled; nothing was saved.").to_string(),
            Err(CaptureError::Cancelled) => {
                return crate::i18n::fmt(
                    tl!("Capture cancelled after {k} of {n} pages; the pages before it were saved."),
                    &[("k", &k.to_string()), ("n", &n.to_string())],
                );
            }
            Err(e) => return stopped(e.to_string()),
        };
        if let Some(pdf) = pdf.as_mut() {
            if let Err(e) = pdf.add(&r) {
                return stopped(e.to_string());
            }
            continue;
        }
        let name = if n == 1 { format!("{stem}_page_{}_capture.{ext}", p.page + 1) } else { format!("{stem}_page_{}.{ext}", p.page + 1) };
        match capture::encode(&r, spec.format).map_err(|e| e.to_string()).and_then(|b| sink(&name, b)) {
            Ok(shown) => last = shown,
            Err(e) => return stopped(e),
        }
    }
    if let Some(pdf) = pdf {
        return match pdf.finish().map_err(|e| e.to_string()).and_then(|b| sink(&format!("{stem}_capture.pdf"), b)) {
            Ok(shown) => crate::i18n::fmt(tl!("Saved {f} (image-based PDF, {s})"), &[("f", &shown), ("s", &summary)]),
            Err(e) => stopped(e),
        };
    }
    crate::i18n::fmt(tl!("Saved {f} ({s}, {fmt})"), &[("f", &last), ("s", &summary), ("fmt", spec.format.label())])
}

impl PDFKraftApp {
    /// Open Capture and Export on page `page` (0-based): the whole page, or `area` (view space,
    /// [x0, y0, x1, y1] in displayed points) as a region, as the page's menu and the selection
    /// bar ask. The rest of the dialog keeps the last choices.
    pub fn open_capture_at(&mut self, page: usize, area: Option<[f32; 4]>) {
        let d = &mut self.capture_draft;
        d.page = Some(page);
        match area {
            Some([x0, y0, x1, y1]) => {
                d.scope = Scope::Region;
                d.region =
                    Some(Region { x: f64::from(x0.min(x1)), y: f64::from(y0.min(y1)), w: f64::from((x1 - x0).abs()), h: f64::from((y1 - y0).abs()) });
            }
            None => d.scope = Scope::Page,
        }
        self.dialog = Some(crate::Dialog::Capture);
    }

    /// Start the capture the dialog describes.
    pub(crate) fn start_capture(&mut self) {
        if self.capture_job.is_some() || !self.commit_form_typing() {
            return;
        }
        let Some((i, id)) = self.active_ids() else { return };
        if !self.may_copy(id) {
            return;
        }
        let current = self.capture_draft.page.or_else(|| self.views.get(i).map(|v| v.current)).unwrap_or(0);
        let Some(doc) = self.session.get(id) else { return };
        let count = doc.info.pages.len();
        let sizes: Vec<(f32, f32)> = doc.info.pages.iter().map(|p| (p.width, p.height)).collect();
        let spec = self.capture_draft.spec(current, count);
        let plan = match capture::plan(&sizes, &spec) {
            Ok(p) => p,
            Err(e) => {
                let msg = sentence(&e.to_string());
                self.capture_last_message = Some(msg.clone());
                self.notify(msg);
                return;
            }
        };
        let src = doc.export_source();
        let stem = std::path::Path::new(&doc.name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "capture".into());
        let vector = if spec.format == CaptureFormat::Pdf(PdfOutput::Vector) {
            match self.session.capture_vector_pdf(id, &spec.pages, spec.region, spec.annotations) {
                Ok(b) => Some(b),
                Err(e) => {
                    self.notify(e.to_string());
                    return;
                }
            }
        } else {
            None
        };
        let job = CaptureJob { cancel: Arc::new(AtomicBool::new(false)), progress: Arc::new(Mutex::new(CaptureProgress::default())) };
        let (cancel, progress) = (job.cancel.clone(), job.progress.clone());
        let several_files = spec.format.is_raster() && !matches!(spec.format, CaptureFormat::Pdf(_)) && plan.images.len() > 1;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let lang = crate::i18n::current();
            let start = move |app: &mut Self, target: std::path::PathBuf, folder: bool, inline: bool| {
                let (c, p) = (cancel.clone(), progress.clone());
                let work = move || {
                    let sink = |name: &str, bytes: Vec<u8>| {
                        let path = if folder { target.join(name) } else { target.clone() };
                        crate::editing::write_atomically(&path.to_string_lossy(), &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
                        Ok(path.display().to_string())
                    };
                    let msg = run(src, spec, plan, vector, stem, sink, &c, &p, lang);
                    if let Ok(mut s) = p.lock() {
                        s.done = Some(msg);
                    }
                };
                if inline {
                    work();
                } else {
                    std::thread::Builder::new().name("leafcog-capture".into()).spawn(work).ok();
                }
                app.capture_job = Some(CaptureJob { cancel, progress });
            };
            match self.capture_out_override.clone() {
                Some(path) => {
                    let path = std::path::PathBuf::from(path);
                    if several_files {
                        let _ = std::fs::create_dir_all(&path);
                    }
                    start(self, path, several_files, self.capture_inline);
                }
                None if several_files => {
                    let dialog = rfd::AsyncFileDialog::new().set_title(tl!("Choose a folder for the captured pages").to_string());
                    self.ask_one(crate::pickers::Ask::Folder(dialog), None, move |app, dir| start(app, dir, true, false));
                }
                None => {
                    let ext = spec_extension(&self.capture_draft);
                    let name = format!(
                        "{}_page_{}_capture.{ext}",
                        self.session.get(id).map(|d| d.name.trim_end_matches(".pdf").to_string()).unwrap_or_default(),
                        current + 1
                    );
                    let dialog = rfd::AsyncFileDialog::new()
                        .set_title(tl!("Save the capture").to_string())
                        .set_file_name(name)
                        .add_filter(ext.to_uppercase(), &[ext]);
                    self.ask_one(crate::pickers::Ask::Save(dialog), None, move |app, path| start(app, path, false, false));
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let msg = run(
                src,
                spec,
                plan,
                vector,
                stem,
                |name, bytes| crate::editing::download(name, &bytes).map(|()| name.to_string()),
                &cancel,
                &progress,
                crate::i18n::current(),
            );
            if let Ok(mut s) = progress.lock() {
                s.done = Some(msg);
            }
            self.capture_job = Some(CaptureJob { cancel, progress });
        }
    }

    /// Show the result of a finished capture and repaint while one runs.
    pub(crate) fn poll_capture(&mut self) {
        let Some(job) = &self.capture_job else { return };
        let done = job.progress.lock().ok().and_then(|p| p.done.clone());
        if let Some(msg) = done {
            self.capture_job = None;
            self.capture_last_message = Some(msg.clone());
            self.notify(msg);
        } else if let Some(ctx) = &self.ctx {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Pages ▸ Import capture as page: ask for captured images (from the Leafcog Capture
    /// extension's handoff folder when it exists) and insert each after the current page.
    pub(crate) fn import_capture_dialog(&mut self) {
        if self.active.is_none() {
            self.notify_tr("Open a document first");
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title(tl!("Import capture as page").to_string())
                .add_filter(tl!("Captured images"), &["png", "jpg", "jpeg", "webp", "tif", "tiff"]);
            if let Some(dir) = capture_handoff_dir() {
                dialog = dialog.set_directory(dir);
            }
            self.ask(crate::pickers::Ask::Files(dialog), None, move |app, paths| {
                let files: Vec<(String, Vec<u8>)> = paths
                    .iter()
                    .filter_map(|p| std::fs::read(p).ok().map(|b| (p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), b)))
                    .collect();
                app.import_captures(files);
            });
        }
    }

    /// Insert captured images as image-based pages after the current page (undoable, one edit each).
    pub fn import_captures(&mut self, files: Vec<(String, Vec<u8>)>) {
        let Some((i, id)) = self.active_ids() else { return };
        let mut at = self.views.get(i).map(|v| v.current + 1).unwrap_or(0);
        for (name, bytes) in files {
            let stem = std::path::Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Capture".into());
            let pdf = capture::decode_master(&bytes, None).and_then(|m| capture::capture_page_pdf(&m, &stem));
            match pdf {
                Ok(pdf) => {
                    let count = self.session.get(id).map_or(0, |d| d.info.pages.len());
                    if self.apply_edit(pdfkraft_engine::Edit::InsertPagesFrom {
                        name: name.clone(),
                        bytes: Arc::new(pdf),
                        pages: None,
                        at: at.min(count),
                        field_conflicts: pdfkraft_engine::FieldConflicts::Rename,
                    }) {
                        self.notify(crate::i18n::fmt(
                            tl!("Imported {name} as image-based page {n}"),
                            &[("name", &name), ("n", &(at.min(count) + 1).to_string())],
                        ));
                        at += 1;
                    }
                }
                Err(e) => self.notify_fmt("Couldn't read {name}: {e}", &[("name", &name), ("e", &e.to_string())]),
            }
        }
    }
}

impl PDFKraftApp {
    /// The control channel's way to set the dialog up and run it (`ui set key=capture_dpi value=600`).
    pub(crate) fn set_capture_option(&mut self, key: &str, value: &str) -> Result<(), String> {
        let num = |v: &str| v.trim().parse::<f64>().map_err(|_| format!("{key}: {v:?} is not a number"));
        let nums = |v: &str| v.split(',').map(num).collect::<Result<Vec<f64>, String>>();
        let d = &mut self.capture_draft;
        match key {
            "capture_scope" => {
                d.scope = match value {
                    "page" => Scope::Page,
                    "region" => Scope::Region,
                    "range" => Scope::Range,
                    _ => return Err(format!("capture_scope: {value:?} (page, region, range)")),
                }
            }
            "capture_region" => match nums(value)?.as_slice() {
                [x, y, w, h] => d.region = Some(Region { x: *x, y: *y, w: *w, h: *h }),
                _ => return Err("capture_region: x,y,width,height".into()),
            },
            "capture_range" => match nums(value)?.as_slice() {
                [a, b] => {
                    d.range.all = false;
                    d.range.from = *a as usize;
                    d.range.to = *b as usize;
                }
                _ => return Err("capture_range: from,to".into()),
            },
            "capture_dpi" => {
                let v = num(value)?;
                d.custom_dpi = v;
                d.res = ResMode::Dpi(v);
            }
            "capture_pixels" => match nums(value)?.as_slice() {
                [w, h] => {
                    d.px_w = *w as u32;
                    d.px_h = *h as u32;
                    d.res = ResMode::Pixels;
                }
                _ => return Err("capture_pixels: width,height".into()),
            },
            "capture_format" => {
                d.format = match value {
                    "png" => FormatChoice::Png,
                    "jpeg" => FormatChoice::Jpeg,
                    "webp" => FormatChoice::WebpLossless,
                    "webp_lossy" => FormatChoice::WebpLossy,
                    "tiff" => FormatChoice::Tiff,
                    "pdf" => FormatChoice::PdfVector,
                    "pdf_image" => FormatChoice::PdfImage,
                    _ => return Err(format!("capture_format: {value:?}")),
                }
            }
            "capture_quality" => d.quality = num(value)?.clamp(1.0, 100.0) as u8,
            "capture_annotations" => d.annotations = value == "true",
            "capture_transparent" => d.transparent = value == "true",
            "capture_paginate" => match value {
                "off" => d.paginate = false,
                "a4" | "letter" => {
                    d.paginate = true;
                    d.paper = if value == "a4" { Paper::A4 } else { Paper::Letter };
                }
                _ => return Err("capture_paginate: off, a4, letter".into()),
            },
            "capture_run" => self.start_capture(),
            _ => return Err(format!("unknown capture option {key:?}")),
        }
        Ok(())
    }
}

fn spec_extension(d: &CaptureDraft) -> &'static str {
    d.format().extension()
}

/// The folder the browser extension hands captures over in: Downloads/Leafcog Captures.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn capture_handoff_dir() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    let dir = std::path::PathBuf::from(home).join("Downloads").join("Leafcog Captures");
    dir.is_dir().then_some(dir)
}
