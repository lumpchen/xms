//! `XMS_PDFS=a.pdf;b.pdf cargo test --release --features pdf-edit --test pdf_text_probe -- --ignored --nocapture`
#![cfg(feature = "pdf-edit")]
use xms_core::extract::{extract, ocr::OcrConfig};

#[test]
#[ignore]
fn pdf_text_probe() {
    let Ok(list) = std::env::var("XMS_PDFS") else { return };
    for p in list.split(';') {
        let t = std::time::Instant::now();
        let r = std::panic::catch_unwind(|| extract(std::path::Path::new(p), "pdf", &OcrConfig::disabled()));
        match r {
            Ok(Ok(e)) => println!("{:>5} ms  status={} pages={:?} chars={} | {}\n      {:?}", t.elapsed().as_millis(), e.status, e.pages, e.text.len(), p, e.text.chars().take(70).collect::<String>()),
            Ok(Err(e)) => println!("ERR {e} | {p}"),
            Err(_) => println!("PANIC | {p}"),
        }
    }
}
