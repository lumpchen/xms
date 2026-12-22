//! PDF page editing: rotate, insert, delete, extract and reorder pages, with undo.
//!
//! An [`EditSession`] holds a working copy of one PDF in memory. The original file is never
//! touched: the result is written with [`EditSession::save_as`] to a new path. The page
//! operations come from PdfCraft's `pdfcraft-organize` crate.

use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use pdfcraft_edit as edit;
use pdfcraft_engine as eng;
use pdfcraft_model as model;
use pdfcraft_organize as org;
use serde::{Deserialize, Serialize};

/// Page size (points) for a blank page when no neighbouring page gives one: A4.
const DEFAULT_PAGE: (f64, f64) = (595.28, 841.89);

/// Where on the page added text or an image goes.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl Anchor {
    /// (column, row), each 0, 1 or 2 from the left and from the top.
    fn cell(self) -> (u8, u8) {
        match self {
            Anchor::TopLeft => (0, 0),
            Anchor::TopCenter => (1, 0),
            Anchor::TopRight => (2, 0),
            Anchor::MiddleLeft => (0, 1),
            Anchor::Center => (1, 1),
            Anchor::MiddleRight => (2, 1),
            Anchor::BottomLeft => (0, 2),
            Anchor::BottomCenter => (1, 2),
            Anchor::BottomRight => (2, 2),
        }
    }
}

/// Content added to pages (Add content): what the UI sends, as a tagged object.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum AddSpec {
    /// Six text boxes: header left, centre, right, then footer left, centre, right. Tokens such as
    /// `<<1>>`, `<<1 of n>>` and `<<yyyy-mm-dd>>` are expanded per page.
    #[serde(rename_all = "camelCase")]
    HeaderFooter { texts: Vec<String>, font_size: f64, color: [f64; 3], family: String, start_number: u32, replace: bool },
    /// Bates numbering: a running number with prefix and suffix in one of the six header/footer slots.
    #[serde(rename_all = "camelCase")]
    Bates { digits: u32, start: u64, prefix: String, suffix: String, slot: usize, font_size: f64, color: [f64; 3] },
    #[serde(rename_all = "camelCase")]
    Watermark { text: String, font_size: f64, color: [f64; 3], opacity: f64, rotation: f64, behind: bool },
    #[serde(rename_all = "camelCase")]
    Background { color: [f64; 3], opacity: f64 },
    #[serde(rename_all = "camelCase")]
    Text { text: String, size: f64, color: [f64; 3], family: String, bold: bool, italic: bool, anchor: Anchor, margin: f64 },
    /// An image from a file the shell picked (its bytes are given separately).
    #[serde(rename_all = "camelCase")]
    Image { anchor: Anchor, margin: f64, width_percent: f64 },
}

fn family_of(name: &str) -> edit::Family {
    match name.to_ascii_lowercase().as_str() {
        "times" => edit::Family::Times,
        "courier" => edit::Family::Courier,
        _ => edit::Family::Helvetica,
    }
}

fn rgb(c: [f64; 3]) -> [f64; 3] {
    c.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })
}

/// A box of `w × h` in the `anchor` cell of a `page` (display space, origin bottom-left), `margin` from the edges.
fn place(anchor: Anchor, page: (f64, f64), (w, h): (f64, f64), margin: f64) -> [f64; 4] {
    let (col, row) = anchor.cell();
    let x = match col {
        0 => margin,
        1 => (page.0 - w) / 2.0,
        _ => page.0 - margin - w,
    };
    let top = match row {
        0 => page.1 - margin,
        1 => (page.1 + h) / 2.0,
        _ => margin + h,
    };
    [x, top - h, x + w, top]
}

/// One thing on a page that can be picked and changed in the viewer.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageItem {
    /// "text" (a paragraph of the page), "image", "addedText" or "addedImage" (content this editor added).
    pub kind: &'static str,
    /// Position among the items of its kind on the page; what the change operations take.
    pub index: usize,
    /// Box as shown, in points from the bottom-left corner: `[x0, y0, x1, y1]`.
    pub rect: [f64; 4],
    pub text: String,
    pub size: f64,
    pub color: [f64; 3],
    /// "helvetica", "times" or "courier" (a guess for text of the page), and the look of the text.
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// "left", "center", "right" or "justify"
    pub align: String,
}

/// How text is to look; unset fields stay as they are.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextFormat {
    pub family: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub align: Option<String>,
    pub size: Option<f64>,
    pub color: Option<[f64; 3]>,
}

fn align_of(name: &str) -> edit::Align {
    match name {
        "center" => edit::Align::Center,
        "right" => edit::Align::Right,
        "justify" => edit::Align::Justify,
        _ => edit::Align::Left,
    }
}

fn align_name(a: edit::Align) -> &'static str {
    match a {
        edit::Align::Center => "center",
        edit::Align::Right => "right",
        edit::Align::Justify => "justify",
        _ => "left",
    }
}

fn family_name(f: edit::Family) -> &'static str {
    match f {
        edit::Family::Times => "times",
        edit::Family::Courier => "courier",
        _ => "helvetica",
    }
}

/// Everything on one page that can be changed, with the page size as shown.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageItems {
    pub width: f64,
    pub height: f64,
    pub items: Vec<PageItem>,
}

type Matrix = [f64; 6];

fn apply_m(m: Matrix, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn invert(m: Matrix) -> Matrix {
    let det = m[0] * m[3] - m[1] * m[2];
    let det = if det.abs() < 1e-12 { 1.0 } else { det };
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    [a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])]
}

/// The box that holds `r` after mapping its corners through `m`.
fn map_rect(m: Matrix, r: [f64; 4]) -> [f64; 4] {
    let p = [apply_m(m, r[0], r[1]), apply_m(m, r[2], r[3]), apply_m(m, r[0], r[3]), apply_m(m, r[2], r[1])];
    let xs = p.map(|q| q.0);
    let ys = p.map(|q| q.1);
    [
        xs.iter().cloned().fold(f64::MAX, f64::min),
        ys.iter().cloned().fold(f64::MAX, f64::min),
        xs.iter().cloned().fold(f64::MIN, f64::max),
        ys.iter().cloned().fold(f64::MIN, f64::max),
    ]
}

fn area(r: [f64; 4]) -> f64 {
    (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0)
}

/// Whether most of the smaller box lies inside the other.
fn mostly_overlap(a: [f64; 4], b: [f64; 4]) -> bool {
    let i = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    let small = area(a).min(area(b));
    small > 0.0 && area(i) / small > 0.8
}

fn apply_format(t: &mut edit::AddedText, f: &TextFormat) {
    if let Some(v) = &f.family {
        t.family = family_of(v);
    }
    if let Some(v) = f.bold {
        t.bold = v;
    }
    if let Some(v) = f.italic {
        t.italic = v;
    }
    if let Some(v) = &f.align {
        t.align = align_of(v);
    }
    if let Some(v) = f.size.filter(|s| s.is_finite()) {
        t.size = v.clamp(1.0, 400.0);
    }
    if let Some(c) = f.color {
        t.set_color(rgb(c));
    }
}

/// Width and height of every page as shown (crop box, turned by `/Rotate`), in points.
fn sizes_of(d: &eng::Document) -> Vec<(f64, f64)> {
    d.info.pages.iter().map(|p| (f64::from(p.width), f64::from(p.height))).collect()
}

/// The page's view matrix (display to user space) and its size as shown.
fn page_view(d: &eng::Document, page: usize) -> Result<(Matrix, (f64, f64))> {
    let p = d.info.pages.get(page).ok_or_else(|| anyhow!("page {} does not exist", page + 1))?;
    let crop = p.crop.map(f64::from);
    Ok((model::view_matrix_for(i64::from(p.rotation), crop), (f64::from(p.width), f64::from(p.height))))
}

/// The `index`th item added by this editor on `page`.
fn added_at(d: &eng::Document, page: usize, index: usize) -> Result<edit::Added> {
    d.added().iter().filter(|a| a.page == page).nth(index).cloned().ok_or_else(|| anyhow!("that item is gone"))
}

/// A working copy of a PDF with an undo history, kept by PdfCraft's engine (`pdfcraft-engine`): every change is
/// one of its `Edit`s, so history, permission checks, incremental writing and saving behave as in PdfCraft.
pub struct EditSession {
    /// Unique per session; part of the key that caches the rendered form of each revision.
    id: u64,
    /// File the session was opened from; saving over it is refused.
    source: String,
    s: eng::Session,
    doc: eng::DocId,
    /// A number for each state of the document, oldest first; `at` is the one shown. Going back to a state
    /// brings its number back (the engine counts every change, undo included, up).
    revs: Vec<u64>,
    at: usize,
    /// For each state in `revs`, how many engine steps beyond one led to it from the one before (loading the
    /// Chinese font ahead of the text that needs it), so one undo takes back what the user did in one go.
    hidden: Vec<usize>,
    /// Engine steps taken ahead of the edit being made.
    pending: usize,
}

/// The Chinese font bundled with the app: LXGW WenKai Lite (SIL Open Font Licence, see `assets/fonts`). The
/// engine only embeds fonts that declare an open licence; the standard fonts cannot draw Chinese.
#[cfg(feature = "pdf-edit")]
static CJK_FONT: &[u8] = include_bytes!("../../../assets/fonts/LXGWWenKaiLite-Regular.ttf");

/// Whether `text` holds characters (Chinese, Japanese, Korean, full-width forms...) the standard fonts lack.
fn needs_cjk(text: &str) -> bool {
    text.chars().any(|c| (c as u32) >= 0x2E80)
}

fn err<E: std::fmt::Display>(e: E) -> anyhow::Error {
    anyhow!("{e}")
}

/// Width and height of an image file in pixels, read from its header.
fn image_size(bytes: &[u8]) -> Option<(f64, f64)> {
    let r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let (w, h) = r.into_dimensions().ok()?;
    (w > 0 && h > 0).then_some((w as f64, h as f64))
}

impl EditSession {
    /// Open the PDF at `path` for editing.
    pub fn open(id: u64, path: &str) -> Result<Self> {
        let bytes = crate::unlock::bytes_or_read(Path::new(path)).with_context(|| format!("cannot read {path}"))?;
        let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "document.pdf".into());
        let mut s = eng::Session::new();
        let doc = s.open(name, Some(path.to_string()), Arc::new(bytes), None).map_err(|e| anyhow!("cannot open PDF: {e}"))?;
        let me = Self { id, source: path.to_string(), s, doc, revs: vec![0], at: 0, hidden: vec![0], pending: 0 };
        if let Some(why) = &me.d().read_only_reason {
            return Err(anyhow!("this PDF cannot be edited: {why}"));
        }
        if me.d().info.pages.is_empty() {
            return Err(anyhow!("the PDF has no pages"));
        }
        Ok(me)
    }

    /// Protect the document with passwords, written by the next save. `open_password` is asked for to open the file;
    /// `owner_password` is needed to change the restrictions, which only take effect when it is set. Without
    /// either there is nothing to do.
    pub fn protect(&mut self, open_password: Option<String>, owner_password: Option<String>, allow_print: bool, allow_copy: bool, allow_edit: bool) -> Result<()> {
        let open_password = open_password.filter(|p| !p.is_empty());
        let owner_password = owner_password.filter(|p| !p.is_empty());
        if open_password.is_none() && owner_password.is_none() {
            return Err(anyhow!("enter a password to open the document, a permissions password, or both"));
        }
        let restricts = !allow_print || !allow_copy || !allow_edit;
        if restricts && owner_password.is_none() {
            return Err(anyhow!("a permissions password is needed to restrict printing, copying or editing"));
        }
        let protection = eng::Protection {
            open_password,
            permissions_password: owner_password,
            printing: if allow_print { eng::Printing::High } else { eng::Printing::None },
            changes: if allow_edit { eng::Changes::AnyExceptExtract } else { eng::Changes::None },
            copy: allow_copy,
            ..Default::default()
        };
        self.run(eng::Edit::Protect(protection))
    }

    /// Path of the PDF the session was opened from.
    pub fn source(&self) -> &str {
        &self.source
    }

    fn d(&self) -> &eng::Document {
        self.s.get(self.doc).expect("the session's document stays open")
    }

    fn run(&mut self, edit: eng::Edit) -> Result<()> {
        self.s.apply(self.doc, edit).map_err(err)?;
        let next = self.revs.iter().max().map_or(1, |m| m + 1);
        self.revs.truncate(self.at + 1);
        self.hidden.truncate(self.at + 1);
        self.revs.push(next);
        self.hidden.push(std::mem::take(&mut self.pending));
        self.at += 1;
        Ok(())
    }

    /// The page font resource that draws Chinese, loading the bundled font into the page first when needed.
    fn cjk_resource(&mut self, page: usize) -> Result<String> {
        let find = |d: &eng::Document| d.text_editor_fonts(page).into_iter().find(|f| f.bytes.as_slice() == CJK_FONT).map(|f| f.resource);
        if let Some(r) = find(self.d()) {
            return Ok(r);
        }
        self.s.apply(self.doc, eng::Edit::RegisterTextFont { page, bytes: Arc::new(CJK_FONT.to_vec()) }).map_err(err)?;
        self.pending += 1;
        find(self.d()).ok_or_else(|| anyhow!("the Chinese font could not be loaded"))
    }

    /// Identifies the current state of the document, for render caching.
    pub fn revision(&self) -> u64 {
        self.revs[self.at]
    }

    pub fn page_count(&self) -> Result<usize> {
        Ok(self.d().info.pages.len())
    }

    /// `/Rotate` of every page, normalised to 0, 90, 180 or 270.
    pub fn rotations(&self) -> Result<Vec<i64>> {
        Ok(self.d().info.pages.iter().map(|p| i64::from(p.rotation).rem_euclid(360)).collect())
    }

    pub fn can_undo(&self) -> bool {
        self.at > 0
    }

    pub fn can_redo(&self) -> bool {
        self.at + 1 < self.revs.len()
    }

    pub fn undo(&mut self) {
        if self.can_undo() {
            for _ in 0..=self.hidden[self.at] {
                let _ = self.s.undo(self.doc);
            }
            self.at -= 1;
        }
    }

    pub fn redo(&mut self) {
        if self.can_redo() {
            for _ in 0..=self.hidden[self.at + 1] {
                let _ = self.s.redo(self.doc);
            }
            self.at += 1;
        }
    }

    /// Rotate pages by a multiple of 90° (positive = clockwise).
    pub fn rotate(&mut self, pages: &[usize], degrees: i64) -> Result<()> {
        if pages.is_empty() {
            return Ok(());
        }
        self.run(eng::Edit::RotatePages { pages: pages.to_vec(), degrees })
    }

    /// Delete pages; the last remaining page cannot be deleted.
    pub fn delete(&mut self, pages: &[usize]) -> Result<()> {
        if pages.is_empty() {
            return Ok(());
        }
        self.run(eng::Edit::DeletePages { pages: pages.to_vec() })
    }

    /// Move `pages` (keeping their relative order) so that they start at position `to` of the
    /// resulting document.
    pub fn move_pages(&mut self, pages: &[usize], to: usize) -> Result<()> {
        if pages.is_empty() {
            return Ok(());
        }
        self.run(eng::Edit::MovePages { pages: pages.to_vec(), to })
    }

    /// Insert a blank page at position `at` (0 = first), sized like the page before it (or the
    /// one after when inserting first).
    pub fn insert_blank(&mut self, at: usize) -> Result<()> {
        let pages = &self.d().info.pages;
        let like = at.checked_sub(1).filter(|i| *i < pages.len()).or(if pages.is_empty() { None } else { Some(0) });
        let (w, h) = like.map(|i| (f64::from(pages[i].width), f64::from(pages[i].height))).unwrap_or(DEFAULT_PAGE);
        let (width, height) = if w > 1.0 && h > 1.0 { (w, h) } else { DEFAULT_PAGE };
        self.run(eng::Edit::InsertBlankPage { at, width, height })
    }

    /// Insert pages of another PDF (`src_bytes`, named `title` for its bookmark) at position `at`.
    /// `src_pages` are 0-based indices into that file, or `None` for all of its pages.
    pub fn insert_pdf(&mut self, at: usize, title: &str, src_bytes: Vec<u8>, src_pages: Option<&[usize]>) -> Result<usize> {
        if src_pages.is_some_and(<[usize]>::is_empty) {
            return Err(anyhow!("no pages to insert"));
        }
        let before = self.page_count()?;
        self.run(eng::Edit::InsertPagesFrom {
            name: title.to_string(),
            bytes: Arc::new(src_bytes),
            pages: src_pages.map(<[usize]>::to_vec),
            at,
            field_conflicts: org::FieldConflicts::Rename,
        })?;
        Ok(self.page_count()?.saturating_sub(before))
    }

    /// Add content to `pages` (0-based): header/footer, Bates numbers, watermark, background, text or an image.
    /// `image` is the picture file for [`AddSpec::Image`] as (file name, bytes). Atomic: on error nothing changes.
    pub fn add_content(&mut self, pages: &[usize], spec: &AddSpec, image: Option<(String, Vec<u8>)>) -> Result<()> {
        if pages.is_empty() {
            return Err(anyhow!("no pages selected"));
        }
        let sizes = sizes_of(self.d());
        if let Some(p) = pages.iter().find(|p| **p >= sizes.len()) {
            return Err(anyhow!("page {} does not exist", p + 1));
        }
        let pages = pages.to_vec();
        match spec {
            AddSpec::HeaderFooter { texts, font_size, color, family, start_number, replace } => {
                let mut text: [String; 6] = Default::default();
                for (slot, t) in text.iter_mut().zip(texts) {
                    *slot = t.clone();
                }
                if text.iter().all(|t| t.trim().is_empty()) {
                    return Err(anyhow!("type some header or footer text first"));
                }
                let settings = edit::HeaderFooter {
                    text,
                    font: family_of(family),
                    font_size: font_size.clamp(1.0, 144.0),
                    color: rgb(*color),
                    start_number: *start_number,
                    ..Default::default()
                };
                self.run(eng::Edit::AddHeaderFooter { pages, settings, replace: *replace })
            }
            AddSpec::Bates { digits, start, prefix, suffix, slot, font_size, color } => {
                if *slot >= 6 {
                    return Err(anyhow!("choose where the Bates number goes"));
                }
                if prefix.contains(['#', '<', '>']) || suffix.contains(['#', '<', '>']) {
                    return Err(anyhow!("the prefix and suffix cannot contain # < or >"));
                }
                let mut text: [String; 6] = Default::default();
                text[*slot] = format!("<<Bates Number#{}#{}#{}#{}>>", (*digits).clamp(1, 12), start, prefix, suffix);
                let settings = edit::HeaderFooter { text, font_size: font_size.clamp(1.0, 144.0), color: rgb(*color), ..Default::default() };
                self.run(eng::Edit::AddHeaderFooter { pages, settings, replace: false })
            }
            AddSpec::Watermark { text, font_size, color, opacity, rotation, behind } => {
                if text.trim().is_empty() {
                    return Err(anyhow!("type the watermark text first"));
                }
                let settings = edit::Watermark {
                    text: text.clone(),
                    font_size: if font_size.is_finite() { font_size.max(0.0) } else { 0.0 },
                    color: rgb(*color),
                    opacity: opacity.clamp(0.0, 1.0),
                    rotation: if rotation.is_finite() { *rotation } else { 0.0 },
                    behind: *behind,
                    ..Default::default()
                };
                self.run(eng::Edit::AddWatermark { pages, settings, replace: false, file: None })
            }
            AddSpec::Background { color, opacity } => {
                let settings = edit::Background { color: rgb(*color), opacity: opacity.clamp(0.0, 1.0), ..Default::default() };
                self.run(eng::Edit::AddBackground { pages, settings, replace: true, file: None })
            }
            AddSpec::Text { text, size, color, family, bold, italic, anchor, margin } => {
                if text.trim().is_empty() {
                    return Err(anyhow!("type the text first"));
                }
                let size = size.clamp(1.0, 400.0);
                let margin = margin.max(0.0);
                let h = text.lines().count().max(1) as f64 * size * 1.2;
                let align = match anchor.cell().0 {
                    0 => edit::Align::Left,
                    1 => edit::Align::Center,
                    _ => edit::Align::Right,
                };
                let mut edits = Vec::new();
                for &p in &pages {
                    let page = sizes[p];
                    // a full-width box, so the alignment places the text and only very long lines wrap
                    let w = (page.0 - 2.0 * margin).max(10.0);
                    let mut rect = place(*anchor, page, (w, h), margin);
                    rect[0] = margin.min(page.0 / 2.0);
                    rect[2] = rect[0] + w;
                    let text = edit::AddedText {
                        rect,
                        text: text.clone(),
                        family: family_of(family),
                        bold: *bold,
                        italic: *italic,
                        size,
                        color: rgb(*color),
                        align,
                        ..Default::default()
                    };
                    edits.push(eng::Edit::AddText { page: p, text });
                }
                self.run(eng::Edit::Batch { label: "Add text".into(), edits })
            }
            AddSpec::Image { anchor, margin, width_percent } => {
                let (name, bytes) = image.ok_or_else(|| anyhow!("choose an image first"))?;
                let (iw, ih) = image_size(&bytes).ok_or_else(|| anyhow!("cannot read that picture"))?;
                let margin = margin.max(0.0);
                let bytes = Arc::new(bytes);
                let mut edits = Vec::new();
                for &p in &pages {
                    let page = sizes[p];
                    let avail = ((page.0 - 2.0 * margin).max(10.0), (page.1 - 2.0 * margin).max(10.0));
                    let mut w = (page.0 * width_percent.clamp(1.0, 100.0) / 100.0).min(avail.0);
                    let mut h = w * ih / iw;
                    if h > avail.1 {
                        h = avail.1;
                        w = h * iw / ih;
                    }
                    let rect = Some(place(*anchor, page, (w, h), margin));
                    edits.push(eng::Edit::AddImage { page: p, rect, name: name.clone(), bytes: bytes.clone() });
                }
                self.run(eng::Edit::Batch { label: "Add image".into(), edits })
            }
        }
    }

    /// What on `page` can be picked and changed: its text paragraphs and pictures, and the items added
    /// with this editor (only those unless `all`; reading a page's own text is the slow part). Boxes are as shown
    /// (after the page's rotation).
    pub fn page_items(&self, page: usize, all: bool) -> Result<PageItems> {
        let d = self.d();
        let (view, (width, height)) = page_view(d, page)?;
        let to_display = |r: [f64; 4]| map_rect(invert(view), r);
        let added: Vec<edit::Added> = d.added().iter().filter(|a| a.page == page).cloned().collect();
        let covered = |text: bool, r: [f64; 4]| added.iter().any(|a| matches!(a.content, edit::Content::Text(_)) == text && mostly_overlap(a.content.rect(), r));
        let blocks = if all { d.text_blocks(page) } else { Vec::new() };
        let images = if all { d.page_images(page) } else { Vec::new() };
        let mut items = Vec::new();
        for (i, b) in blocks.into_iter().enumerate() {
            let rect = to_display(b.rect);
            if b.invisible || covered(true, rect) {
                continue;
            }
            let base = b.base_font.to_ascii_lowercase();
            let family = if base.contains("times") || base.contains("serif") { "times" } else if base.contains("cour") || base.contains("mono") { "courier" } else { "helvetica" };
            items.push(PageItem { kind: "text", index: i, rect, text: b.editor_text, size: b.size, color: b.color, family: family.into(), bold: b.bold, italic: b.italic, align: "left".into() });
        }
        for (i, im) in images.into_iter().enumerate() {
            let rect = to_display(im.rect);
            if covered(false, rect) {
                continue;
            }
            items.push(PageItem { kind: "image", index: i, rect, text: String::new(), size: 0.0, color: [0.0; 3], family: String::new(), bold: false, italic: false, align: String::new() });
        }
        for (i, a) in added.into_iter().enumerate() {
            items.push(match a.content {
                edit::Content::Text(t) => PageItem {
                    kind: "addedText",
                    index: i,
                    rect: t.rect,
                    text: t.text,
                    size: t.size,
                    color: t.color,
                    family: family_name(t.family).into(),
                    bold: t.bold,
                    italic: t.italic,
                    align: align_name(t.align).into(),
                },
                edit::Content::Image(im) => PageItem { kind: "addedImage", index: i, rect: im.rect, text: String::new(), size: 0.0, color: [0.0; 3], family: String::new(), bold: false, italic: false, align: String::new() },
            });
        }
        Ok(PageItems { width, height, items })
    }

    /// Retype a text item and restyle it (`fmt` fields left unset stay as they are). Text of the page keeps
    /// its font where that can show the new text, otherwise Helvetica is used.
    pub fn item_set_text(&mut self, page: usize, kind: &str, index: usize, text: &str, fmt: &TextFormat) -> Result<()> {
        match kind {
            "text" => {
                let blocks = self.d().text_blocks(page);
                let b = blocks.get(index).ok_or_else(|| anyhow!("that text is gone"))?;
                let mut style = edit::BlockStyle {
                    size: fmt.size.filter(|s| s.is_finite()).map(|s| s.clamp(1.0, 400.0)),
                    color: fmt.color.map(rgb),
                    align: fmt.align.as_deref().map(align_of),
                    ..Default::default()
                };
                if needs_cjk(text) {
                    style.resource = Some(self.cjk_resource(page)?);
                } else if fmt.family.is_some() || fmt.italic.is_some() {
                    let guess = b.base_font.to_ascii_lowercase();
                    let fam = match fmt.family.as_deref() {
                        Some(f) => family_of(f),
                        None if guess.contains("times") => edit::Family::Times,
                        None if guess.contains("cour") => edit::Family::Courier,
                        None => edit::Family::Helvetica,
                    };
                    style.family = Some((fam, fmt.bold.unwrap_or(b.bold), fmt.italic.unwrap_or(b.italic)));
                } else {
                    style.bold = fmt.bold;
                }
                self.run(eng::Edit::EditTextBlock { page, block: index, text: text.to_string(), style })
            }
            "addedText" => {
                let a = added_at(self.d(), page, index)?;
                let edit::Content::Text(mut t) = a.content else { return Err(anyhow!("that item is not text")) };
                t.text = text.to_string();
                apply_format(&mut t, fmt);
                t.font_resource = needs_cjk(text).then(|| self.cjk_resource(page)).transpose()?;
                self.run(eng::Edit::UpdateContent { page, index, content: edit::Content::Text(t) })
            }
            _ => Err(anyhow!("that item has no text")),
        }
    }

    /// Remove an item from the page.
    pub fn item_delete(&mut self, page: usize, kind: &str, index: usize) -> Result<()> {
        match kind {
            "text" => self.run(eng::Edit::EditTextBlock { page, block: index, text: String::new(), style: edit::BlockStyle::default() }),
            "image" => self.run(eng::Edit::EditPageImage { page, index, change: eng::ImageEdit::Delete }),
            "addedText" | "addedImage" => self.run(eng::Edit::DeleteContent { page, index }),
            _ => Err(anyhow!("unknown item")),
        }
    }

    /// Move an item (text of the page only moves) or, for pictures and added items, move and resize it
    /// to `rect`, a box as shown.
    pub fn item_place(&mut self, page: usize, kind: &str, index: usize, rect: [f64; 4]) -> Result<()> {
        if rect.iter().any(|v| !v.is_finite()) {
            return Err(anyhow!("bad position"));
        }
        let (view, _) = page_view(self.d(), page)?;
        let rect = [rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])];
        match kind {
            "text" => {
                let blocks = self.d().text_blocks(page);
                let b = blocks.get(index).ok_or_else(|| anyhow!("that text is gone"))?;
                let to = map_rect(view, rect);
                let offset = [to[0] - b.rect[0], to[1] - b.rect[1]];
                if offset[0].abs() < 1e-6 && offset[1].abs() < 1e-6 {
                    return Ok(());
                }
                let style = edit::BlockStyle { offset: Some(offset), ..Default::default() };
                self.run(eng::Edit::EditTextBlock { page, block: index, text: b.editor_text.clone(), style })
            }
            "image" => self.run(eng::Edit::EditPageImage { page, index, change: eng::ImageEdit::Move(map_rect(view, rect)) }),
            "addedText" | "addedImage" => {
                let a = added_at(self.d(), page, index)?;
                self.run(eng::Edit::UpdateContent { page, index, content: a.content.with_rect(rect) })
            }
            _ => Err(anyhow!("unknown item")),
        }
    }

    /// Draw another picture (`name`, `bytes`) in place of a picture on the page.
    pub fn image_replace(&mut self, page: usize, kind: &str, index: usize, name: &str, bytes: &[u8]) -> Result<()> {
        let (name, bytes) = (name.to_string(), Arc::new(bytes.to_vec()));
        match kind {
            "image" => self.run(eng::Edit::EditPageImage { page, index, change: eng::ImageEdit::Replace { name, bytes } }),
            "addedImage" => self.run(eng::Edit::ReplaceImage { page, index, name, bytes }),
            _ => Err(anyhow!("that item is not a picture")),
        }
    }

    /// Add a text box to `page` at `rect` (a box as shown, from the bottom-left): a click (an empty box)
    /// makes a default-width box whose top-left is the click, a dragged box sets the width.
    pub fn add_text_at(&mut self, page: usize, rect: [f64; 4], text: &str, fmt: &TextFormat) -> Result<()> {
        if rect.iter().any(|v| !v.is_finite()) || text.trim().is_empty() {
            return Err(anyhow!("type some text first"));
        }
        let (_, (pw, ph)) = page_view(self.d(), page)?;
        let size = fmt.size.filter(|s| s.is_finite()).unwrap_or(14.0).clamp(1.0, 400.0);
        let (x0, x1) = (rect[0].min(rect[2]), rect[0].max(rect[2]));
        let top = rect[1].max(rect[3]).min(ph);
        let w = if x1 - x0 < 20.0 { 200.0 } else { x1 - x0 }.min(pw);
        let x0 = x0.min(pw - w).max(0.0);
        let h = text.lines().count().max(1) as f64 * size * 1.2;
        let bottom = (top - h).max(0.0);
        let mut item = edit::AddedText { rect: [x0, bottom, x0 + w, bottom + h], text: text.to_string(), size, ..Default::default() };
        apply_format(&mut item, fmt);
        if needs_cjk(text) {
            item.font_resource = Some(self.cjk_resource(page)?);
        }
        self.run(eng::Edit::AddText { page, text: item })
    }

    /// Add a picture to `page`: a click (an empty box) puts its top-left there at a quarter of the page's
    /// width; a dragged box holds it at its own proportions.
    pub fn add_image_at(&mut self, page: usize, rect: [f64; 4], name: &str, bytes: &[u8]) -> Result<()> {
        if rect.iter().any(|v| !v.is_finite()) {
            return Err(anyhow!("bad position"));
        }
        let (_, (pw, ph)) = page_view(self.d(), page)?;
        let (iw, ih) = image_size(bytes).ok_or_else(|| anyhow!("cannot read that picture"))?;
        let (x0, x1) = (rect[0].min(rect[2]), rect[0].max(rect[2]));
        let (y0, y1) = (rect[1].min(rect[3]), rect[1].max(rect[3]));
        let (mut w, mut h) = if x1 - x0 > 12.0 && y1 - y0 > 12.0 { (x1 - x0, y1 - y0) } else { (pw / 4.0, pw / 4.0 * ih / iw) };
        // keep the picture's proportions inside the box
        if w * ih > h * iw {
            w = h * iw / ih;
        } else {
            h = w * ih / iw;
        }
        let (w, h) = if h > ph { (ph * iw / ih, ph) } else { (w, h) };
        let left = x0.min(pw - w).max(0.0);
        let top = y1.min(ph).max(h);
        self.run(eng::Edit::AddImage { page, rect: Some([left, top - h, left + w, top]), name: name.to_string(), bytes: Arc::new(bytes.to_vec()) })
    }

    /// The PDF of the current state.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(self.s.save_bytes(self.doc).map_err(err)?.to_vec())
    }

    /// A new PDF holding only `pages` of the current state (Extract Pages).
    pub fn extract_bytes(&self, pages: &[usize]) -> Result<Vec<u8>> {
        if pages.is_empty() {
            return Err(anyhow!("no pages selected"));
        }
        Ok(self.s.extract(self.doc, pages).map_err(err)?.to_vec())
    }

    /// Render one page of the current state to PNG.
    pub fn render(&self, page: usize, scale: f64) -> Result<Vec<u8>> {
        let key = format!("edit|{}|{}", self.id, self.revision());
        let shown = self.d().display.clone();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::preview::pdf::render_page_png_cached(&key, || Ok(shown.to_vec()), page, scale)
        }))
        .map_err(|_| anyhow!("renderer panicked"))?
    }

    /// Write `bytes` to `path` without ever replacing the file the session was opened from.
    /// The data goes to a temporary file in the same folder first, so a failure leaves no partial file.
    pub fn write_new_file(&self, path: &str, bytes: &[u8]) -> Result<()> {
        let target = Path::new(path);
        if same_file(target, Path::new(&self.source)) {
            return Err(anyhow!("choose a new file name: the original PDF is never overwritten"));
        }
        let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        let tmp = dir.join(format!(".xms-save-{}.tmp", self.id));
        std::fs::write(&tmp, bytes).with_context(|| format!("cannot write {}", tmp.display()))?;
        std::fs::rename(&tmp, target).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            anyhow!("cannot save {path}: {e}")
        })
    }

    /// Save the current state as a new PDF at `path`.
    pub fn save_as(&self, path: &str) -> Result<()> {
        self.write_new_file(path, &self.to_bytes()?)
    }

    /// Save only `pages` of the current state as a new PDF at `path`.
    pub fn extract_to(&self, pages: &[usize], path: &str) -> Result<()> {
        self.write_new_file(path, &self.extract_bytes(pages)?)
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Where the copy of `src` with an edit goes: next to it, as `name.<tag>.pdf` (`name.<tag>-2.pdf`… when taken).
pub fn copy_path(src: &Path, tag: &str) -> std::path::PathBuf {
    let dir = src.parent().unwrap_or_else(|| Path::new("."));
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{stem}.{tag}.pdf") } else { format!("{stem}.{tag}-{n}.pdf") };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

/// Adds the watermark of `plan` to every page of the PDF `src` and saves the result as a new file next
/// to it (see [`copy_path`]). `src` itself is never changed. Returns the new file.
pub fn watermark_copy(src: &Path, plan: &crate::ai_edit::WatermarkPlan) -> Result<std::path::PathBuf> {
    let plan = plan.clone().checked()?;
    let mut s = EditSession::open(0, &src.to_string_lossy())?;
    let pages: Vec<usize> = (0..s.page_count()?).collect();
    s.add_content(
        &pages,
        &AddSpec::Watermark { text: plan.text, font_size: plan.font_size, color: plan.color, opacity: plan.opacity, rotation: plan.rotation, behind: plan.behind },
        None,
    )?;
    let out = copy_path(src, "watermarked");
    s.save_as(&out.to_string_lossy())?;
    Ok(out)
}

/// Overlay samples per point of page: how fine the texture of a forensic watermark is drawn.
const FORENSIC_PX_PER_PT: f64 = 1.5;

/// Saves a copy of the PDF `src` as `out` with the forensic (invisible) watermark of delivery `id` on every page: a
/// faint texture, made with `key`, from which the ID can be read back from a screenshot (see [`crate::forensic`]).
/// `strength` is the texture's size in levels out of 255; 2.5 to 3 is a good start. `src` is never changed.
pub fn forensic_copy(src: &Path, out: &Path, id: u32, key: &[u8], strength: f32) -> Result<()> {
    let mut s = EditSession::open(0, &src.to_string_lossy())?;
    forensic_apply(&mut s, id, key, strength)?;
    s.save_as(&out.to_string_lossy())
}

/// Adds the forensic watermark of delivery `id` to every page of an open session, as one undoable edit per page size
/// and kind of background: light pages are darkened a little, dark ones (a black cover) are brightened a little.
pub fn forensic_apply(s: &mut EditSession, id: u32, key: &[u8], strength: f32) -> Result<()> {
    let sizes = sizes_of(s.d());
    let mut kinds: Vec<(usize, crate::forensic::Polarity)> = Vec::new();
    // (drawn uncached: the render cache is keyed by session id, which is 0 for every copy made without the app)
    let shown = s.to_bytes()?;
    for i in 0..sizes.len() {
        // a small picture of the page tells its background; a page that cannot be drawn is treated as white
        let bg = crate::preview::pdf::render_page_png(&shown, i, 0.25)
            .ok()
            .and_then(|png| image::load_from_memory(&png).ok())
            .map(|img| crate::forensic::page_background(&img.to_luma8().as_raw().iter().map(|v| *v as f32).collect::<Vec<_>>()))
            .unwrap_or(255.0);
        kinds.push((i, crate::forensic::Polarity::for_background(bg)));
    }
    // pages of one size and polarity share one overlay
    let mut done: Vec<((f64, f64), bool)> = Vec::new();
    for (i, pol) in &kinds {
        let size = sizes[*i];
        if done.contains(&(size, pol.brighten)) {
            continue;
        }
        done.push((size, pol.brighten));
        let pages: Vec<usize> = kinds.iter().filter(|(p, q)| sizes[*p] == size && q.brighten == pol.brighten).map(|(p, _)| *p).collect();
        let (w, h) = ((size.0 * FORENSIC_PX_PER_PT).round().max(TILE_MIN) as usize, (size.1 * FORENSIC_PX_PER_PT).round().max(TILE_MIN) as usize);
        let png = crate::forensic::overlay_png_for(w, h, id, key, strength, *pol)?;
        s.add_content(&pages, &AddSpec::Image { anchor: Anchor::Center, margin: 0.0, width_percent: 100.0 }, Some((format!("delivery-{i}.png"), png)))?;
    }
    Ok(())
}

const TILE_MIN: f64 = 16.0;

#[cfg(test)]
mod protect_tests {
    use super::*;

    fn blank(dir: &Path) -> String {
        let p = dir.join("plain.pdf");
        let mut s = EditSession::open(1, "tests/fixtures/sample.pdf").unwrap();
        let _ = &mut s;
        std::fs::copy("tests/fixtures/sample.pdf", &p).unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn a_protected_copy_asks_for_its_password_and_unlocks_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let src = blank(dir.path());
        let mut s = EditSession::open(1, &src).unwrap();
        s.protect(Some("open-me".into()), None, true, true, true).unwrap();
        let out = dir.path().join("locked.pdf");
        s.save_as(out.to_str().unwrap()).unwrap();

        let ex = crate::extract::extract(&out, "pdf", &crate::extract::ocr::OcrConfig::disabled()).unwrap();
        assert_eq!(ex.status, "protected");
        assert!(crate::unlock::unlock_pdf(&out, "wrong").is_err());
        crate::unlock::unlock_pdf(&out, "open-me").unwrap();
        let ex = crate::extract::extract(&out, "pdf", &crate::extract::ocr::OcrConfig::disabled()).unwrap();
        assert_eq!(ex.status, "ok");
        assert!(ex.text.split_whitespace().count() > 3, "text of the unlocked copy: {:?}", ex.text);
    }
}
