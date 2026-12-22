//! Text of Word, PowerPoint and Excel files taken from the craft libraries' own parsed documents (wordcraft,
//! deckcraft, gridcraft), the same ones the previews draw, so what is searched is what is shown. Pages of
//! Word files and slides of decks are separated by a form feed (see `search`).
//! Each function returns `None` when the library cannot read the file; the caller then falls back to
//! plain XML text.

#[cfg(feature = "word-preview")]
pub mod word {
    use wordcraft_doc::{Document, StoryRef};

    /// The text of the document, a form feed between its laid-out pages; the page count. Each paragraph goes to
    /// the page the layout first placed it on (so a table running over many pages is split across them), and
    /// text boxes to the page of the paragraph that holds them. Headers, footers and notes are not included.
    pub fn text(bytes: &[u8]) -> Option<(String, usize)> {
        let doc: Document = wordcraft_docx::read(bytes).ok()?;
        let layout = wordcraft_layout::layout(&doc, &mut wordcraft_layout::LayoutCache::new(), &wordcraft_layout::LayoutOptions { output_page_refs: true, ..Default::default() });
        let paths = doc.para_paths(StoryRef::Body);
        if paths.is_empty() {
            return None;
        }
        let page_count = layout.pages.len().max(1);
        let page_of = |story: StoryRef, path: &wordcraft_doc::Path| -> usize {
            layout.index.get(&(story, path.clone())).and_then(|v| v.iter().map(|(pg, _)| *pg).min()).unwrap_or(0).min(page_count - 1)
        };
        let mut pages = vec![String::new(); page_count];
        let mut prev: Option<&wordcraft_doc::Path> = None;
        for path in &paths {
            let Some(p) = doc.para(StoryRef::Body, path) else { continue };
            let page = page_of(StoryRef::Body, path);
            let out = &mut pages[page];
            // paragraphs of one table row are separated by a tab, everything else by a line break
            let same_row = prev.is_some_and(|q| path.0.len() >= 4 && q.0.len() >= 4 && q.0[..2] == path.0[..2]);
            if !out.is_empty() {
                out.push(if same_row { '\t' } else { '\n' });
            }
            // a page break is a form feed in the text; the page marks come from the layout instead
            out.push_str(&p.plain_text().replace('\u{c}', ""));
            prev = Some(path);
        }
        // text boxes: their text goes with the paragraph that anchors them
        for id in 0..4096u32 {
            if doc.story(StoryRef::Part(id)).is_none() {
                continue;
            }
            let Some(anchor) = doc.text_box_anchor(id) else { continue };
            if anchor.story != StoryRef::Body {
                continue;
            }
            let page = page_of(StoryRef::Body, &anchor.path);
            pages[page].push('\n');
            pages[page].push_str(&doc.plain_text(StoryRef::Part(id)).replace('\u{c}', ""));
        }
        Some((pages.join("\u{c}"), page_count))
    }
}

#[cfg(feature = "pptx-preview")]
pub mod deck {
    use deckcraft_model::{Shape, ShapeKind};

    fn shape_text(s: &Shape, out: &mut String, depth: usize) {
        if depth > 16 {
            return;
        }
        if let Some(t) = &s.text {
            out.push_str(&t.text());
            out.push('\n');
        }
        match &s.kind {
            ShapeKind::Group { children, .. } => children.iter().for_each(|c| shape_text(c, out, depth + 1)),
            ShapeKind::Table(t) => {
                for row in &t.rows {
                    let cells: Vec<String> = row.cells.iter().map(|c| c.text.text().replace('\n', " ")).collect();
                    out.push_str(&cells.join("\t"));
                    out.push('\n');
                }
            }
            _ => {}
        }
    }

    /// The text of every slide (shapes, groups, tables, then the speaker notes), a form feed between slides;
    /// the slide count.
    pub fn text(bytes: &[u8]) -> Option<(String, usize)> {
        let doc = deckcraft_pptx::import(bytes).ok()?;
        let slides: Vec<String> = doc
            .slides
            .iter()
            .map(|s| {
                let mut out = String::new();
                s.shapes.iter().for_each(|sh| shape_text(sh, &mut out, 0));
                let notes = s.notes.text();
                if !notes.trim().is_empty() {
                    out.push_str(&notes);
                }
                out
            })
            .collect();
        (!slides.is_empty()).then(|| (slides.join("\u{c}"), slides.len()))
    }
}

#[cfg(feature = "excel-preview")]
pub mod sheet {
    use gridcraft_engine::display::value_text;

    /// The text of the workbook, a form feed between its (visible) sheets so a hit knows its sheet: each sheet's
    /// name, then its cells as they are shown (numbers and dates through their number formats, formulas as their
    /// result), one row per line, cells separated by tabs. Also the number of sheets.
    pub fn text(bytes: &[u8], ext: &str) -> Option<(String, usize)> {
        let (wb, _) = gridcraft_engine::io::open_bytes(&format!("Book.{ext}"), bytes).ok()?;
        let mut sheets = Vec::new();
        for sheet in wb.sheets.iter().filter(|s| s.visibility == gridcraft_engine::model::Visibility::Visible) {
            let mut out = String::new();
            out.push_str(&sheet.name);
            out.push('\n');
            let mut row = None;
            for (at, cell) in sheet.cells.iter() {
                if matches!(cell.value, gridcraft_engine::core::Value::Empty) {
                    continue;
                }
                let t = value_text(&wb, sheet, at);
                if t.is_empty() {
                    continue;
                }
                match row {
                    Some(r) if r == at.row => out.push('\t'),
                    Some(_) => out.push('\n'),
                    None => {}
                }
                row = Some(at.row);
                out.push_str(&t.replace('\u{c}', ""));
            }
            sheets.push(out);
        }
        (!sheets.is_empty()).then(|| {
            let n = sheets.len();
            (sheets.join("\u{c}"), n)
        })
    }
}
