#![cfg(feature = "pdf-preview")]

use lopdf::{dictionary, Document, Object, Stream};
use xms_core::extract::{extract, ocr::OcrConfig};

/// A PDF of blank pages: nothing to extract as text, as a scan before OCR.
fn blank_pdf(path: &std::path::Path, pages: usize) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut kids = vec![];
    for _ in 0..pages {
        let content = doc.add_object(Stream::new(dictionary! {}, vec![]));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
        });
        kids.push(Object::from(page));
    }
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => pages as i64 }));
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    doc.save(path).unwrap();
}

/// A stand-in for Tesseract that prints a fixed line, so the wiring (render, hand over, join) is tested without it.
#[cfg(windows)]
fn fake_tesseract(dir: &std::path::Path) -> std::path::PathBuf {
    let p = dir.join("tesseract.bat");
    std::fs::write(&p, "@echo off\r\necho scanned invoice text\r\n").unwrap();
    p
}

#[cfg(unix)]
fn fake_tesseract(dir: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("tesseract");
    std::fs::write(&p, "#!/bin/sh\necho scanned invoice text\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}
#[test]
fn a_scanned_pdf_is_read_by_ocr_page_by_page() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("scan.pdf");
    blank_pdf(&pdf, 2);
    let ocr = OcrConfig { tesseract: Some(fake_tesseract(dir.path())), langs: "eng".into(), paddle: false };
    let ex = extract(&pdf, "pdf", &ocr).unwrap();
    assert_eq!(ex.status, "ok");
    assert_eq!(ex.pages, Some(2));
    let pages: Vec<&str> = ex.text.split('\u{c}').collect();
    assert_eq!(pages.len(), 2, "one text per page: {:?}", ex.text);
    assert!(pages.iter().all(|p| p.contains("scanned invoice text")));
}

#[test]
fn without_tesseract_a_scanned_pdf_still_needs_ocr() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("scan.pdf");
    blank_pdf(&pdf, 1);
    let ex = extract(&pdf, "pdf", &OcrConfig::disabled()).unwrap();
    assert_eq!(ex.status, "needs_ocr");
    assert!(ex.text.is_empty());
}
