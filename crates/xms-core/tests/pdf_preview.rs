#![cfg(feature = "pdf-preview")]

use xms_core::preview::pdf;

fn fixture() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sample.pdf")).unwrap()
}

#[test]
fn renders_pdf_page_to_png() {
    let bytes = fixture();
    let n = pdf::page_count(&bytes).unwrap();
    assert!(n > 1, "expected several pages, got {n}");
    let png = pdf::render_page_png(&bytes, 1, 0.5).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(png.len() > 1500);
    assert!(pdf::render_page_png(&bytes, n, 1.0).is_err());
    assert!(pdf::render_page_png(b"not a pdf", 0, 1.0).is_err());
}

#[test]
fn scan_makes_pdf_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.pdf"), fixture()).unwrap();
    let mut lib = xms_core::Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["pdf".to_string()]).unwrap();
    assert_eq!(lib.scan_source(sid).unwrap().added, 1);
    let d = &lib.list_documents(5, 0).unwrap()[0];
    assert_eq!(&lib.get_thumbnail(d.id).unwrap().unwrap()[..4], b"\x89PNG");
    assert_eq!(&lib.render_preview(d.id, 0, 1.0).unwrap()[..4], b"\x89PNG");
}
