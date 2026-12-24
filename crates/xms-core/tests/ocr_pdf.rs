#![cfg(feature = "pdf-preview")]

use std::io::Write;
use xms_core::extract::{extract, ocr::OcrConfig};

/// A minimal PDF of blank pages written by hand (no PDF writing dependency):
/// nothing to extract as text, as a scan before OCR.
fn blank_pdf(path: &std::path::Path, pages: usize) {
    let mut out: Vec<u8> = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let n_objs = 2 + pages * 2;
    let mut offsets = vec![0usize; n_objs + 1];
    let mut add = |num: usize, body: &str| {
        offsets[num] = out.len();
        write!(out, "{num} 0 obj\n{body}\nendobj\n").unwrap();
    };
    add(1, "<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 3 + i * 2)).collect();
    add(2, &format!("<< /Type /Pages /Kids [{}] /Count {pages} >>", kids.join(" ")));
    for i in 0..pages {
        let page = 3 + i * 2;
        let content = 4 + i * 2;
        add(page, &format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents {content} 0 R >>"));
        add(content, "<< /Length 0 >>\nstream\n\nendstream");
    }
    let xref_at = out.len();
    write!(out, "xref\n0 {}\n0000000000 65535 f \n", n_objs + 1).unwrap();
    for off in offsets.iter().skip(1) {
        write!(out, "{off:010} 00000 n \n").unwrap();
    }
    write!(out, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_at}\n%%EOF\n", n_objs + 1).unwrap();
    std::fs::write(path, out).unwrap();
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
