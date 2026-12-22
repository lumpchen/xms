#![cfg(feature = "word-preview")]

use xms_core::preview::docx;

fn fixture() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sample.docx")).unwrap()
}

#[test]
fn renders_docx_page_to_png() {
    let bytes = fixture();
    assert!(docx::page_count(&bytes).unwrap() >= 1);
    let png = docx::render_page_png(&bytes, 0, 1.0).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(png.len() > 2000);
    assert!(docx::render_page_png(&bytes, 99, 1.0).is_err());
    assert!(docx::render_page_png(b"not a docx", 0, 1.0).is_err());
}

#[test]
fn scan_makes_docx_thumbnail_and_keeps_text() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("r.docx"), fixture()).unwrap();
    let mut lib = xms_core::Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["docx".to_string()]).unwrap();
    assert_eq!(lib.scan_source(sid).unwrap().added, 1);
    let d = &lib.list_documents(5, 0).unwrap()[0];
    assert_eq!(d.title.as_deref(), Some("Quarterly Report"));
    assert_eq!(&lib.get_thumbnail(d.id).unwrap().unwrap()[..4], b"\x89PNG");
    let hits = lib.search(&xms_core::SearchQuery { text: "违约责任".into(), limit: 5, ..Default::default() }).unwrap();
    assert_eq!(hits.len(), 1);
}
