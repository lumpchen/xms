#![cfg(feature = "pdf-edit")]
use xms_core::ai_edit::WatermarkPlan;
use xms_core::pdf_edit::{copy_path, watermark_copy, EditSession};

fn sample(dir: &std::path::Path) -> std::path::PathBuf {
    let p = dir.join("report.pdf");
    std::fs::copy("tests/fixtures/sample.pdf", &p).unwrap();
    p
}

#[test]
fn the_copy_is_next_to_the_original_which_is_left_alone() {
    let d = tempfile::tempdir().unwrap();
    let src = sample(d.path());
    let before = std::fs::read(&src).unwrap();
    let plan = WatermarkPlan { text: "CONFIDENTIAL".into(), ..Default::default() };
    let out = watermark_copy(&src, &plan).unwrap();
    assert_eq!(out, d.path().join("report.watermarked.pdf"));
    assert_eq!(std::fs::read(&src).unwrap(), before, "the original must not change");
    let (a, b) = (std::fs::read(&out).unwrap(), before);
    assert!(a.starts_with(b"%PDF") && a != b);
    // the copy opens, with every page
    let n = EditSession::open(1, &src.to_string_lossy()).unwrap().page_count().unwrap();
    assert_eq!(EditSession::open(2, &out.to_string_lossy()).unwrap().page_count().unwrap(), n);
    // a second copy does not replace the first
    let again = watermark_copy(&src, &plan).unwrap();
    assert_eq!(again, d.path().join("report.watermarked-2.pdf"));
    assert!(out.exists() && again.exists());
}

#[test]
fn text_the_pdf_fonts_cannot_draw_is_refused_before_anything_is_written() {
    let d = tempfile::tempdir().unwrap();
    let src = sample(d.path());
    let e = watermark_copy(&src, &WatermarkPlan { text: "机密".into(), ..Default::default() }).unwrap_err().to_string();
    assert!(e.contains("西文字符"), "{e}");
    assert!(!copy_path(&src, "watermarked").exists());
    assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
}
