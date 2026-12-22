#![cfg(feature = "pptx-preview")]

use xms_core::preview::pptx;

#[test]
fn renders_real_pptx_slide_to_png() {
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sample.pptx")).unwrap();
    let n = pptx::slide_count(&bytes).unwrap();
    assert!(n > 1, "expected several slides, got {n}");
    let png = pptx::render_slide_png(&bytes, 1, 1.0).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(png.len() > 2000);
    assert!(pptx::render_slide_png(&bytes, n, 1.0).is_err());
}

#[test]
fn scan_generates_thumbnail_and_extracts_text() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sample.pptx"),
        dir.path().join("deck.pptx"),
    )
    .unwrap();
    std::fs::write(dir.path().join("a.txt"), "plain").unwrap();

    let mut lib = xms_core::Library::open_in_memory().unwrap();
    let exts = vec!["pptx".to_string(), "txt".to_string()];
    let sid = lib.add_source(dir.path().to_str().unwrap(), &exts).unwrap();
    assert_eq!(lib.scan_source(sid).unwrap().added, 2);

    let docs = lib.list_documents(10, 0).unwrap();
    let deck = docs.iter().find(|d| d.ext == "pptx").unwrap();
    let txt = docs.iter().find(|d| d.ext == "txt").unwrap();
    assert!(deck.pages.unwrap_or(0) > 1);

    let thumb = lib.get_thumbnail(deck.id).unwrap().expect("pptx thumbnail");
    assert_eq!(&thumb[..8], b"\x89PNG\r\n\x1a\n");
    assert!(lib.get_thumbnail(txt.id).unwrap().is_none());

    let page2 = lib.render_preview(deck.id, 1, 0.5).unwrap();
    assert_eq!(&page2[..4], b"\x89PNG");
    assert!(lib.render_preview(txt.id, 0, 1.0).is_err());

    // removing the file drops its thumbnail with the document
    std::fs::remove_file(dir.path().join("deck.pptx")).unwrap();
    lib.scan_source(sid).unwrap();
    assert!(lib.get_thumbnail(deck.id).unwrap().is_none());
}
