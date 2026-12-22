use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::Result;
use quick_xml::events::Event;
use quick_xml::Reader;
use zip::ZipArchive;

use super::Extracted;

fn read_entry(zip: &mut ZipArchive<File>, name: &str) -> Option<Vec<u8>> {
    let mut f = zip.by_name(name).ok()?;
    let mut v = Vec::new();
    f.read_to_end(&mut v).ok()?;
    Some(v)
}

/// Collect character data. If `text_tags` is Some, only text nested inside one of
/// those elements is kept; a newline is emitted when any `para_tags` element closes.
fn xml_text(xml: &[u8], text_tags: Option<&[&[u8]]>, para_tags: &[&[u8]]) -> String {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut out = String::new();
    let mut depth = 0usize;
    let counts = |name: &[u8]| text_tags.map_or(true, |t| t.contains(&name));
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                if counts(e.name().into_inner()) {
                    depth += 1;
                }
            }
            Ok(Event::End(e)) => {
                let n = e.name().into_inner();
                if counts(n) && depth > 0 {
                    depth -= 1;
                }
                if para_tags.contains(&n) {
                    out.push('\n');
                }
            }
            Ok(Event::Text(t)) => {
                if depth > 0 {
                    if let Ok(s) = t.unescape() {
                        out.push_str(&s);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

fn field(xml: &[u8], tag: &[u8]) -> Option<String> {
    let s = xml_text(xml, Some(&[tag]), &[]).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn slide_no(name: &str) -> u32 {
    name.trim_start_matches("ppt/slides/slide").trim_end_matches(".xml").parse().unwrap_or(0)
}

pub fn extract_ooxml(path: &Path, ext: &str) -> Result<Extracted> {
    let mut zip = ZipArchive::new(File::open(path)?)?;
    let mut ex = Extracted::default();

    if let Some(core) = read_entry(&mut zip, "docProps/core.xml") {
        ex.title = field(&core, b"dc:title");
        ex.author = field(&core, b"dc:creator");
        ex.created = field(&core, b"dcterms:created");
        ex.modified = field(&core, b"dcterms:modified");
    }

    match ext {
        "docx" => {
            if let Some(xml) = read_entry(&mut zip, "word/document.xml") {
                ex.text = xml_text(&xml, Some(&[b"w:t"]), &[b"w:p"]);
            }
            #[cfg(feature = "word-preview")]
            if let Some((t, pages)) = std::fs::read(path).ok().and_then(|b| super::craft::word::text(&b)) {
                ex.text = t;
                ex.pages = Some(pages as i64);
            }
            // Word's saved page count is only a fallback: the pages marked in the text must match the laid-out
            // pages the preview shows, and a newer layout may differ from the count Word wrote.
            if ex.pages.is_none() {
                if let Some(app) = read_entry(&mut zip, "docProps/app.xml") {
                    ex.pages = field(&app, b"Pages").and_then(|p| p.parse().ok());
                }
            }
        }
        "xlsx" => {
            if let Some(xml) = read_entry(&mut zip, "xl/sharedStrings.xml") {
                ex.text = xml_text(&xml, Some(&[b"t"]), &[b"si"]);
            }
            #[cfg(feature = "excel-preview")]
            if let Some((t, sheets)) = std::fs::read(path).ok().and_then(|b| super::craft::sheet::text(&b, "xlsx")) {
                ex.text = t;
                // the "pages" of a workbook are its sheets
                ex.pages = Some(sheets as i64);
            }
        }
        "pptx" => {
            let mut slides: Vec<String> = zip
                .file_names()
                .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
                .map(String::from)
                .collect();
            slides.sort_by_key(|n| slide_no(n));
            ex.pages = Some(slides.len() as i64);
            #[cfg(feature = "pptx-preview")]
            let crafted = std::fs::read(path).ok().and_then(|b| super::craft::deck::text(&b));
            #[cfg(not(feature = "pptx-preview"))]
            let crafted: Option<(String, usize)> = None;
            // a form feed between slides, so a hit can be traced to its slide
            let texts: Vec<String> = slides
                .iter()
                .map(|name| read_entry(&mut zip, name).map(|xml| xml_text(&xml, Some(&[b"a:t"]), &[b"a:p"])).unwrap_or_default())
                .collect();
            ex.text = texts.join("\u{c}");
            if let Some((t, n)) = crafted {
                ex.text = t;
                ex.pages = Some(n as i64);
            }
        }
        _ => {}
    }
    Ok(ex)
}

/// The first `max_slides` slides of a PowerPoint file, read straight from the zip (the rest of a huge deck, with its
/// pictures, is never loaded): metadata, the slide count and those slides' text, a form feed between slides.
pub fn extract_pptx_partial(path: &Path, max_slides: usize) -> Result<Extracted> {
    let mut zip = ZipArchive::new(File::open(path)?)?;
    let mut ex = Extracted::default();
    if let Some(core) = read_entry(&mut zip, "docProps/core.xml") {
        ex.title = field(&core, b"dc:title");
        ex.author = field(&core, b"dc:creator");
        ex.created = field(&core, b"dcterms:created");
        ex.modified = field(&core, b"dcterms:modified");
    }
    let mut slides: Vec<String> = zip.file_names().filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml")).map(String::from).collect();
    slides.sort_by_key(|n| slide_no(n));
    ex.pages = Some(slides.len() as i64);
    let texts: Vec<String> = slides
        .iter()
        .take(max_slides)
        .map(|name| read_entry(&mut zip, name).map(|xml| xml_text(&xml, Some(&[b"a:t"]), &[b"a:p"])).unwrap_or_default())
        .collect();
    ex.text = texts.join("\u{c}");
    Ok(ex)
}

/// The beginning of a Word or Excel file too big to read whole: its metadata, and the text from the first few
/// megabytes of the body (a truncated XML is read as far as it goes). Pages are not known without laying the
/// document out, so the page count is the sheet count for a workbook and unknown for a document.
pub fn extract_ooxml_partial(path: &Path, ext: &str, head_bytes: u64) -> Result<Extracted> {
    let mut zip = ZipArchive::new(File::open(path)?)?;
    let mut ex = Extracted::default();
    if let Some(core) = read_entry(&mut zip, "docProps/core.xml") {
        ex.title = field(&core, b"dc:title");
        ex.author = field(&core, b"dc:creator");
        ex.created = field(&core, b"dcterms:created");
        ex.modified = field(&core, b"dcterms:modified");
    }
    let head = |zip: &mut ZipArchive<File>, name: &str| -> Option<Vec<u8>> {
        let f = zip.by_name(name).ok()?;
        let mut v = Vec::new();
        f.take(head_bytes).read_to_end(&mut v).ok()?;
        Some(v)
    };
    match ext {
        "docx" => {
            if let Some(xml) = head(&mut zip, "word/document.xml") {
                ex.text = xml_text(&xml, Some(&[b"w:t"]), &[b"w:p"]);
            }
        }
        "xlsx" => {
            if let Some(xml) = head(&mut zip, "xl/sharedStrings.xml") {
                ex.text = xml_text(&xml, Some(&[b"t"]), &[b"si"]);
            }
            ex.pages = Some(zip.file_names().filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml")).count() as i64);
        }
        _ => return Err(anyhow::anyhow!("no partial reading of .{ext}")),
    }
    Ok(ex)
}

/// OpenDocument (odt / ods / odp).
pub fn extract_odf(path: &Path) -> Result<Extracted> {
    let mut zip = ZipArchive::new(File::open(path)?)?;
    let mut ex = Extracted::default();
    if let Some(meta) = read_entry(&mut zip, "meta.xml") {
        ex.title = field(&meta, b"dc:title");
        ex.author = field(&meta, b"meta:initial-creator").or_else(|| field(&meta, b"dc:creator"));
        ex.created = field(&meta, b"meta:creation-date");
        ex.modified = field(&meta, b"dc:date");
    }
    if let Some(xml) = read_entry(&mut zip, "content.xml") {
        ex.text = xml_text(&xml, None, &[b"text:p", b"text:h"]);
    }
    Ok(ex)
}
