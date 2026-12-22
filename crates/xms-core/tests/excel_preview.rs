#![cfg(feature = "excel-preview")]

use xms_core::preview::xlsx;

fn fixture() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sample.xlsx")).unwrap()
}

#[test]
fn renders_xlsx_page_to_png() {
    let bytes = fixture();
    assert!(xlsx::page_count(&bytes, "xlsx").unwrap() >= 1);
    let png = xlsx::render_page_png(&bytes, "xlsx", 0, 1.0).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(xlsx::render_page_png(&bytes, "xlsx", 99, 1.0).is_err());
    assert!(xlsx::render_page_png(b"not a workbook", "xlsx", 0, 1.0).is_err());
}

#[test]
fn scan_makes_xlsx_thumbnail_and_keeps_text() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("b.xlsx"), fixture()).unwrap();
    let mut lib = xms_core::Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["xlsx".to_string()]).unwrap();
    assert_eq!(lib.scan_source(sid).unwrap().added, 1);
    let d = &lib.list_documents(5, 0).unwrap()[0];
    assert_eq!(&lib.get_thumbnail(d.id).unwrap().unwrap()[..4], b"\x89PNG");
    let hits = lib.search(&xms_core::SearchQuery { text: "预算合计".into(), limit: 5, ..Default::default() }).unwrap();
    assert_eq!(hits.len(), 1);
}
