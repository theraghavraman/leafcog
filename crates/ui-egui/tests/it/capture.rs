//! Capture and Export settings through `set_option`, which the control channel's `ui.set` calls:
//! no key may choose a file to write or read (security audit, Dec 2026).

use pdfkraft_ui_egui::PDFKraftApp;

#[test]
fn the_control_channel_cannot_choose_capture_files() {
    let mut app = PDFKraftApp::new();
    for key in ["capture_out", "capture_inline", "import_capture"] {
        assert!(app.set_option(key, "/tmp/leafcog-should-not-be-touched").is_err(), "{key} is refused");
    }
    assert!(app.capture_out_override.is_none());
    assert!(!app.capture_inline);
    // The other capture settings still work.
    app.set_option("capture_dpi", "300").unwrap();
    app.set_option("capture_format", "png").unwrap();
}

/// Two 200 × 300 pt pages, each saying "Page n".
fn two_pages() -> Vec<u8> {
    let mut objs: Vec<String> = vec!["<< /Type /Catalog /Pages 2 0 R >>".into()];
    objs.push("<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 /MediaBox [0 0 200 300] >>".into());
    objs.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    for i in 0..2 {
        objs.push(format!("<< /Type /Page /Parent 2 0 R /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>", 5 + 2 * i));
        let body = format!("BT /F1 18 Tf 20 150 Td (Page {}) Tj ET", i + 1);
        objs.push(format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()));
    }
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let x = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn reading() -> egui_kittest::Harness<'static, PDFKraftApp> {
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(|_cc| {
        let mut app = PDFKraftApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("two.pdf", None, two_pages()).unwrap();
        app
    });
    crate::support::settle(&mut h);
    h.state_mut().execute("view.read_mode");
    h.run_steps(3);
    assert_eq!(h.state().mode, pdfkraft_ui_egui::Mode::Read);
    h
}

/// Read mode hides the tool bars; the page bar's camera button still opens Capture and Export.
#[test]
fn read_mode_has_a_capture_button() {
    use egui_kittest::kittest::Queryable;
    let mut h = reading();
    h.get_by_label_contains("Capture and Export this page").click();
    h.run_steps(3);
    assert_eq!(h.state().dialog, Some(pdfkraft_ui_egui::Dialog::Capture));
    assert_eq!(h.state().capture_draft.page, None, "the button captures the page being read");
}

/// The page's menu and the selection bar open the dialog on their page and area, and the
/// capture is that area of that page at the chosen resolution.
#[test]
fn capturing_an_area_of_a_page_from_the_reading_view() {
    let mut h = reading();
    let dir = std::env::temp_dir().join(format!("leafcog-capture-at-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("area.png");
    h.state_mut().open_capture_at(1, Some([10.0, 20.0, 110.0, 60.0]));
    h.run_steps(2);
    {
        let app = h.state();
        assert_eq!(app.dialog, Some(pdfkraft_ui_egui::Dialog::Capture));
        assert_eq!(app.capture_draft.page, Some(1));
        assert_eq!(app.capture_draft.scope, pdfkraft_ui_egui::capture_ui::Scope::Region);
    }
    let app = h.state_mut();
    app.capture_out_override = Some(out.to_string_lossy().into_owned());
    app.capture_inline = true;
    app.set_option("capture_format", "png").unwrap();
    app.set_option("capture_dpi", "72").unwrap();
    app.set_option("capture_run", "").unwrap();
    h.run_steps(2);
    let png = std::fs::read(&out).expect("the area was written");
    // 100 × 40 points at 72 dpi.
    assert_eq!(&png[16..24], &[0, 0, 0, 100, 0, 0, 0, 40], "IHDR width and height");
    // Opening it again from the menu or the shortcut is the page being viewed.
    h.state_mut().execute("export.capture");
    assert_eq!(h.state().capture_draft.page, None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The top bar's camera, beside Print, opens it too.
#[test]
fn the_top_bar_has_a_capture_button() {
    use egui_kittest::kittest::Queryable;
    let mut h = reading();
    h.get_by_label_contains("Capture and Export (").click();
    h.run_steps(3);
    assert_eq!(h.state().dialog, Some(pdfkraft_ui_egui::Dialog::Capture));
}
