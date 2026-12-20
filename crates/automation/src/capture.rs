//! Capture and Export tools (Folioscope): `page_capture`, `image_export` and `page_import_capture`.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use pdfkraft_engine::capture::{self, CaptureFormat, CaptureSpec, ImagePdfLayout, Paper, PdfOutput, Region, Resolution};
use serde_json::{Value, json};

use crate::{Args, Automation, Result, ToolError, child, failed, write_atomic};

fn fail(e: capture::CaptureError) -> ToolError {
    failed(e)
}

/// The format arguments shared by `page_capture` and `image_export`.
fn format_of(a: &Args, default_pdf: PdfOutput) -> Result<CaptureFormat> {
    let quality = a.opt_int("quality")?.map(|q| q.clamp(1, 100) as u8);
    let layout = match a.opt_str("layout")?.unwrap_or("one_page") {
        "one_page" => ImagePdfLayout::OnePage,
        "paginated" => ImagePdfLayout::Paginated(match a.opt_str("paper")?.unwrap_or("a4") {
            "a4" => Paper::A4,
            "letter" => Paper::Letter,
            p => return Err(ToolError::InvalidArgs(format!("unknown paper {p:?} (a4, letter)"))),
        }),
        l => return Err(ToolError::InvalidArgs(format!("unknown layout {l:?} (one_page, paginated)"))),
    };
    Ok(match a.opt_str("format")?.unwrap_or("png") {
        "png" => CaptureFormat::Png,
        "jpeg" | "jpg" => CaptureFormat::Jpeg { quality: quality.unwrap_or(90) },
        "webp" => {
            let lossless = a.opt_bool("lossless")?.unwrap_or(quality.is_none());
            CaptureFormat::WebP { quality: if lossless { None } else { Some(quality.unwrap_or(90)) } }
        }
        "tiff" | "tif" => CaptureFormat::Tiff,
        "pdf" => CaptureFormat::Pdf(match a.opt_str("pdf")? {
            None => match default_pdf {
                PdfOutput::Image(_) => PdfOutput::Image(layout),
                PdfOutput::Vector => PdfOutput::Vector,
            },
            Some("vector") => PdfOutput::Vector,
            Some("image") => PdfOutput::Image(layout),
            Some(m) => return Err(ToolError::InvalidArgs(format!("unknown pdf mode {m:?} (vector, image)"))),
        }),
        f => return Err(ToolError::InvalidArgs(format!("unknown format {f:?} (png, jpeg, webp, tiff, pdf)"))),
    })
}

fn image_info(path: &str, bytes: &[u8], width: u32, height: u32, dpi: f64, format: CaptureFormat) -> Value {
    json!({ "path": path, "bytes": bytes.len(), "width": width, "height": height, "dpi": (dpi * 100.0).round() / 100.0, "format": format.label(), "lossless": format.lossless() })
}

impl Automation {
    pub(crate) fn page_capture(&mut self, a: &Args) -> Result<Value> {
        let doc = self.doc_to_copy(a)?;
        let id = doc.id;
        let pages = match a.opt_ints("pages")? {
            Some(_) => self.pages(a, "pages")?,
            None => vec![0],
        };
        let region = match a.opt_nums("region")? {
            None => None,
            Some(v) if v.len() == 4 => Some(Region { x: v[0], y: v[1], w: v[2], h: v[3] }),
            Some(_) => return Err(ToolError::InvalidArgs("region must be [x, y, width, height]".into())),
        };
        let resolution = match (a.opt_int("width")?, a.opt_int("height")?) {
            (None, None) => Resolution::Dpi(a.opt_num("dpi")?.unwrap_or(300.0)),
            (w, h) => {
                let px = |v: Option<i64>| u32::try_from(v.unwrap_or(0).max(0)).unwrap_or(u32::MAX);
                Resolution::Pixels { width: px(w), height: px(h) }
            }
        };
        let format = format_of(a, PdfOutput::Vector)?;
        let spec = CaptureSpec {
            pages: pages.clone(),
            region,
            resolution,
            annotations: a.opt_bool("annotations")?.unwrap_or(true),
            transparent: a.opt_bool("transparent")?.unwrap_or(false),
            format,
        };
        let doc = self.doc(a)?;
        let sizes: Vec<(f32, f32)> = doc.info.pages.iter().map(|p| (p.width, p.height)).collect();
        let plan = capture::plan(&sizes, &spec).map_err(fail)?;
        let planned: Vec<Value> = plan
            .images
            .iter()
            .map(|p| json!({ "page": p.page + 1, "width": p.width, "height": p.height, "dpi": (p.dpi * 100.0).round() / 100.0, "tiles": p.tiles, "area": [p.area.x, p.area.y, p.area.w, p.area.h] }))
            .collect();
        let mut out = json!({ "plan": planned, "total_pixels": plan.total_pixels, "summary": plan.summary(), "format": format.label(), "lossless": format.lossless() });
        if a.opt_bool("plan_only")?.unwrap_or(false) {
            return Ok(out);
        }
        let target = self.resolve(a.str("out")?, true)?;
        let stem = std::path::Path::new(&doc.name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "capture".into());
        let src = doc.export_source();
        let cancel = AtomicBool::new(false);
        if format == CaptureFormat::Pdf(PdfOutput::Vector) {
            let bytes = self.session.capture_vector_pdf(id, &pages, region, spec.annotations).map_err(fail)?;
            write_atomic(&target, &bytes)?;
            out["files"] = json!([{ "path": target.to_string_lossy(), "bytes": bytes.len(), "pages": pages.len(), "format": format.label() }]);
            return Ok(out);
        }
        // One page's pixels at a time: each raster is encoded and written (or added to the image
        // PDF, PNG-encoded) as soon as it is drawn, then dropped.
        let draw = |p: &capture::PlannedImage| capture::render(&src, p, spec.annotations, spec.transparent, &cancel, |_, _| {}).map_err(fail);
        let mut files = Vec::new();
        if let CaptureFormat::Pdf(PdfOutput::Image(layout)) = format {
            let mut pdf = capture::ImagePdfBuilder::new(layout, &stem);
            for p in &plan.images {
                pdf.add(&draw(p)?).map_err(fail)?;
            }
            let bytes = pdf.finish().map_err(fail)?;
            write_atomic(&target, &bytes)?;
            files.push(json!({ "path": target.to_string_lossy(), "bytes": bytes.len(), "format": format.label(), "image_based": true }));
        } else if let [p] = plan.images.as_slice()
            && !target.is_dir()
        {
            let r = draw(p)?;
            let bytes = capture::encode(&r, format).map_err(fail)?;
            write_atomic(&target, &bytes)?;
            files.push(image_info(&target.to_string_lossy(), &bytes, r.width, r.height, r.dpi, format));
        } else {
            std::fs::create_dir_all(&target).map_err(|e| failed(format!("{}: {e}", target.display())))?;
            for p in &plan.images {
                let r = draw(p)?;
                let bytes = capture::encode(&r, format).map_err(fail)?;
                let path = child(&target, &format!("{stem}_page_{}.{}", p.page + 1, format.extension()));
                write_atomic(&path, &bytes)?;
                files.push(image_info(&path.to_string_lossy(), &bytes, r.width, r.height, r.dpi, format));
            }
        }
        out["files"] = json!(files);
        Ok(out)
    }

    pub(crate) fn image_export(&mut self, a: &Args) -> Result<Value> {
        let path = self.resolve(a.str("path")?, false)?;
        let bytes = crate::read_input(&path)?;
        let master = capture::decode_master(&bytes, a.opt_num("dpi")?).map_err(fail)?;
        let src = &master.raster;
        let size = match (a.opt_num("scale")?, a.opt_int("width")?, a.opt_int("height")?) {
            (Some(k), _, _) if k > 0.0 => {
                Some(((f64::from(src.width) * k).round().max(1.0) as u32, (f64::from(src.height) * k).round().max(1.0) as u32))
            }
            (_, Some(w), _) if w > 0 => {
                let w = u32::try_from(w).unwrap_or(u32::MAX);
                Some((w, (f64::from(src.height) * f64::from(w) / f64::from(src.width.max(1))).round().max(1.0) as u32))
            }
            (_, _, Some(h)) if h > 0 => {
                let h = u32::try_from(h).unwrap_or(u32::MAX);
                Some(((f64::from(src.width) * f64::from(h) / f64::from(src.height.max(1))).round().max(1.0) as u32, h))
            }
            _ => None,
        };
        let format = format_of(a, PdfOutput::Image(ImagePdfLayout::OnePage))?;
        if format == CaptureFormat::Pdf(PdfOutput::Vector) {
            return Err(ToolError::InvalidArgs("a captured image has no text or vectors to keep: use pdf=image".into()));
        }
        let (raster, scaling) = capture::resize_master(&master, size).map_err(fail)?;
        let target = self.resolve(a.str("out")?, true)?;
        let out_bytes = match format {
            CaptureFormat::Pdf(PdfOutput::Image(layout)) => {
                let title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Capture".into());
                capture::image_pdf(std::slice::from_ref(&raster), layout, &title).map_err(fail)?
            }
            f => capture::encode(&raster, f).map_err(fail)?,
        };
        write_atomic(&target, &out_bytes)?;
        Ok(json!({
            "source": { "width": src.width, "height": src.height, "dpi": src.dpi, "format": master.source_format },
            "output": image_info(&target.to_string_lossy(), &out_bytes, raster.width, raster.height, raster.dpi, format),
            "scaling": format!("{scaling:?}").to_lowercase(),
            "scaling_label": scaling.label(),
            "image_based": matches!(format, CaptureFormat::Pdf(_)),
        }))
    }

    pub(crate) fn page_import_capture(&mut self, a: &Args) -> Result<Value> {
        let path = self.resolve(a.str("path")?, false)?;
        let bytes = crate::read_input(&path)?;
        let n = self.doc(a)?.info.pages.len();
        let at = self.opt_position(a, "at")?.unwrap_or(n);
        let master = capture::decode_master(&bytes, a.opt_num("dpi")?).map_err(fail)?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Capture.png".into());
        let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Capture".into());
        let pdf = capture::capture_page_pdf(&master, &stem).map_err(fail)?;
        let mut out = self.apply(
            a,
            pdfkraft_engine::Edit::InsertPagesFrom {
                name,
                bytes: Arc::new(pdf),
                pages: None,
                at,
                field_conflicts: pdfkraft_organize::FieldConflicts::Rename,
            },
        )?;
        let r = &master.raster;
        out["inserted"] = json!({ "page": at + 1, "width_px": r.width, "height_px": r.height, "dpi": r.dpi, "width_pt": f64::from(r.width) * 72.0 / r.dpi, "height_pt": f64::from(r.height) * 72.0 / r.dpi, "image_based": true });
        Ok(out)
    }
}
