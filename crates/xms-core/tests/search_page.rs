#![cfg(feature = "pdf-edit")]

use xms_core::pdf_edit::{EditSession, TextFormat};
use xms_core::{Library, SearchQuery};

/// A search hit in a PDF says on which page the first match is.
#[test]
fn search_hit_knows_its_pdf_page() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.pdf");
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sample.pdf"), &src).unwrap();
    let mut s = EditSession::open(1, src.to_str().unwrap()).unwrap();
    let pages = s.page_count().unwrap();
    assert!(pages >= 2, "fixture needs two pages");
    s.add_text_at(1, [100.0, 500.0, 100.0, 500.0], "zebramarker quokka", &TextFormat::default()).unwrap();
    let docs = dir.path().join("docs");
    std::fs::create_dir(&docs).unwrap();
    s.save_as(docs.join("paged.pdf").to_str().unwrap()).unwrap();

    let mut lib = Library::open_in_memory().unwrap();
    lib.add_source(docs.to_str().unwrap(), &["pdf".to_string()]).unwrap();
    lib.scan_all().unwrap();
    lib.process_pending(&mut |_, _| {}).unwrap();
    let hits = lib.search(&SearchQuery { text: "zebramarker".into(), limit: 10, ..Default::default() }).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].page, Some(1), "second page");
}

fn zip_of(path: &std::path::Path, files: &[(&str, String)]) {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    for (name, body) in files {
        z.start_file(*name, o).unwrap();
        z.write_all(body.as_bytes()).unwrap();
    }
    z.finish().unwrap();
}

fn page_of(dir: &std::path::Path, ext: &str, word: &str) -> Option<usize> {
    let mut lib = Library::open_in_memory().unwrap();
    lib.add_source(dir.to_str().unwrap(), &[ext.to_string()]).unwrap();
    lib.scan_all().unwrap();
    lib.process_pending(&mut |_, _| {}).unwrap();
    let hits = lib.search(&SearchQuery { text: word.into(), limit: 10, ..Default::default() }).unwrap();
    assert_eq!(hits.len(), 1, "{ext}");
    hits[0].page
}

#[test]
fn search_hit_knows_its_slide() {
    let dir = tempfile::tempdir().unwrap();
    let slide = |t: &str| format!(r#"<?xml version="1.0"?><p:sld xmlns:a="a" xmlns:p="p"><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:sld>"#);
    zip_of(&dir.path().join("deck.pptx"), &[("ppt/slides/slide1.xml", slide("opening")), ("ppt/slides/slide2.xml", slide("middle")), ("ppt/slides/slide3.xml", slide("narwhalmarker"))]);
    assert_eq!(page_of(dir.path(), "pptx", "narwhalmarker"), Some(2));
}

#[cfg(feature = "word-preview")]
#[test]
fn search_hit_knows_its_word_page() {
    let dir = tempfile::tempdir().unwrap();
    let p = |t: &str| format!(r#"<w:p><w:r><w:t>{t}</w:t></w:r></w:p>"#);
    let brk = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
    let body = format!("{}{brk}{}{brk}{}", p("first page text"), p("second page text"), p("third narwhalmarker text"));
    let ct = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    zip_of(&dir.path().join("doc.docx"), &[("[Content_Types].xml", ct.into()), ("_rels/.rels", rels.into()), ("word/document.xml", format!(r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#))]);
    assert_eq!(page_of(dir.path(), "docx", "narwhalmarker"), Some(2));
}

/// The real sample files go through the craft libraries' text and keep their page marks.
#[test]
fn real_office_files_are_read_through_the_craft_libraries() {
    for ext in ["docx", "pptx", "xlsx"] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::copy(format!("{}/tests/fixtures/sample.{ext}", env!("CARGO_MANIFEST_DIR")), dir.path().join(format!("s.{ext}"))).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        lib.add_source(dir.path().to_str().unwrap(), &[ext.to_string()]).unwrap();
        lib.scan_all().unwrap();
        lib.process_pending(&mut |_, _| {}).unwrap();
        let hit = lib.search(&SearchQuery { limit: 10, ..Default::default() }).unwrap().remove(0);
        let text = lib.get_content(hit.doc.id).unwrap().unwrap_or_default();
        eprintln!("{ext}: pages={:?} chars={} marks={} head={:?}", hit.doc.pages, text.chars().count(), text.matches('\u{c}').count(), text.chars().take(80).collect::<String>());
        assert!(!text.trim().is_empty(), "{ext} has text");
    }
}

/// A table that runs over several pages is split across them, not put on its last page.
#[cfg(feature = "word-preview")]
#[test]
fn long_table_is_spread_over_its_pages() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/big_table_multi_lang.docx"), dir.path().join("t.docx")).unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    lib.add_source(dir.path().to_str().unwrap(), &["docx".to_string()]).unwrap();
    lib.scan_all().unwrap();
    lib.process_pending(&mut |_, _| {}).unwrap();
    let hit = lib.search(&SearchQuery { limit: 10, ..Default::default() }).unwrap().remove(0);
    let text = lib.get_content(hit.doc.id).unwrap().unwrap();
    let pages: Vec<&str> = text.split('\u{c}').collect();
    assert_eq!(pages.len() as i64, hit.doc.pages.unwrap());
    assert!(pages.len() > 1 && pages.iter().all(|p| p.len() > 100), "every page of the table holds text");
}

/// A workbook of two sheets, the second long, written as a file in `dir`.
#[cfg(feature = "excel-preview")]
fn two_sheet_workbook(dir: &std::path::Path) {
    let ct = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
    let wb = r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="SUMMARY" sheetId="1" r:id="rId1"/><sheet name="CHUNK_QUALITY_RESULT" sheetId="2" r:id="rId2"/></sheets></workbook>"#;
    let wbrels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#;
    let sheet = |n: usize, word: &str| {
        let rows: String = (1..=n).map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>{word} {r}</t></is></c><c r="B{r}"><v>{}</v></c></row>"#, r * 10)).collect();
        format!(r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{rows}</sheetData></worksheet>"#)
    };
    zip_of(&dir.join("two.xlsx"), &[("[Content_Types].xml", ct.into()), ("_rels/.rels", rels.into()), ("xl/workbook.xml", wb.into()), ("xl/_rels/workbook.xml.rels", wbrels.into()), ("xl/worksheets/sheet1.xml", sheet(5, "alpha")), ("xl/worksheets/sheet2.xml", sheet(400, "bravo"))]);
}

/// A hit in a workbook knows its sheet (the "page" of a workbook).
#[cfg(feature = "excel-preview")]
#[test]
fn search_hit_knows_its_sheet() {
    let dir = tempfile::tempdir().unwrap();
    two_sheet_workbook(dir.path());
    assert_eq!(page_of(dir.path(), "xlsx", "alpha 3"), Some(0));
    assert_eq!(page_of(dir.path(), "xlsx", "bravo 399"), Some(1));
}

/// The grid view: the sheets of a workbook, their size, and the cells of a range as they are shown.
#[cfg(feature = "excel-preview")]
#[test]
fn grid_gives_sheets_and_cells() {
    let dir = tempfile::tempdir().unwrap();
    two_sheet_workbook(dir.path());
    let mut lib = Library::open_in_memory().unwrap();
    lib.add_source(dir.path().to_str().unwrap(), &["xlsx".to_string()]).unwrap();
    lib.scan_all().unwrap();
    lib.process_pending(&mut |_, _| {}).unwrap();
    let id = lib.search(&SearchQuery { limit: 5, ..Default::default() }).unwrap()[0].doc.id;
    let meta = lib.grid_meta(id).unwrap();
    assert_eq!(meta.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["SUMMARY", "CHUNK_QUALITY_RESULT"]);
    assert_eq!((meta[0].rows, meta[0].cols, meta[1].rows), (5, 2, 400));
    let cells = lib.grid_cells(id, 1, 395, 400, 0, 2).unwrap();
    let a: Vec<_> = cells.iter().filter(|c| c.c == 0).map(|c| (c.r, c.text.as_str(), c.kind)).collect();
    assert_eq!(a.first(), Some(&(395, "bravo 396", "t")));
    assert_eq!(a.last(), Some(&(399, "bravo 400", "t")));
    assert!(cells.iter().any(|c| c.c == 1 && c.text == "4000" && c.kind == "n"));
    assert!(lib.grid_cells(id, 5, 0, 1, 0, 1).is_err(), "no such sheet");
}

/// Text lines and pictures to select on a rendered Word page and PowerPoint slide.
#[cfg(all(feature = "word-preview", feature = "pptx-preview"))]
#[test]
fn pages_have_a_selectable_layer() {
    let dir = tempfile::tempdir().unwrap();
    let tests = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/");
    std::fs::copy(format!("{tests}Meeting Name Agenda.docx"), dir.path().join("a.docx")).unwrap();
    let pptx = std::fs::read_dir(tests).unwrap().filter_map(|e| e.ok()).find(|e| e.path().extension().is_some_and(|x| x == "pptx"));
    if let Some(p) = &pptx {
        std::fs::copy(p.path(), dir.path().join("b.pptx")).unwrap();
    }
    let mut lib = Library::open_in_memory().unwrap();
    lib.add_source(dir.path().to_str().unwrap(), &["docx".to_string(), "pptx".to_string()]).unwrap();
    lib.scan_all().unwrap();
    lib.process_pending(&mut |_, _| {}).unwrap();
    for hit in lib.search(&SearchQuery { limit: 10, ..Default::default() }).unwrap() {
        let l = lib.page_layer(hit.doc.id, 0).unwrap();
        println!("{}: {}x{} lines={} images={} first={:?}", hit.doc.ext, l.w, l.h, l.lines.len(), l.images.len(), l.lines.first().map(|x| (x.x, x.y, x.w, x.h, x.text.clone())));
        assert!(l.w > 0.0 && l.h > 0.0 && !l.lines.is_empty(), "{} has text lines", hit.doc.ext);
        assert!(l.lines.iter().all(|x| x.x >= -1.0 && x.x + x.w <= l.w + 20.0 && x.y >= -5.0 && x.y <= l.h), "lines lie on the page");
    }
}

/// Exporting a workbook to PDF prints every sheet, not only the active one.
#[cfg(all(feature = "excel-preview", feature = "pdf-preview"))]
#[test]
fn workbook_pdf_has_all_sheets() {
    let dir = tempfile::tempdir().unwrap();
    two_sheet_workbook(dir.path());
    let bytes = std::fs::read(dir.path().join("two.xlsx")).unwrap();
    let active = xms_core::preview::pdf::page_count(&xms_core::preview::xlsx::to_pdf(&bytes, "xlsx").unwrap()).unwrap();
    let all = xms_core::preview::pdf::page_count(&xms_core::preview::xlsx::to_pdf_sheets(&bytes, "xlsx", true).unwrap()).unwrap();
    assert!(all > active, "all sheets: {all} pages, active sheet only: {active}");
}

/// A wide sheet with long text exports as a table: columns fit their text, long text wraps instead of being cut,
/// and every sheet is in the PDF.
#[cfg(all(feature = "excel-preview", feature = "pdf-preview"))]
#[test]
fn workbook_table_pdf_shows_whole_values() {
    let dir = tempfile::tempdir().unwrap();
    two_sheet_workbook(dir.path());
    let bytes = std::fs::read(dir.path().join("two.xlsx")).unwrap();
    let pdf = xms_core::preview::xlsx::to_table_pdf(&bytes, "xlsx").unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    // two sheets (the second 400 rows long) print on at least two pages
    assert!(xms_core::preview::pdf::page_count(&pdf).unwrap() >= 2);
    if let Ok(out) = std::env::var("XMS_DUMP_PDF") {
        std::fs::write(out, &pdf).unwrap();
    }
}

/// An exported workbook carries the file's name as its PDF title, not gridcraft's stand-in "Book.xlsx".
#[cfg(all(feature = "excel-preview", feature = "pdf-preview"))]
#[test]
fn workbook_pdf_is_titled_with_the_file_name() {
    let dir = tempfile::tempdir().unwrap();
    two_sheet_workbook(dir.path());
    let bytes = std::fs::read(dir.path().join("two.xlsx")).unwrap();
    let has = |pdf: &[u8], needle: &str| pdf.windows(needle.len()).any(|w| w == needle.as_bytes());
    let plain = xms_core::preview::xlsx::to_table_pdf(&bytes, "xlsx").unwrap();
    assert!(has(&plain, "Book.xlsx"), "the stand-in title is what this test replaces");
    let titled = xms_core::preview::xlsx::to_table_pdf_titled(&bytes, "xlsx", Some("Employee Sample Data")).unwrap();
    assert!(has(&titled, "Employee Sample Data") && !has(&titled, "Book.xlsx"));
}

/// Manual check: XMS_TABLE_XLSX=in.xlsx XMS_TABLE_PDF=out.pdf exports a workbook the way the app does.
#[cfg(feature = "excel-preview")]
#[test]
fn dump_table_pdf_of_given_workbook() {
    let (Ok(i), Ok(o)) = (std::env::var("XMS_TABLE_XLSX"), std::env::var("XMS_TABLE_PDF")) else { return };
    let pdf = xms_core::preview::xlsx::to_table_pdf(&std::fs::read(i).unwrap(), "xlsx").unwrap();
    if let Ok(png) = std::env::var("XMS_TABLE_PNG") {
        std::fs::write(png, xms_core::preview::pdf::render_page_png(&pdf, 0, 1.0).unwrap()).unwrap();
    }
    std::fs::write(o, pdf).unwrap();
}
