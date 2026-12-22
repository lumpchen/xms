//! In-process document previews (no external executables).

use std::path::Path;

use anyhow::{anyhow, Result};

use crate::db::Library;

/// Thumbnail scale in pixels per point (a 16:9 slide becomes 384×216).
const THUMB_SCALE: f64 = 0.4;
/// Longest edge of image thumbnails, in pixels.
#[cfg(feature = "image-preview")]
const THUMB_EDGE: u32 = 320;

/// First-page thumbnail for formats we can render in-process; `None` otherwise.
/// Renderers parse untrusted files, so panics are contained.
pub(crate) fn thumbnail(path: &Path, ext: &str) -> Option<Vec<u8>> {
    match ext {
        #[cfg(feature = "pptx-preview")]
        "pptx" => {
            let bytes = crate::unlock::bytes_or_read(path).ok()?;
            std::panic::catch_unwind(|| pptx::render_slide_png(&bytes, 0, THUMB_SCALE).ok()).ok().flatten()
        }
        #[cfg(feature = "pdf-preview")]
        "pdf" => {
            let bytes = crate::unlock::bytes_or_read(path).ok()?;
            std::panic::catch_unwind(|| pdf::render_page_png(&bytes, 0, THUMB_SCALE).ok()).ok().flatten()
        }
        #[cfg(feature = "excel-preview")]
        "xlsx" | "xlsm" | "xls" => {
            let bytes = crate::unlock::bytes_or_read(path).ok()?;
            std::panic::catch_unwind(|| xlsx::render_page_png(&bytes, ext, 0, THUMB_SCALE).ok()).ok().flatten()
        }
        #[cfg(feature = "word-preview")]
        "docx" => {
            let bytes = crate::unlock::bytes_or_read(path).ok()?;
            std::panic::catch_unwind(|| docx::render_page_png(&bytes, 0, THUMB_SCALE).ok()).ok().flatten()
        }
        #[cfg(feature = "image-preview")]
        "png" | "jpg" | "jpeg" | "bmp" | "webp" | "tif" | "tiff" => {
            let bytes = crate::unlock::bytes_or_read(path).ok()?;
            std::panic::catch_unwind(|| img::render_png(&bytes, THUMB_EDGE).ok()).ok().flatten()
        }
        _ => {
            let _ = (path, THUMB_SCALE);
            None
        }
    }
}

/// Recently opened documents, already parsed. Turning pages re-renders the same file over and over;
/// without this every page would re-read and re-parse (re-lay-out, for Word) the whole document.
/// Type-erased so each renderer can keep whatever its library parses to.
type CacheEntry = (String, std::sync::Arc<dyn std::any::Any + Send + Sync>);
static PARSED: std::sync::Mutex<Vec<CacheEntry>> = std::sync::Mutex::new(Vec::new());
/// Documents kept at once (a parsed file can be large; the viewer needs one, the side pane another).
const PARSED_SLOTS: usize = 3;

/// Forget every parsed document (after the set of fonts changed, laid-out pages are out of date).
pub fn clear_parsed() {
    PARSED.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// The parsed form stored under `key`, or `make()`'s result, which is then stored. `make` runs
/// without the lock held, so a slow parse never blocks renders of other documents.
fn cached<T: std::any::Any + Send + Sync>(key: String, make: impl FnOnce() -> Result<T>) -> Result<std::sync::Arc<T>> {
    {
        let mut slots = PARSED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = slots.iter().position(|(k, _)| *k == key) {
            let entry = slots.remove(pos);
            let hit = entry.1.clone().downcast::<T>().ok();
            slots.push(entry); // most recently used goes last
            if let Some(v) = hit {
                return Ok(v);
            }
            slots.pop();
        }
    }
    let value = std::sync::Arc::new(make()?);
    let mut slots = PARSED.lock().unwrap_or_else(|e| e.into_inner());
    slots.retain(|(k, _)| *k != key);
    slots.push((key, value.clone()));
    while slots.len() > PARSED_SLOTS {
        slots.remove(0);
    }
    Ok(value)
}

impl Library {
    /// The shape of a workbook's sheets (names, used size, column widths, row heights, merged cells), for the grid view.
    #[cfg(feature = "excel-preview")]
    pub fn grid_meta(&self, doc_id: i64) -> Result<Vec<grid::SheetMeta>> {
        let (doc, key) = self.grid_doc(doc_id)?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| grid::meta(&key, &doc.path, &doc.ext))).map_err(|_| anyhow!("renderer panicked"))?
    }

    /// The cells of one sheet in `r0..r1` × `c0..c1` (0-based, end excluded), as the grid view shows them.
    #[cfg(feature = "excel-preview")]
    pub fn grid_cells(&self, doc_id: i64, sheet: usize, r0: u32, r1: u32, c0: u32, c1: u32) -> Result<Vec<grid::GridCell>> {
        let (doc, key) = self.grid_doc(doc_id)?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| grid::cells(&key, &doc.path, &doc.ext, sheet, r0, r1, c0, c1)))
            .map_err(|_| anyhow!("renderer panicked"))?
    }

    /// Cells in any sheet whose displayed text contains `query` (for find inside the workbook preview).
    #[cfg(feature = "excel-preview")]
    pub fn grid_find(&self, doc_id: i64, query: &str, case_sensitive: bool) -> Result<Vec<grid::GridMatch>> {
        let (doc, key) = self.grid_doc(doc_id)?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| grid::find(&key, &doc.path, &doc.ext, query, case_sensitive)))
            .map_err(|_| anyhow!("renderer panicked"))?
    }

    #[cfg(feature = "excel-preview")]
    fn grid_doc(&self, doc_id: i64) -> Result<(crate::model::Document, String)> {
        let doc = self.get_document(doc_id)?.ok_or_else(|| anyhow!("document {doc_id} not found"))?;
        if !matches!(doc.ext.as_str(), "xlsx" | "xlsm" | "xls") || doc.size > self.index_limits().large_file_bytes() {
            return Err(anyhow!("not a workbook the grid can show"));
        }
        let key = format!("{:?}|{:?}|{:?}", doc.path, doc.mtime, doc.size);
        Ok((doc, key))
    }

    /// The selectable text lines and pictures of one page/slide of a Word or PowerPoint file.
    #[allow(unused_variables)]
    pub fn page_layer(&self, doc_id: i64, page: usize) -> Result<layer::PageLayer> {
        let doc = self.get_document(doc_id)?.ok_or_else(|| anyhow!("document {doc_id} not found"))?;
        if !crate::scan::can_preview_with(&self.index_limits(), &doc.ext, doc.size) {
            return Err(anyhow!("file too large to preview"));
        }
        let key = format!("{:?}|{:?}|{:?}", doc.path, doc.mtime, doc.size);
        let load = || -> Result<Vec<u8>> { Ok(crate::unlock::bytes_or_read(Path::new(&doc.path))?) };
        match doc.ext.as_str() {
            #[cfg(feature = "pptx-preview")]
            "pptx" => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| layer::pptx::layer_cached(&key, load, page)))
                .map_err(|_| anyhow!("renderer panicked"))?,
            #[cfg(feature = "word-preview")]
            "docx" => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| layer::docx::layer_cached(&key, load, page)))
                .map_err(|_| anyhow!("renderer panicked"))?,
            other => Err(anyhow!("no text layer for .{other}")),
        }
    }

    /// Save a Word, PowerPoint or Excel document as a PDF at `out`. Never writes over the document itself.
    pub fn export_pdf(&self, doc_id: i64, out: &std::path::Path) -> Result<()> {
        let doc = self.get_document(doc_id)?.ok_or_else(|| anyhow!("document {doc_id} not found"))?;
        if doc.size > self.index_limits().large_file_bytes() {
            return Err(anyhow!("file too large to export"));
        }
        if out == std::path::Path::new(&doc.path) {
            return Err(anyhow!("choose a different file name than the original"));
        }
        let bytes = crate::unlock::bytes_or_read(Path::new(&doc.path))?;
        #[allow(unused_variables)]
        let ext = doc.ext.as_str();
        let pdf: Vec<u8> = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Vec<u8>> {
            match ext {
                #[cfg(feature = "word-preview")]
                "docx" => {
                    let d = wordcraft_docx::read(&bytes).map_err(|e| anyhow!("docx read: {e}"))?;
                    wordcraft_pdf::export(&d, &wordcraft_pdf::PdfOptions::default()).map_err(|e| anyhow!("pdf export: {e}"))
                }
                #[cfg(feature = "pptx-preview")]
                "pptx" => {
                    let p = deckcraft_pptx::import(&bytes).map_err(|e| anyhow!("pptx import: {e}"))?;
                    deckcraft_pdf::export(&p, &deckcraft_pdf::PdfOptions::default()).map_err(|e| anyhow!("pdf export: {e}"))
                }
                #[cfg(feature = "excel-preview")]
                "xlsx" | "xlsm" | "xls" => xlsx::to_table_pdf_titled(&bytes, ext, Path::new(&doc.name).file_stem().and_then(|n| n.to_str())),
                other => Err(anyhow!("cannot export .{other} to PDF")),
            }
        }))
        .map_err(|_| anyhow!("exporter panicked"))??;
        std::fs::write(out, pdf)?;
        Ok(())
    }

    /// The hidden slides (0-based) of an indexed .pptx.
    #[cfg(feature = "pptx-preview")]
    pub fn pptx_hidden_slides(&self, doc_id: i64) -> Result<Vec<usize>> {
        let doc = self.get_document(doc_id)?.ok_or_else(|| anyhow!("document {doc_id} not found"))?;
        if doc.ext != "pptx" || !crate::scan::can_preview_with(&self.index_limits(), &doc.ext, doc.size) {
            return Ok(Vec::new());
        }
        let key = format!("{:?}|{:?}|{:?}", doc.path, doc.mtime, doc.size);
        let load = || -> Result<Vec<u8>> { Ok(crate::unlock::bytes_or_read(Path::new(&doc.path))?) };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pptx::hidden_slides_cached(&key, load))).map_err(|_| anyhow!("renderer panicked"))?
    }

    /// Render one page/slide (0-based) of an indexed document to PNG, on demand.
    pub fn render_preview(&self, doc_id: i64, page: usize, scale: f64) -> Result<Vec<u8>> {
        let doc = self.get_document(doc_id)?.ok_or_else(|| anyhow!("document {doc_id} not found"))?;
        if !crate::scan::can_preview_with(&self.index_limits(), &doc.ext, doc.size) {
            return Err(anyhow!("file too large to preview"));
        }
        // identifies this exact version of the file in the parsed-document cache
        #[allow(unused_variables)]
        let key = format!("{:?}|{:?}|{:?}", doc.path, doc.mtime, doc.size);
        #[allow(unused_variables)]
        let load = || -> Result<Vec<u8>> { Ok(crate::unlock::bytes_or_read(Path::new(&doc.path))?) };
        match doc.ext.as_str() {
            #[cfg(feature = "pptx-preview")]
            "pptx" => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                pptx::render_slide_png_cached(&key, load, page, scale)
            }))
            .map_err(|_| anyhow!("renderer panicked"))?,
            #[cfg(feature = "pdf-preview")]
            "pdf" => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                pdf::render_page_png_cached(&key, load, page, scale)
            }))
            .map_err(|_| anyhow!("renderer panicked"))?,
            #[cfg(feature = "excel-preview")]
            "xlsx" | "xlsm" | "xls" => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                xlsx::render_page_png_cached(&key, load, &doc.ext, page, scale)
            }))
            .map_err(|_| anyhow!("renderer panicked"))?,
            #[cfg(feature = "word-preview")]
            "docx" => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                docx::render_page_png_cached(&key, load, page, scale)
            }))
            .map_err(|_| anyhow!("renderer panicked"))?,
            #[cfg(feature = "image-preview")]
            "png" | "jpg" | "jpeg" | "bmp" | "webp" | "tif" | "tiff" => {
                if page > 0 {
                    return Err(anyhow!("image has a single page"));
                }
                let bytes = crate::unlock::bytes_or_read(Path::new(&doc.path))?;
                let edge = (1000.0 * scale).clamp(200.0, 2400.0) as u32;
                std::panic::catch_unwind(|| img::render_png(&bytes, edge)).map_err(|_| anyhow!("decoder panicked"))?
            }
            other => {
                let _ = (page, scale);
                Err(anyhow!("no in-process preview for .{other}"))
            }
        }
    }
}

#[cfg(feature = "pptx-preview")]
pub mod pptx {
    use anyhow::{anyhow, Result};

    /// Number of slides in a .pptx.
    pub fn slide_count(bytes: &[u8]) -> Result<usize> {
        let doc = deckcraft_pptx::import(bytes).map_err(|e| anyhow!("pptx import: {e}"))?;
        Ok(doc.slides.len())
    }

    /// Render one slide (0-based) to PNG. `scale` is pixels per point (1.0 → 960×540 for 16:9).
    pub fn render_slide_png(bytes: &[u8], index: usize, scale: f64) -> Result<Vec<u8>> {
        let doc = deckcraft_pptx::import(bytes).map_err(|e| anyhow!("pptx import: {e}"))?;
        if index >= doc.slides.len() {
            return Err(anyhow!("slide {index} out of range ({} slides)", doc.slides.len()));
        }
        let scale = if scale.is_finite() { scale.clamp(0.1, 6.0) } else { 1.0 };
        let opts = deckcraft_render::RenderOpts { scale, ..Default::default() };
        let img = deckcraft_render::render_slide(&doc, index, &opts);
        Ok(img.to_png_at(deckcraft_render::dpi_for_scale(scale)))
    }

    /// The slides (0-based) marked "hide slide", which a slide show skips.
    pub fn hidden_slides_cached(key: &str, load: impl FnOnce() -> Result<Vec<u8>>) -> Result<Vec<usize>> {
        let doc = super::cached(format!("pptx|{key}"), || {
            let bytes = load()?;
            deckcraft_pptx::import(&bytes).map_err(|e| anyhow!("pptx import: {e}"))
        })?;
        Ok(doc.slides.iter().enumerate().filter(|(_, s)| s.hidden).map(|(i, _)| i).collect())
    }

    /// Like [`render_slide_png`], but the parsed presentation is kept for the next slide of the same file.
    /// `key` identifies the file version; `load` reads its bytes (only called on a cache miss).
    pub fn render_slide_png_cached(
        key: &str,
        load: impl FnOnce() -> Result<Vec<u8>>,
        index: usize,
        scale: f64,
    ) -> Result<Vec<u8>> {
        let doc = super::cached(format!("pptx|{key}"), || {
            let bytes = load()?;
            deckcraft_pptx::import(&bytes).map_err(|e| anyhow!("pptx import: {e}"))
        })?;
        if index >= doc.slides.len() {
            return Err(anyhow!("slide {index} out of range ({} slides)", doc.slides.len()));
        }
        let scale = if scale.is_finite() { scale.clamp(0.1, 6.0) } else { 1.0 };
        let opts = deckcraft_render::RenderOpts { scale, ..Default::default() };
        let img = deckcraft_render::render_slide(&doc, index, &opts);
        Ok(img.to_png_at(deckcraft_render::dpi_for_scale(scale)))
    }
}

/// What can be selected on a rendered page: its text, line by line, and its pictures, in page points
/// (the units of the page's own size). The browser lays invisible text over the page image from this,
/// so text can be selected and copied and pictures picked.
pub mod layer {
    use serde::Serialize;

    #[derive(Debug, Clone, Serialize)]
    pub struct LayerLine {
        pub x: f32,
        pub y: f32,
        pub w: f32,
        pub h: f32,
        pub text: String,
    }

    #[derive(Debug, Clone, Default, Serialize)]
    pub struct PageLayer {
        pub w: f32,
        pub h: f32,
        pub lines: Vec<LayerLine>,
        /// Pictures as [x, y, w, h].
        pub images: Vec<[f32; 4]>,
    }

    /// A piece of text on one baseline.
    #[allow(dead_code)]
    pub(crate) struct Run {
        pub text: String,
        pub x0: f32,
        pub x1: f32,
        pub base: f32,
        pub size: f32,
    }

    /// Runs on the same baseline, side by side, become one line (in the order the runs came).
    #[allow(dead_code)]
    pub(crate) fn lines_of(runs: Vec<Run>) -> Vec<LayerLine> {
        struct Open {
            text: String,
            x0: f32,
            x1: f32,
            base: f32,
            size: f32,
        }
        let mut open: Vec<Open> = Vec::new();
        for r in runs {
            if r.text.trim().is_empty() || !r.x0.is_finite() || !r.x1.is_finite() || !r.base.is_finite() || r.size <= 0.0 {
                continue;
            }
            let tol = r.size * 0.3;
            let hit = open
                .iter_mut()
                .rev()
                .take(6)
                .find(|l| (l.base - r.base).abs() < tol && r.x0 >= l.x1 - r.size * 0.5 && r.x0 - l.x1 < r.size * 3.0);
            match hit {
                Some(l) => {
                    if r.x0 - l.x1 > r.size * 0.2 && !l.text.ends_with(' ') && !r.text.starts_with(' ') {
                        l.text.push(' ');
                    }
                    l.text.push_str(&r.text);
                    l.x1 = l.x1.max(r.x1);
                    l.size = l.size.max(r.size);
                }
                None => open.push(Open { text: r.text, x0: r.x0, x1: r.x1, base: r.base, size: r.size }),
            }
        }
        open.into_iter()
            .map(|l| LayerLine { x: l.x0, y: l.base - l.size * 0.9, w: (l.x1 - l.x0).max(1.0), h: l.size * 1.2, text: l.text.trim_end().to_string() })
            .collect()
    }

    #[cfg(feature = "word-preview")]
    pub mod docx {
        use super::*;
        use anyhow::{anyhow, Result};
        use wordcraft_layout::display::{page_display, DisplayOptions, Draw};

        fn collect(draws: &[Draw], runs: &mut Vec<Run>, images: &mut Vec<[f32; 4]>) {
            for d in draws {
                match d {
                    Draw::Glyphs { glyphs, size, text, .. } => {
                        let (Some(first), Some(last)) = (glyphs.first(), glyphs.last()) else { continue };
                        let n = glyphs.len() as f32;
                        let x1 = if glyphs.len() > 1 { first.1 + (last.1 - first.1) * n / (n - 1.0) } else { first.1 + size * 0.5 };
                        let text: String = text.chars().filter(|c| !matches!(c, '\u{c}' | '\r' | '\n')).collect();
                        runs.push(Run { text, x0: first.1, x1, base: first.2, size: *size });
                    }
                    Draw::Image { rect, .. } => images.push([rect.x, rect.y, rect.w, rect.h]),
                    Draw::Figure { draws, .. } => collect(draws, runs, images),
                    Draw::Clip { items, .. } => collect(items, runs, images),
                    _ => {}
                }
            }
        }

        pub fn layer_cached(key: &str, load: impl FnOnce() -> Result<Vec<u8>>, index: usize) -> Result<PageLayer> {
            let laid = crate::preview::cached(format!("docx|{key}"), || crate::preview::docx::lay_out(&load()?))?;
            let (doc, layout) = &*laid;
            let page = layout.pages.get(index).ok_or_else(|| anyhow!("page {index} out of range ({} pages)", layout.pages.len()))?;
            let draws = page_display(doc, page, &DisplayOptions::default());
            let (mut runs, mut images) = (Vec::new(), Vec::new());
            collect(&draws, &mut runs, &mut images);
            Ok(PageLayer { w: page.w, h: page.h, lines: lines_of(runs), images })
        }
    }

    #[cfg(feature = "pptx-preview")]
    pub mod pptx {
        use super::*;
        use anyhow::{anyhow, Result};

        fn is_picture(shapes: &[deckcraft_model::Shape], id: deckcraft_model::ShapeId) -> bool {
            shapes.iter().any(|s| match &s.kind {
                deckcraft_model::ShapeKind::Picture { .. } => s.id == id,
                deckcraft_model::ShapeKind::Group { children, .. } => is_picture(children, id),
                _ => false,
            })
        }

        pub fn layer_cached(key: &str, load: impl FnOnce() -> Result<Vec<u8>>, index: usize) -> Result<PageLayer> {
            let pres = crate::preview::cached(format!("pptx|{key}"), || {
                deckcraft_pptx::import(&load()?).map_err(|e| anyhow!("pptx import: {e}"))
            })?;
            let slide = pres.slides.get(index).ok_or_else(|| anyhow!("slide {index} out of range ({} slides)", pres.slides.len()))?;
            let placed = deckcraft_render::place_slide(&pres, index);
            let mut runs = Vec::new();
            for t in &placed.texts {
                let m = t.transform.as_coeffs();
                // a turned text (vertical, rotated) has no horizontal lines to select
                if m[1].abs() > 1e-6 || m[2].abs() > 1e-6 {
                    continue;
                }
                let (sx, sy) = (m[0], m[3]);
                for run in &t.layout.runs {
                    let (Some(first), Some(last)) = (run.glyphs.first(), run.glyphs.last()) else { continue };
                    let n = run.glyphs.len() as f64;
                    let end = if run.glyphs.len() > 1 { first.1 + (last.1 - first.1) * n / (n - 1.0) } else { first.1 + run.size * 0.5 };
                    let text: String = run.cells.iter().map(|c| c.1).collect();
                    runs.push(Run {
                        text,
                        x0: (first.1 * sx + m[4]) as f32,
                        x1: (end * sx + m[4]) as f32,
                        base: (first.2 * sy + m[5]) as f32,
                        size: (run.size * sy.abs()) as f32,
                    });
                }
            }
            let images = placed
                .shapes
                .iter()
                .filter(|s| !s.is_group && is_picture(&slide.shapes, s.id))
                .map(|s| [s.rect.x0 as f32, s.rect.y0 as f32, s.rect.width() as f32, s.rect.height() as f32])
                .collect();
            Ok(PageLayer { w: pres.slide_size.width as f32, h: pres.slide_size.height as f32, lines: lines_of(runs), images })
        }
    }
}

#[cfg(feature = "pdf-preview")]
pub mod pdf {
    use anyhow::{anyhow, Result};
    use craft_pdf::interpret::InterpreterSettings;
    use craft_pdf::raster::{self, Options, RenderCache};
    use std::path::PathBuf;
    use std::sync::{Arc, OnceLock};

    type FontBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

    /// Where a CJK face is looked for, in order. PDFs (gridcraft's exports, for one) may name
    /// CJK fonts without embedding them; the viewer must then supply its own, as Acrobat does.
    /// Bundle `fonts/NotoSansCJKsc-Regular.otf` next to the executable for a fully offline install.
    fn cjk_font_candidates() -> Vec<(PathBuf, u32)> {
        let mut v: Vec<(PathBuf, u32)> = Vec::new();
        if let Ok(p) = std::env::var("XMS_CJK_FONT") {
            v.push((PathBuf::from(p), 0));
        }
        if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) {
            v.push((dir.join("fonts").join("NotoSansCJKsc-Regular.otf"), 0));
        }
        // system fonts
        for p in [
            r"C:\Windows\Fonts\msyh.ttc",
            r"C:\Windows\Fonts\simsun.ttc",
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        ] {
            v.push((PathBuf::from(p), 0));
        }
        // development checkout
        v.push((
            PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../craft/craft-fonts/fonts/noto-sans-cjk-sc/NotoSansCJKsc-Regular.otf")),
            0,
        ));
        v
    }

    fn cjk_font() -> Option<(FontBytes, u32)> {
        static FONT: OnceLock<Option<(FontBytes, u32)>> = OnceLock::new();
        FONT.get_or_init(|| {
            cjk_font_candidates().into_iter().find_map(|(p, idx)| {
                let data = std::fs::read(p).ok()?;
                Some((Arc::new(data) as FontBytes, idx))
            })
        })
        .clone()
    }

    /// Default interpreter settings plus a CJK fallback for non-embedded CID fonts.
    fn settings() -> InterpreterSettings {
        let mut s = InterpreterSettings::default();
        let default = s.font_resolver.clone();
        s.font_resolver = Arc::new(move |query| {
            if let craft_pdf::interpret::font::FontQuery::Fallback(f) = query {
                use craft_pdf::interpret::hayro_cmap::CidFamily;
                let cjk = f.character_collection.as_ref().is_some_and(|c| {
                    matches!(c.family, CidFamily::AdobeGB1 | CidFamily::AdobeCNS1 | CidFamily::AdobeJapan1 | CidFamily::AdobeKorea1)
                });
                if cjk {
                    if let Some(font) = cjk_font() {
                        return Some(font);
                    }
                }
            }
            default(query)
        });
        s
    }

    /// Number of pages in a PDF (password-protected files are not supported yet).
    pub fn page_count(bytes: &[u8]) -> Result<usize> {
        let pdf = craft_pdf::open_slice(bytes, None).map_err(|e| anyhow!("pdf open: {e:?}"))?;
        Ok(pdf.pages().len())
    }

    /// Render one page (0-based) to PNG on a white background. `scale` is pixels per
    /// PDF point (1.0 → 612×792 for US Letter).
    pub fn render_page_png(bytes: &[u8], index: usize, scale: f64) -> Result<Vec<u8>> {
        let pdf = craft_pdf::open_slice(bytes, None).map_err(|e| anyhow!("pdf open: {e:?}"))?;
        let pages = pdf.pages();
        let page = pages.get(index).ok_or_else(|| anyhow!("page {index} out of range ({} pages)", pages.len()))?;
        let s = if scale.is_finite() { scale.clamp(0.1, 6.0) as f32 } else { 1.0 };
        let opts = Options { scale: [s, s], background: [255, 255, 255, 255], ..Default::default() };
        let r = raster::render(page, &RenderCache::new(), &settings(), &opts)
            .map_err(|e| anyhow!("pdf render: {e:?}"))?;
        // Background is opaque, so premultiplied RGBA equals straight RGBA.
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, r.width, r.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(r.bytes())?;
        Ok(out)
    }

    /// Render the first `max_pages` pages in order, opening the document once, and hand each PNG to
    /// `f` (page index, bytes); `f` returns `false` to stop. Used to OCR scanned PDFs.
    pub fn for_each_page_png(bytes: &[u8], scale: f64, max_pages: usize, mut f: impl FnMut(usize, Vec<u8>) -> bool) -> Result<usize> {
        let pdf = craft_pdf::open_slice(bytes, None).map_err(|e| anyhow!("pdf open: {e:?}"))?;
        let pages = pdf.pages();
        let s = if scale.is_finite() { scale.clamp(0.1, 6.0) as f32 } else { 1.0 };
        let cache = RenderCache::new();
        let settings = settings();
        let mut done = 0;
        for (i, page) in pages.iter().enumerate().take(max_pages) {
            let opts = Options { scale: [s, s], background: [255, 255, 255, 255], ..Default::default() };
            // A page that fails to render is skipped, the others still count.
            let Ok(r) = raster::render(page, &cache, &settings, &opts) else { continue };
            let mut out = Vec::new();
            let mut enc = png::Encoder::new(&mut out, r.width, r.height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()?.write_image_data(r.bytes())?;
            done += 1;
            if !f(i, out) {
                break;
            }
        }
        Ok(done)
    }

    /// Like [`render_page_png`], but the opened document is kept for the next page of the same file.
    /// `key` identifies the file version; `load` reads its bytes (only called on a cache miss).
    pub fn render_page_png_cached(
        key: &str,
        load: impl FnOnce() -> Result<Vec<u8>>,
        index: usize,
        scale: f64,
    ) -> Result<Vec<u8>> {
        let pdf = super::cached(format!("pdf|{key}"), || {
            let bytes = load()?;
            craft_pdf::open_slice(&bytes, None).map_err(|e| anyhow!("pdf open: {e:?}"))
        })?;
        let pages = pdf.pages();
        let page = pages.get(index).ok_or_else(|| anyhow!("page {index} out of range ({} pages)", pages.len()))?;
        let s = if scale.is_finite() { scale.clamp(0.1, 6.0) as f32 } else { 1.0 };
        let opts = Options { scale: [s, s], background: [255, 255, 255, 255], ..Default::default() };
        let r = raster::render(page, &RenderCache::new(), &settings(), &opts)
            .map_err(|e| anyhow!("pdf render: {e:?}"))?;
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, r.width, r.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(r.bytes())?;
        Ok(out)
    }
}

#[cfg(feature = "word-preview")]
pub mod docx {
    use anyhow::{anyhow, Result};
    use wordcraft_layout::{LayoutCache, LayoutOptions};

    pub(crate) fn lay_out(bytes: &[u8]) -> Result<(wordcraft_doc::Document, wordcraft_layout::DocLayout)> {
        let doc = wordcraft_docx::read(bytes).map_err(|e| anyhow!("docx read: {e}"))?;
        let opts = LayoutOptions { output_page_refs: true, ..Default::default() };
        let layout = wordcraft_layout::layout(&doc, &mut LayoutCache::new(), &opts);
        Ok((doc, layout))
    }

    /// Number of laid-out pages.
    pub fn page_count(bytes: &[u8]) -> Result<usize> {
        Ok(lay_out(bytes)?.1.pages.len())
    }

    /// Render one page (0-based) to PNG. `scale` is pixels per point (1.0 → 612×792 for Letter).
    pub fn render_page_png(bytes: &[u8], index: usize, scale: f64) -> Result<Vec<u8>> {
        let (doc, layout) = lay_out(bytes)?;
        let page = layout.pages.get(index).ok_or_else(|| anyhow!("page {index} out of range ({} pages)", layout.pages.len()))?;
        let scale = if scale.is_finite() { scale.clamp(0.1, 6.0) as f32 } else { 1.0 };
        let img = wordcraft_render::render_page(&doc, page, scale, &wordcraft_render::RenderOptions::default());
        Ok(img.to_png())
    }

    /// Like [`render_page_png`], but the parsed and laid-out document is kept for the next page of the same file.
    /// `key` identifies the file version; `load` reads its bytes (only called on a cache miss).
    pub fn render_page_png_cached(
        key: &str,
        load: impl FnOnce() -> Result<Vec<u8>>,
        index: usize,
        scale: f64,
    ) -> Result<Vec<u8>> {
        let laid = super::cached(format!("docx|{key}"), || lay_out(&load()?))?;
        let (doc, layout) = &*laid;
        let page = layout.pages.get(index).ok_or_else(|| anyhow!("page {index} out of range ({} pages)", layout.pages.len()))?;
        let scale = if scale.is_finite() { scale.clamp(0.1, 6.0) as f32 } else { 1.0 };
        let img = wordcraft_render::render_page(doc, page, scale, &wordcraft_render::RenderOptions::default());
        Ok(img.to_png())
    }
}

/// The grid view of a workbook (rows and columns like a spreadsheet): the sheets' shape, and the cells of any range.
/// The workbook is read by gridcraft once and kept for the next request.
#[cfg(feature = "excel-preview")]
pub mod grid {
    use anyhow::{anyhow, Result};
    use gridcraft_engine::core::{CellRef, Value};
    use gridcraft_engine::model::{HAlign, Workbook};
    use serde::Serialize;

    /// Most rows and columns of one sheet the grid lays out.
    const MAX_ROWS: u32 = 200_000;
    const MAX_COLS: u32 = 2_000;
    /// Most cells one request returns.
    const MAX_CELLS: u64 = 20_000;

    #[derive(Debug, Clone, Serialize)]
    pub struct SheetMeta {
        pub name: String,
        /// Rows and columns that hold anything (the used range).
        pub rows: u32,
        pub cols: u32,
        pub default_col: f32,
        pub default_row: f32,
        /// Columns and rows that differ from the default: (index, size in px); a hidden one has size 0.
        pub col_sizes: Vec<(u32, f32)>,
        pub row_sizes: Vec<(u32, f32)>,
        /// Merged ranges: [first row, first col, last row, last col].
        pub merges: Vec<[u32; 4]>,
        /// Whether the sheet shows its gridlines.
        pub gridlines: bool,
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct GridCell {
        pub r: u32,
        pub c: u32,
        pub text: String,
        /// "n" number, "t" text, "b" boolean, "e" error: what General alignment goes by.
        pub kind: &'static str,
        pub bold: bool,
        pub italic: bool,
        pub underline: bool,
        pub strike: bool,
        /// Font size in points, when not the default 11.
        pub size: Option<f32>,
        pub color: Option<String>,
        pub fill: Option<String>,
        /// "left" | "center" | "right" when the cell sets one.
        pub align: Option<&'static str>,
        pub wrap: bool,
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct GridMatch {
        pub sheet: usize,
        pub sheet_name: String,
        pub r: u32,
        pub c: u32,
        pub text: String,
    }

    /// Every cell whose displayed text contains `query`, across the visible sheets in sheet/row order.
    #[allow(dead_code)]
    pub fn find(key: &str, path: &str, ext: &str, query: &str, case_sensitive: bool) -> Result<Vec<GridMatch>> {
        let wb = open(key, path, ext)?;
        let needle = if case_sensitive { query.to_string() } else { query.to_lowercase() };
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (si, s) in wb
            .sheets
            .iter()
            .filter(|s| s.visibility == gridcraft_engine::model::Visibility::Visible)
            .enumerate()
        {
            for (at, cell) in s.cells.iter() {
                if matches!(cell.value, Value::Empty) {
                    continue;
                }
                let text = gridcraft_engine::display::value_text(&wb, s, at);
                if text.is_empty() {
                    continue;
                }
                let hit = if case_sensitive {
                    text.contains(needle.as_str())
                } else {
                    text.to_lowercase().contains(needle.as_str())
                };
                if hit {
                    out.push(GridMatch { sheet: si, sheet_name: s.name.clone(), r: at.row, c: at.col, text });
                    if out.len() >= 500 {
                        return Ok(out);
                    }
                }
            }
        }
        Ok(out)
    }

    fn open(key: &str, path: &str, ext: &str) -> Result<std::sync::Arc<Workbook>> {
        super::cached(format!("grid|{key}"), || {
            let bytes = std::fs::read(path)?;
            let ok = match ext {
                "xls" => bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]),
                _ => bytes.starts_with(b"PK"),
            };
            if !ok {
                return Err(anyhow!("not a .{ext} workbook"));
            }
            let (wb, _) = gridcraft_engine::io::open_bytes(&format!("Book.{ext}"), &bytes).map_err(|e| anyhow!("workbook open: {e}"))?;
            Ok(wb)
        })
    }

    pub fn meta(key: &str, path: &str, ext: &str) -> Result<Vec<SheetMeta>> {
        let wb = open(key, path, ext)?;
        Ok(wb
            .sheets
            .iter()
            .filter(|s| s.visibility == gridcraft_engine::model::Visibility::Visible)
            .map(|s| {
                let used = s.used_range();
                let size = |m: &std::collections::BTreeMap<u32, gridcraft_engine::model::LineInfo>, default: f32, max: u32| -> Vec<(u32, f32)> {
                    m.iter()
                        .filter(|(i, _)| **i < max)
                        .filter_map(|(i, info)| {
                            let v = if info.hidden { 0.0 } else { info.size.unwrap_or(default) };
                            ((v - default).abs() > f32::EPSILON).then_some((*i, v))
                        })
                        .collect()
                };
                SheetMeta {
                    name: s.name.clone(),
                    rows: used.map_or(0, |u| (u.end.row + 1).min(MAX_ROWS)),
                    cols: used.map_or(0, |u| (u.end.col + 1).min(MAX_COLS)),
                    default_col: s.default_col_width,
                    default_row: s.default_row_height,
                    col_sizes: size(&s.cols, s.default_col_width, MAX_COLS),
                    row_sizes: size(&s.rows, s.default_row_height, MAX_ROWS),
                    merges: s.merges.iter().map(|m| [m.start.row, m.start.col, m.end.row, m.end.col]).collect(),
                    gridlines: s.show_gridlines,
                }
            })
            .collect())
    }

    /// The visible sheets (as `meta` lists them) map to `wb.sheets` by position among the visible ones.
    #[allow(clippy::too_many_arguments)]
    pub fn cells(key: &str, path: &str, ext: &str, sheet: usize, r0: u32, r1: u32, c0: u32, c1: u32) -> Result<Vec<GridCell>> {
        let wb = open(key, path, ext)?;
        let s = wb
            .sheets
            .iter()
            .filter(|s| s.visibility == gridcraft_engine::model::Visibility::Visible)
            .nth(sheet)
            .ok_or_else(|| anyhow!("no such sheet"))?;
        if r1 <= r0 || c1 <= c0 || u64::from(r1 - r0) * u64::from(c1 - c0) > MAX_CELLS * 4 {
            return Err(anyhow!("bad range"));
        }
        let range = gridcraft_engine::core::RangeRef::new(CellRef::new(r0, c0), CellRef::new(r1 - 1, c1 - 1));
        let mut out = Vec::new();
        for (at, cell) in s.cells.iter_range(range) {
            if out.len() as u64 >= MAX_CELLS {
                break;
            }
            let empty = matches!(cell.value, Value::Empty);
            let style = wb.styles.get(s.style_id(at));
            let fill = match style.fill.pattern {
                gridcraft_engine::model::PatternType::None => None,
                _ => style.fill.fg.hex(&wb.theme),
            };
            // a cell with neither text nor fill adds nothing to the picture
            if empty && fill.is_none() {
                continue;
            }
            let text = if empty { String::new() } else { gridcraft_engine::display::value_text(&wb, s, at) };
            let kind = match cell.value {
                Value::Number(_) => "n",
                Value::Bool(_) => "b",
                Value::Error(_) => "e",
                _ => "t",
            };
            let align = match style.align.h {
                HAlign::Left => Some("left"),
                HAlign::Center | HAlign::CenterAcross => Some("center"),
                HAlign::Right => Some("right"),
                _ => None,
            };
            out.push(GridCell {
                r: at.row,
                c: at.col,
                text,
                kind,
                bold: style.font.bold,
                italic: style.font.italic,
                underline: !matches!(style.font.underline, gridcraft_engine::model::Underline::None),
                strike: style.font.strike,
                size: ((style.font.size - 11.0).abs() > 0.01).then_some(style.font.size),
                color: style.font.color.hex(&wb.theme),
                fill,
                align,
                wrap: style.align.wrap,
            });
        }
        Ok(out)
    }
}

#[cfg(feature = "excel-preview")]
pub mod xlsx {
    use anyhow::{anyhow, Result};
    use serde_json::json;

    /// Print-layout the workbook with gridcraft and return it as PDF bytes.
    /// `ext` (xlsx/xlsm/xls) tells gridcraft which reader to use.
    pub fn to_pdf(bytes: &[u8], ext: &str) -> Result<Vec<u8>> {
        to_pdf_sheets(bytes, ext, false)
    }

    /// A gridcraft session with the workbook open. A corrupt workbook is an error, not a page of garbage
    /// (gridcraft falls back to treating unknown bytes as delimited text).
    fn open_session(bytes: &[u8], ext: &str) -> Result<gridcraft_engine::Session> {
        let ok = match ext {
            "xls" => bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]),
            _ => bytes.starts_with(b"PK"),
        };
        if !ok {
            return Err(anyhow!("not a .{ext} workbook"));
        }
        let mut s = gridcraft_engine::Session::new();
        s.execute_headless(
            "file.open",
            json!({"name": format!("Book.{ext}"), "base64": gridcraft_engine::io::base64_encode(bytes)}),
        )
        .map_err(|e| anyhow!("workbook open: {e}"))?;
        Ok(s)
    }

    fn export(s: &mut gridcraft_engine::Session, all_sheets: bool) -> Result<Vec<u8>> {
        let out = s.execute_headless("file.exportPdf", if all_sheets { json!({"sheets": "all"}) } else { json!({}) }).map_err(|e| anyhow!("workbook print: {e}"))?;
        let b64 = out["base64"].as_str().ok_or_else(|| anyhow!("no PDF produced"))?;
        gridcraft_engine::io::base64_decode(b64).ok_or_else(|| anyhow!("invalid PDF encoding"))
    }

    /// Like [`to_pdf`], and with `all_sheets` every visible sheet is printed, not just the active one.
    pub fn to_pdf_sheets(bytes: &[u8], ext: &str, all_sheets: bool) -> Result<Vec<u8>> {
        export(&mut open_session(bytes, ext)?, all_sheets)
    }

    /// Widest a column may grow to fit its text (pixels); longer text wraps inside it.
    const MAX_COL_PX: f32 = 360.0;
    /// Papers tried smallest first: (name, short side, long side) in points.
    const PAPERS: [(&str, f32, f32); 5] =
        [("A4", 595.0, 842.0), ("A3", 842.0, 1191.0), ("A2", 1191.0, 1684.0), ("A1", 1684.0, 2384.0), ("A0", 2384.0, 3370.0)];
    /// The least font size (points) a printed table uses; smaller text is raised to it.
    const MIN_FONT_PT: f32 = 8.0;

    /// Whether the A1 range `last` (a single row run such as `B3:D3` or `B3`) ends in the cell just left of `at`.
    fn small_run_extends(last: &str, at: gridcraft_engine::core::CellRef) -> bool {
        use gridcraft_engine::core::{CellRef, RangeRef};
        let end = last.rsplit(':').next().unwrap_or(last);
        match RangeRef::parse(end) {
            Some(r) => r.end.row == at.row && r.end.col + 1 == at.col && CellRef::new(r.end.row, r.end.col) == r.end,
            None => false,
        }
    }

    /// `last` with its end moved to `at` (same row, next column).
    fn small_run_with(last: &str, at: gridcraft_engine::core::CellRef) -> String {
        use gridcraft_engine::core::{CellRef, RangeRef};
        let start = last.split(':').next().unwrap_or(last);
        let first = RangeRef::parse(start).map(|r| r.start).unwrap_or(CellRef::new(at.row, at.col));
        RangeRef::new(first, at).a1()
    }

    /// Sheets with more rows than this keep their column widths but are not wrapped (fitting every row is too slow).
    const MAX_WRAP_ROWS: u32 = 20_000;

    /// The workbook as PDF tables: every visible sheet, each column as wide as its text needs (long text wraps
    /// in a capped column, so every value is shown whole), gridlines drawn, the first row repeated on each page,
    /// and a paper size picked to hold the sheet's width, so the table is not squeezed or cut.
    pub fn to_table_pdf(bytes: &[u8], ext: &str) -> Result<Vec<u8>> {
        to_table_pdf_titled(bytes, ext, None)
    }

    /// [`to_table_pdf`] with the PDF's title set to `title` (a file name without its extension); without one
    /// the title is gridcraft's stand-in name, "Book.xlsx".
    pub fn to_table_pdf_titled(bytes: &[u8], ext: &str, title: Option<&str>) -> Result<Vec<u8>> {
        use gridcraft_engine::core::{CellRef, RangeRef};
        use gridcraft_engine::model::Visibility;
        let mut s = open_session(bytes, ext)?;
        if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
            s.execute_headless("file.properties", json!({"title": t})).map_err(|e| anyhow!("file.properties: {e}"))?;
        }
        let sheets: Vec<String> = {
            let d = s.doc().map_err(|e| anyhow!("workbook: {e}"))?;
            d.wb.sheets.iter().filter(|sh| sh.visibility == Visibility::Visible).map(|sh| sh.name.clone()).collect()
        };
        let run = |s: &mut gridcraft_engine::Session, id: &str, p: serde_json::Value| s.execute_headless(id, p).map_err(|e| anyhow!("{id}: {e}"));
        for name in &sheets {
            run(&mut s, "sheet.activate", json!({"sheet": name}))?;
            let used = {
                let d = s.doc().map_err(|e| anyhow!("workbook: {e}"))?;
                d.wb.sheets.iter().find(|sh| &sh.name == name).and_then(|sh| sh.used_range())
            };
            let Some(used) = used else { continue };
            let (last_col, last_row) = (used.end.col, used.end.row);
            // text smaller than the least size is raised to it (before fitting, so columns fit the larger text)
            let (small, last_col, last_row): (Vec<String>, u32, u32) = {
                let d = s.doc().map_err(|e| anyhow!("workbook: {e}"))?;
                let sh = d.wb.sheets.iter().find(|sh| &sh.name == name).ok_or_else(|| anyhow!("sheet vanished"))?;
                // (row, first column, last column) runs of small text
                let mut runs: Vec<(u32, u32, u32)> = Vec::new();
                // where the data really ends: formatted blank cells and blank text beyond it are not printed
                let mut bounds: Option<(u32, u32)> = None;
                let span = RangeRef::new(CellRef::new(0, 0), CellRef::new(last_row, last_col));
                for (at, cell) in sh.cells.iter_range(span) {
                    if matches!(cell.value, gridcraft_engine::core::Value::Empty) || gridcraft_engine::display::value_text(&d.wb, sh, at).trim().is_empty() {
                        continue;
                    }
                    bounds = Some(bounds.map_or((at.col, at.row), |(c, r)| (c.max(at.col), r.max(at.row))));
                    if d.wb.styles.get(sh.style_id(at)).font.size >= MIN_FONT_PT - 0.01 {
                        continue;
                    }
                    match runs.last_mut() {
                        Some(r) if r.0 == at.row && r.2 + 1 == at.col => r.2 = at.col,
                        _ => runs.push((at.row, at.col, at.col)),
                    }
                }
                let Some((dc, dr)) = bounds else { continue };
                // a merged cell that starts in the data may reach past it
                let (data_c, data_r) = (dc, dr);
                let (mut dc, mut dr) = (dc, dr);
                for m in sh.merges.iter().filter(|m| m.start.col <= data_c && m.start.row <= data_r) {
                    dc = dc.max(m.end.col.min(last_col));
                    dr = dr.max(m.end.row.min(last_row));
                }
                (runs.iter().map(|&(r, c0, c1)| RangeRef::new(CellRef::new(r, c0), CellRef::new(r, c1)).a1()).collect(), dc, dr)
            };
            let raised = !small.is_empty();
            for chunk in small.chunks(100) {
                run(&mut s, "home.fontSize", json!({"sheet": name, "range": chunk.join(","), "size": MIN_FONT_PT}))?;
            }
            run(&mut s, "home.autofitColumnWidth", json!({"sheet": name, "cols": RangeRef::cols(0, last_col).a1()}))?;
            // what the sheet holds: column widths after the fit, columns with no data at all, and cells whose
            // text is smaller than the least size that reads well in print
            let (mut widths, empty_cols): (Vec<f32>, Vec<bool>) = {
                let d = s.doc().map_err(|e| anyhow!("workbook: {e}"))?;
                let sh = d.wb.sheets.iter().find(|sh| &sh.name == name).ok_or_else(|| anyhow!("sheet vanished"))?;
                let mut has_data = vec![false; last_col as usize + 1];
                let span = RangeRef::new(CellRef::new(0, 0), CellRef::new(last_row, last_col));
                for (at, cell) in sh.cells.iter_range(span) {
                    // a cell holding only an empty string or blanks (a formula that gives "") is no data either
                    if matches!(cell.value, gridcraft_engine::core::Value::Empty) || gridcraft_engine::display::value_text(&d.wb, sh, at).trim().is_empty() {
                        continue;
                    }
                    if let Some(f) = has_data.get_mut(at.col as usize) {
                        *f = true;
                    }
                }
                // a merged cell spreads over columns that hold no value of their own
                for m in sh.merges.iter().filter(|m| m.end.col > m.start.col) {
                    for c in m.start.col..=m.end.col.min(last_col) {
                        has_data[c as usize] = true;
                    }
                }
                let empty: Vec<bool> = has_data.iter().map(|h| !h).collect();
                ((0..=last_col).map(|c| sh.col_width(c)).collect(), empty)
            };
            // columns without data are left out (unless that would leave nothing)
            let hide: Vec<bool> = if empty_cols.iter().all(|e| *e) { vec![false; empty_cols.len()] } else { empty_cols };
            for (c, h) in hide.iter().enumerate() {
                if *h {
                    run(&mut s, "home.columnWidth", json!({"sheet": name, "cols": RangeRef::cols(c as u32, c as u32).a1(), "width": 0}))?;
                    widths[c] = 0.0;
                }
            }
            // columns that came out too wide are cut back; their text then wraps
            let mut capped = false;
            for (c, w) in widths.iter().enumerate() {
                if *w > MAX_COL_PX {
                    capped = true;
                    run(&mut s, "home.columnWidth", json!({"sheet": name, "cols": RangeRef::cols(c as u32, c as u32).a1(), "width": MAX_COL_PX}))?;
                }
            }
            if capped && last_row < MAX_WRAP_ROWS {
                let all = RangeRef::new(CellRef::new(0, 0), CellRef::new(last_row, last_col)).a1();
                run(&mut s, "home.wrapText", json!({"sheet": name, "range": all, "on": true}))?;
                run(&mut s, "home.alignTop", json!({"sheet": name, "range": all}))?;
            }
            if (capped || raised) && last_row < MAX_WRAP_ROWS {
                run(&mut s, "home.autofitRowHeight", json!({"sheet": name, "rows": format!("1:{}", last_row + 1)}))?;
            }
            // pixels are 3/4 of a point; the margins take 0.4 in on each side
            let need: f32 = widths.iter().map(|w| w.min(MAX_COL_PX)).sum::<f32>() * 0.75 + 2.0 * 0.4 * 72.0;
            // the smallest paper that holds the width, upright if it fits that way, else turned on its side
            let (paper, landscape) = PAPERS
                .iter()
                .find_map(|&(n, short, long)| if need <= short { Some((n, false)) } else if need <= long { Some((n, true)) } else { None })
                .unwrap_or(("A0", true));
            run(
                &mut s,
                "pageLayout.pageSetup",
                json!({
                    "sheet": name, "paper": paper, "orientation": if landscape { "landscape" } else { "portrait" },
                    "printArea": RangeRef::new(CellRef::new(0, 0), CellRef::new(last_row, last_col)).a1(),
                    "gridlines": true, "fitWidth": 1, "fitHeight": 0,
                    "left": 0.4, "right": 0.4, "top": 0.5, "bottom": 0.5, "titleRows": "1:1",
                }),
            )?;
        }
        export(&mut s, true)
    }

    /// Number of printed pages across the workbook's sheets.
    pub fn page_count(bytes: &[u8], ext: &str) -> Result<usize> {
        super::pdf::page_count(&to_pdf(bytes, ext)?)
    }

    /// Render one printed page (0-based) to PNG; `scale` is pixels per point.
    pub fn render_page_png(bytes: &[u8], ext: &str, index: usize, scale: f64) -> Result<Vec<u8>> {
        super::pdf::render_page_png(&to_pdf(bytes, ext)?, index, scale)
    }

    /// Like [`render_page_png`], but the printed PDF (and its opened form) is kept for the next page.
    pub fn render_page_png_cached(
        key: &str,
        load: impl FnOnce() -> Result<Vec<u8>>,
        ext: &str,
        index: usize,
        scale: f64,
    ) -> Result<Vec<u8>> {
        let printed = super::cached(format!("xlsx|{key}"), || to_pdf(&load()?, ext))?;
        super::pdf::render_page_png_cached(&format!("xlsxpdf|{key}"), || Ok(printed.to_vec()), index, scale)
    }
}

#[cfg(feature = "image-preview")]
pub mod img {
    use std::io::Cursor;

    use anyhow::Result;
    use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

    /// Decode (honouring EXIF orientation), shrink so the longest edge is at most `max_edge`
    /// (never enlarged) and re-encode as PNG.
    pub fn render_png(bytes: &[u8], max_edge: u32) -> Result<Vec<u8>> {
        let mut decoder = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
        // untrusted input: refuse absurd allocations (decompression bombs)
        let mut limits = Limits::default();
        limits.max_alloc = Some(512 * 1024 * 1024);
        decoder.set_limits(limits)?;
        let orientation = decoder.orientation()?;
        let mut img = DynamicImage::from_decoder(decoder)?;
        img.apply_orientation(orientation);
        if img.width().max(img.height()) > max_edge {
            img = img.thumbnail(max_edge, max_edge);
        }
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png)?;
        Ok(out.into_inner())
    }
}
