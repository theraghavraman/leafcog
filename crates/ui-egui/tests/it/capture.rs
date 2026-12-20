//! Capture and Export settings through `set_option`, which the control channel's `ui.set` calls:
//! no key may choose a file to write or read (security audit, Dec 2026).

use pdfkraft_ui_egui::PDFKraftApp;

#[test]
fn the_control_channel_cannot_choose_capture_files() {
    let mut app = PDFKraftApp::new();
    for key in ["capture_out", "capture_inline", "import_capture"] {
        assert!(app.set_option(key, "/tmp/folioscope-should-not-be-touched").is_err(), "{key} is refused");
    }
    assert!(app.capture_out_override.is_none());
    assert!(!app.capture_inline);
    // The other capture settings still work.
    app.set_option("capture_dpi", "300").unwrap();
    app.set_option("capture_format", "png").unwrap();
}
