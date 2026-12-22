pub mod ocr;
#[cfg(feature = "paddle-ocr")]
pub mod paddle;
mod craft;
mod office;

use std::path::Path;

use anyhow::Result;

use ocr::OcrConfig;

/// Cap per-document indexed text so one huge log can't bloat the index.
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Default, Clone)]
pub struct Extracted {
    pub title: Option<String>,
    pub author: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub pages: Option<i64>,
    pub text: String,
    pub status: &'static str,
}

pub fn extract(path: &Path, ext: &str, ocr: &OcrConfig) -> Result<Extracted> {
    let mut ex = match ext {
        "txt" | "md" | "csv" | "log" | "json" => Extracted {
            text: decode_text(&std::fs::read(path)?),
            status: "ok",
            ..Default::default()
        },
        "docx" | "xlsx" | "pptx" => ok(office::extract_ooxml(path, ext)?),
        "odt" | "ods" | "odp" => ok(office::extract_odf(path)?),
        "pdf" => extract_pdf(path, ocr),
        "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" => extract_image(path, ocr),
        // legacy binary Office (doc/xls/ppt) etc.: collected, metadata only
        _ => Extracted { status: "unsupported", ..Default::default() },
    };
    if ex.text.len() > MAX_TEXT_BYTES {
        let mut cut = MAX_TEXT_BYTES;
        while !ex.text.is_char_boundary(cut) {
            cut -= 1;
        }
        ex.text.truncate(cut);
    }
    Ok(ex)
}

fn ok(mut e: Extracted) -> Extracted {
    e.status = "ok";
    e
}

/// Bytes of Word/Excel body XML read when a big file is indexed partially (the default `ooxml_head_mb`).
const DEFAULT_OOXML_HEAD_BYTES: u64 = 8 * 1024 * 1024;

/// The text of the first `pages` pages (and the page count and metadata) of a PDF or PowerPoint file that is too
/// big to read whole: a hit is searchable there, the rest of the file only by name. Status `partial`.
pub fn extract_partial(path: &Path, ext: &str, pages: usize) -> Result<Extracted> {
    extract_partial_with(path, ext, pages, DEFAULT_OOXML_HEAD_BYTES)
}

/// Like [`extract_partial`], with the number of bytes of docx/xlsx body XML to read.
pub fn extract_partial_with(path: &Path, ext: &str, pages: usize, ooxml_head_bytes: u64) -> Result<Extracted> {
    let mut ex = match ext {
        "pdf" => craft_pdf(path, Some(pages)).map_err(|e| anyhow::anyhow!(if e == PdfFail::NeedsPassword { "the PDF is protected by a password" } else { "PdfCraft could not open the file" }))?.0,
        "pptx" => office::extract_pptx_partial(path, pages)?,
        "docx" | "xlsx" => office::extract_ooxml_partial(path, ext, ooxml_head_bytes)?,
        _ => return Err(anyhow::anyhow!("no partial reading of .{ext}")),
    };
    ex.status = "partial";
    if ex.text.len() > MAX_TEXT_BYTES {
        let mut cut = MAX_TEXT_BYTES;
        while !ex.text.is_char_boundary(cut) {
            cut -= 1;
        }
        ex.text.truncate(cut);
    }
    Ok(ex)
}

fn extract_pdf(path: &Path, ocr: &OcrConfig) -> Extracted {
    // PdfCraft reads the text layer: reading order, page by page, a form feed between pages so a hit can be traced
    // back to its page (search turns the number of form feeds before a hit into the page).
    let (mut ex, whole) = match craft_pdf(path, None) {
        Ok(r) => r,
        // needs a password the user has not given: searchable by name only until the file is unlocked
        Err(PdfFail::NeedsPassword) => return Extracted { status: "protected", ..Default::default() },
        Err(PdfFail::Other) => return Extracted { status: "error", ..Default::default() },
    };
    if whole.replace('\u{c}', "").trim().chars().count() >= 20 {
        ex.text = whole;
        ex.status = "ok";
        return ex;
    }
    // little or no text layer = a scanned PDF: render the pages and OCR them, when an OCR engine is there.
    match ocr_pdf(path, ocr) {
        Some(t) => {
            ex.text = t;
            ex.status = "ok";
        }
        None => ex.status = "needs_ocr",
    }
    ex
}

/// Why PdfCraft could not read a PDF.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PdfFail {
    NeedsPassword,
    Other,
}

/// PdfCraft's reading of a PDF: its information (title, author, dates, page count) and the text of the first
/// `limit` pages (all of them for `None`), a form feed between pages. A file unlocked in this run (see `unlock`)
/// is read from its plain copy.
#[cfg(feature = "pdf-edit")]
fn craft_pdf(path: &Path, limit: Option<usize>) -> std::result::Result<(Extracted, String), PdfFail> {
    use pdfcraft_engine as eng;
    std::panic::catch_unwind(|| {
        let bytes = crate::unlock::bytes_or_read(path).map_err(|_| PdfFail::Other)?;
        let mut s = eng::Session::new();
        let id = s.open("document.pdf", None, std::sync::Arc::new(bytes), None).map_err(|e| {
            if e.to_string().contains("protected by a password") {
                PdfFail::NeedsPassword
            } else {
                PdfFail::Other
            }
        })?;
        let doc = s.get(id).ok_or(PdfFail::Other)?;
        let n = doc.info.pages.len();
        if n == 0 {
            return Err(PdfFail::Other);
        }
        let get = |k: &str| doc.info_value(k).filter(|v| !v.trim().is_empty());
        let mut ex = Extracted {
            pages: Some(n as i64),
            title: get("Title"),
            author: get("Author"),
            created: get("CreationDate"),
            modified: get("ModDate"),
            ..Default::default()
        };
        let mut pages = eng::export::Exporter::new(doc);
        let text: Vec<String> = (0..n.min(limit.unwrap_or(n))).map(|p| pages.text(p).map(|t| t.trim_end().to_string()).unwrap_or_default()).collect();
        let text = text.join("\u{c}");
        if limit.is_some() {
            ex.text = text.clone();
        }
        Ok((ex, text))
    })
    .unwrap_or(Err(PdfFail::Other))
}

#[cfg(not(feature = "pdf-edit"))]
fn craft_pdf(_path: &Path, _limit: Option<usize>) -> std::result::Result<(Extracted, String), PdfFail> {
    Err(PdfFail::Other)
}

/// Pages of a scanned PDF read by OCR: at most this many (`XMS_OCR_MAX_PAGES`, default 30).
#[cfg(feature = "pdf-preview")]
fn ocr_page_limit() -> usize {
    std::env::var("XMS_OCR_MAX_PAGES").ok().and_then(|v| v.parse().ok()).unwrap_or(30)
}

/// OCR every page of a scanned PDF (rendered at about 145 dpi), the pages joined with form feeds as
/// a text layer's are so a hit still knows its page. `None` without Tesseract, or when nothing was read.
#[cfg(feature = "pdf-preview")]
fn ocr_pdf(path: &Path, ocr: &OcrConfig) -> Option<String> {
    if !ocr.available() {
        return None;
    }
    let bytes = crate::unlock::bytes_or_read(path).ok()?;
    let mut pages: Vec<String> = vec![];
    crate::preview::pdf::for_each_page_png(&bytes, 2.0, ocr_page_limit(), |i, png| {
        pages.resize(i + 1, String::new());
        if let Ok(t) = ocr.ocr_png(&png) {
            pages[i] = t.trim().to_string();
        }
        true
    })
    .ok()?;
    let read: usize = pages.iter().map(|p| p.chars().filter(|c| !c.is_whitespace()).count()).sum();
    (read >= 5).then(|| pages.join("\u{c}"))
}

#[cfg(not(feature = "pdf-preview"))]
fn ocr_pdf(_path: &Path, _ocr: &OcrConfig) -> Option<String> {
    None
}

fn extract_image(path: &Path, ocr: &OcrConfig) -> Extracted {
    if !ocr.available() {
        return Extracted { status: "ocr_unavailable", ..Default::default() };
    }
    match ocr.ocr_image(path) {
        Ok(text) => Extracted { text, status: "ok", ..Default::default() },
        Err(_) => Extracted { status: "needs_ocr", ..Default::default() },
    }
}

/// UTF-8 (with/without BOM) and UTF-16 BOM, else GBK (common for older Chinese files).
fn decode_text(bytes: &[u8]) -> String {
    if let Some((enc, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc.decode_without_bom_handling(&bytes[bom_len..]).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::GBK.decode_without_bom_handling(bytes).0.into_owned(),
    }
}
