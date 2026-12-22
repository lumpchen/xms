//! Word, PowerPoint and Excel documents can be saved as PDF.
#![cfg(all(feature = "word-preview", feature = "pptx-preview", feature = "excel-preview"))]

use xms_core::{Library, SearchQuery};

#[test]
fn office_documents_export_to_pdf() {
    for ext in ["docx", "pptx", "xlsx"] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::copy(format!("{}/tests/fixtures/sample.{ext}", env!("CARGO_MANIFEST_DIR")), dir.path().join(format!("s.{ext}"))).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.add_source(dir.path().to_str().unwrap(), &[ext.to_string()]).unwrap();
        lib.scan_all().unwrap();
        let hit = lib.search(&SearchQuery { limit: 5, ..Default::default() }).unwrap().remove(0);

        let out = dir.path().join("out.pdf");
        lib.export_pdf(hit.doc.id, &out).unwrap_or_else(|e| panic!("{ext}: {e}"));
        let pdf = std::fs::read(&out).unwrap();
        assert!(pdf.starts_with(b"%PDF-") && pdf.len() > 1000, "{ext}: {} bytes", pdf.len());

        // the original is never overwritten
        assert!(lib.export_pdf(hit.doc.id, &dir.path().join(format!("s.{ext}"))).is_err());
    }
}
