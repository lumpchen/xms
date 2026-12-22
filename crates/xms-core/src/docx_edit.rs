//! Editing a Word (.docx) document in place on its page, like a word processor: a caret and a selection,
//! typing, deleting, Enter, the arrow keys, and character and paragraph formatting. The working copy lives
//! here, every change is a step that can be undone, and a new file is written on request. The original is
//! never changed.
//!
//! Positions come from the page layout (a click at a point on a page is a position in the text), so the page
//! the person sees and the text edited are always the same thing.

use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use wordcraft_doc::fill::Fill;
use wordcraft_doc::para::{Anchor, Float, InlineObject, Wrap, OBJ};
use wordcraft_doc::{Align, CharProps, Document, Path, Pos, Rgb, StoryRef, TextColor};
use wordcraft_layout::{DocLayout, LayoutCache, LayoutOptions};

/// Steps kept for undo.
const MAX_UNDO: usize = 80;
/// Longest text handed back for copying, in characters.
const MAX_COPY_CHARS: usize = 200_000;

#[derive(Debug, Clone, Serialize)]
pub struct CaretBox {
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct RectBox {
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// The formatting at the caret (or the start of the selection), for the toolbar.
#[derive(Debug, Clone, Serialize)]
pub struct FormatState {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub size: f32,
    pub font: String,
    /// `#rrggbb`
    pub color: String,
    /// background colour of the text, `#rrggbb`, if it has one
    pub highlight: Option<String>,
    /// left, center, right or justify
    pub align: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocxState {
    pub pages: usize,
    /// changes whenever the document does
    pub revision: u64,
    pub can_undo: bool,
    pub can_redo: bool,
    pub caret: Option<CaretBox>,
    /// highlight rectangles of the selection
    pub rects: Vec<RectBox>,
    pub has_selection: bool,
    pub selected_text: String,
    pub format: FormatState,
    /// the table the caret is in
    pub table: Option<TableInfo>,
    /// the picture or shape that is selected
    pub object: Option<ObjectInfo>,
}

/// A frame on a page, points.
#[derive(Clone, Copy)]
struct Frame {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// The table the caret is in: its size and the cell (grid column, from 0) it is in.
#[derive(Debug, Clone, Serialize)]
pub struct TableInfo {
    pub rows: usize,
    pub cols: usize,
    pub row: usize,
    pub col: usize,
}

/// The selected picture or shape: where it is on its page (points, before rotation) and what it is.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectInfo {
    pub page: usize,
    /// `picture`, `shape`, `group` or `other`
    pub kind: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub rot: f32,
    pub crop: Option<[f32; 4]>,
    pub editing: bool,
    /// it can be dragged to another place (it floats rather than sits in a line of text)
    pub floating: bool,
    /// `inline`, `square`, `tight`, `through`, `topbottom`, `behind` or `front`
    pub wrap: String,
}

/// Formatting chosen with nothing selected: it goes on what is typed next.
#[derive(Debug, Clone, Default)]
struct Pending {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    size: Option<f32>,
    font: Option<String>,
    color: Option<Rgb>,
    shading: Option<Option<Rgb>>,
}

impl Pending {
    fn apply(&self, p: &mut CharProps) {
        if let Some(v) = self.bold {
            p.bold = Some(v);
        }
        if let Some(v) = self.italic {
            p.italic = Some(v);
        }
        if let Some(v) = self.underline {
            p.underline = Some(if v { wordcraft_doc::props::Underline::Single } else { wordcraft_doc::props::Underline::None });
        }
        if let Some(v) = self.size {
            p.size = Some(v);
        }
        if let Some(v) = &self.font {
            p.font = Some(v.clone());
        }
        if let Some(v) = self.color {
            p.color = Some(TextColor::Rgb(v));
        }
        if let Some(v) = self.shading {
            p.shading = v;
        }
    }
}

pub struct DocxSession {
    source: String,
    doc: Document,
    cache: LayoutCache,
    layout: Option<DocLayout>,
    undo: Vec<Document>,
    redo: Vec<Document>,
    revision: u64,
    anchor: Pos,
    focus: Pos,
    /// the x the caret keeps when moving up and down
    goal_x: Option<f32>,
    pending: Pending,
    /// the last change was typing at the caret: the next typed character joins the same undo step
    typing: bool,
    /// the picture or shape selected: its story, paragraph and byte offset, and the page it was found on
    obj: Option<(StoryRef, Path, usize)>,
    obj_page: usize,
    /// a drawing was changed: the layout cache must be dropped when it is undone or redone too
    drawings_edited: bool,
}

fn rgb_hex(c: Rgb) -> String {
    format!("#{}", c.hex().to_lowercase())
}

fn char_len(s: &str) -> usize {
    s.chars().count()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl DocxSession {
    pub fn open(path: &str) -> Result<Self> {
        let bytes = crate::unlock::bytes_or_read(std::path::Path::new(path))?;
        let doc = wordcraft_docx::read(&bytes).map_err(|e| anyhow!("docx read: {e}"))?;
        let start = doc.start_of(StoryRef::Body);
        Ok(Self {
            source: path.to_string(),
            doc,
            cache: LayoutCache::new(),
            layout: None,
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
            anchor: start.clone(),
            focus: start,
            goal_x: None,
            pending: Pending::default(),
            typing: false,
            obj: None,
            obj_page: 0,
            drawings_edited: false,
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    fn layout(&mut self) -> &DocLayout {
        if self.layout.is_none() {
            let opts = LayoutOptions { output_page_refs: true, ..Default::default() };
            self.layout = Some(wordcraft_layout::layout(&self.doc, &mut self.cache, &opts));
        }
        self.layout.as_ref().expect("laid out above")
    }

    fn has_selection(&self) -> bool {
        self.anchor != self.focus
    }

    fn ordered(&self) -> (Pos, Pos) {
        if self.anchor <= self.focus {
            (self.anchor.clone(), self.focus.clone())
        } else {
            (self.focus.clone(), self.anchor.clone())
        }
    }

    /// The caret and selection kept inside the document (after an undo, say).
    fn clamp_selection(&mut self) {
        self.anchor = self.doc.clamp(&self.anchor);
        self.focus = self.doc.clamp(&self.focus);
    }

    fn selected_text(&self) -> String {
        if !self.has_selection() {
            return String::new();
        }
        let (a, b) = self.ordered();
        let mut out = String::new();
        let paths = self.doc.paths_between(&a, &b);
        for (i, path) in paths.iter().enumerate() {
            let Some(p) = self.doc.para(a.story, path) else { continue };
            let chars: Vec<char> = p.plain_text().chars().collect();
            let from = if *path == a.path { a.off.min(chars.len()) } else { 0 };
            let to = if *path == b.path { b.off.min(chars.len()) } else { chars.len() };
            if i > 0 {
                out.push('\n');
            }
            out.extend(chars[from.min(to)..to].iter());
            if char_len(&out) > MAX_COPY_CHARS {
                break;
            }
        }
        out
    }

    fn format_at(&self) -> FormatState {
        let (a, _) = self.ordered();
        let para = self.doc.para_at(&a);
        let off = match para {
            Some(p) if self.has_selection() => (a.off + 1).min(p.len()),
            _ => a.off,
        };
        let mut props = para.map(|p| p.props_at(off).clone()).unwrap_or_default();
        self.pending.apply(&mut props);
        let style = para.and_then(|p| p.props.style.clone());
        let r = self.doc.styles.resolve_char(style.as_deref(), &props);
        let align = match para.and_then(|p| p.props.align) {
            Some(Align::Center) => "center",
            Some(Align::Right) => "right",
            Some(Align::Justify) | Some(Align::Distribute) => "justify",
            _ => "left",
        };
        FormatState {
            bold: r.bold,
            italic: r.italic,
            underline: !matches!(r.underline, wordcraft_doc::props::Underline::None),
            size: r.size,
            font: r.font.clone(),
            color: match r.color {
                TextColor::Rgb(c) => rgb_hex(c),
                _ => "#000000".into(),
            },
            highlight: r.shading.or(r.highlight).map(rgb_hex),
            align: align.into(),
        }
    }

    pub fn state(&mut self) -> DocxState {
        self.clamp_selection();
        let pages = self.layout().pages.len();
        let focus = self.focus.clone();
        let (a, b) = self.ordered();
        let sel = self.has_selection();
        let c = self.layout().caret(&focus);
        let hint = c.as_ref().map(|c| c.page).unwrap_or(0);
        let caret = c.map(|c| CaretBox { page: c.page, x: c.x, y: c.top, h: c.height });
        let rects = if sel {
            let doc = &self.doc;
            self.layout.as_ref().map(|l| l.selection_rects(doc, &a, &b, hint).into_iter().map(|(page, r)| RectBox { page, x: r.x, y: r.y, w: r.w, h: r.h }).collect()).unwrap_or_default()
        } else {
            Vec::new()
        };
        DocxState {
            pages,
            revision: self.revision,
            can_undo: !self.undo.is_empty(),
            can_redo: !self.redo.is_empty(),
            caret,
            rects,
            has_selection: sel,
            selected_text: self.selected_text(),
            format: self.format_at(),
            table: self.table_info(),
            object: self.object_info(),
        }
    }

    // ---- history ----

    fn checkpoint(&mut self) {
        self.undo.push(self.doc.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn changed(&mut self) {
        self.layout = None;
        self.revision += 1;
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.doc, prev));
        self.typing = false;
        self.pending = Pending::default();
        if self.drawings_edited {
            self.cache = LayoutCache::new();
        }
        self.changed();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.doc, next));
        self.typing = false;
        self.pending = Pending::default();
        if self.drawings_edited {
            self.cache = LayoutCache::new();
        }
        self.changed();
        true
    }

    // ---- caret and selection ----

    fn set_caret(&mut self, pos: Pos, extend: bool) {
        self.obj = None;
        self.focus = pos;
        if !extend {
            self.anchor = self.focus.clone();
        }
        self.pending = Pending::default();
        self.typing = false;
    }

    /// A click (or, with `extend`, a drag or shift-click) at a point of a page, in points.
    pub fn click(&mut self, page: usize, x: f32, y: f32, extend: bool) {
        if !extend {
            // a picture or shape is selected as a whole
            if let Some(h) = self.layout().object_at(page, x, y, 4.0) {
                self.goal_x = None;
                self.set_caret(Pos::new(h.story, h.path.clone(), h.off), false);
                self.obj = Some((h.story, h.path, h.off));
                self.obj_page = h.page;
                return;
            }
            self.obj = None;
        }
        let pos = self.layout().hit(page, x, y, StoryRef::Body);
        if let Some(p) = pos {
            self.goal_x = None;
            self.set_caret(p, extend);
        }
    }

    /// A double click: the word under the point.
    pub fn select_word(&mut self, page: usize, x: f32, y: f32) {
        let Some(p) = self.layout().hit(page, x, y, StoryRef::Body) else { return };
        let Some(para) = self.doc.para_at(&p) else { return };
        let chars: Vec<char> = para.text.chars().collect();
        let at = p.off.min(chars.len());
        let probe = if at < chars.len() && is_word(chars[at]) {
            at
        } else if at > 0 && at <= chars.len() && is_word(chars[at - 1]) {
            at - 1
        } else {
            return self.set_caret(p, false);
        };
        let (mut a, mut b) = (probe, probe + 1);
        while a > 0 && is_word(chars[a - 1]) {
            a -= 1;
        }
        while b < chars.len() && is_word(chars[b]) {
            b += 1;
        }
        self.anchor = Pos { off: a, ..p.clone() };
        self.focus = Pos { off: b, ..p };
        self.pending = Pending::default();
        self.typing = false;
    }

    pub fn select_all(&mut self) {
        self.anchor = self.doc.start_of(StoryRef::Body);
        self.focus = self.doc.end_of(StoryRef::Body);
        self.typing = false;
    }

    fn prev_para(&self, pos: &Pos) -> Option<Path> {
        let all = self.doc.para_paths(pos.story);
        let i = all.iter().position(|p| *p == pos.path)?;
        i.checked_sub(1).map(|j| all[j].clone())
    }

    fn next_para(&self, pos: &Pos) -> Option<Path> {
        let all = self.doc.para_paths(pos.story);
        let i = all.iter().position(|p| *p == pos.path)?;
        all.get(i + 1).cloned()
    }

    fn para_len(&self, story: StoryRef, path: &Path) -> usize {
        self.doc.para(story, path).map(|p| p.len()).unwrap_or(0)
    }

    /// One character before (`dir` < 0) or after the position, crossing into the neighbouring paragraph.
    fn step(&self, pos: &Pos, dir: i32) -> Pos {
        if dir < 0 {
            if pos.off > 0 {
                return Pos { off: pos.off - 1, ..pos.clone() };
            }
            if let Some(prev) = self.prev_para(pos) {
                let off = self.para_len(pos.story, &prev);
                return Pos { story: pos.story, path: prev, off };
            }
        } else {
            if pos.off < self.para_len(pos.story, &pos.path) {
                return Pos { off: pos.off + 1, ..pos.clone() };
            }
            if let Some(next) = self.next_para(pos) {
                return Pos { story: pos.story, path: next, off: 0 };
            }
        }
        pos.clone()
    }

    /// One word before or after the position.
    fn step_word(&self, pos: &Pos, dir: i32) -> Pos {
        let is_w = |p: &Pos, back: bool| -> bool {
            let o = if back { p.off.checked_sub(1) } else { Some(p.off) };
            o.is_some_and(|o| self.doc.para_at(p).is_some_and(|q| q.text.chars().nth(o).is_some_and(is_word)))
        };
        let mut p = self.step(pos, dir);
        // skip what is not a word, then the word
        let back = dir < 0;
        while self.step(&p, dir) != p && !is_w(&p, back) && p.path == pos.path {
            p = self.step(&p, dir);
        }
        while self.step(&p, dir) != p && is_w(&p, back) && p.path == pos.path {
            p = self.step(&p, dir);
        }
        p
    }

    fn move_vertical(&mut self, dir: i32, extend: bool) {
        let focus = self.focus.clone();
        let Some(c) = self.layout().caret(&focus) else { return };
        let gx = *self.goal_x.get_or_insert(c.x);
        let y = if dir < 0 { c.top - c.height * 0.5 } else { c.top + c.height * 1.5 };
        let mut pos = self.layout().hit(c.page, gx, y, StoryRef::Body);
        if pos.as_ref() == Some(&focus) || pos.is_none() {
            // at the top or bottom of a page: on to the next or the previous one
            let pages = self.layout().pages.len();
            if dir > 0 && c.page + 1 < pages {
                pos = self.layout().hit(c.page + 1, gx, 1.0, StoryRef::Body);
            } else if dir < 0 && c.page > 0 {
                let h = self.layout().pages[c.page - 1].h;
                pos = self.layout().hit(c.page - 1, gx, h, StoryRef::Body);
            }
        }
        if let Some(p) = pos {
            let keep = self.goal_x;
            self.set_caret(p, extend);
            self.goal_x = keep;
        }
    }

    fn move_line_edge(&mut self, end: bool, extend: bool) {
        let focus = self.focus.clone();
        let Some(c) = self.layout().caret(&focus) else { return };
        let x = if end { 100_000.0 } else { -100_000.0 };
        if let Some(p) = self.layout().hit(c.page, x, c.top + c.height * 0.5, StoryRef::Body) {
            self.goal_x = None;
            self.set_caret(p, extend);
        }
    }

    /// A key that moves or edits: `Backspace`, `Delete`, `Enter`, the arrows, `Home`, `End`.
    pub fn key(&mut self, key: &str, shift: bool, ctrl: bool) -> Result<()> {
        if self.obj.is_some() {
            if matches!(key, "Delete" | "Backspace") {
                return self.object_op("delete", "");
            }
            self.obj = None;
        }
        match key {
            "Tab" if self.focus.path.cell().is_some() => self.next_cell(!shift),
            "Backspace" => self.delete(-1),
            "Delete" => self.delete(1),
            "Enter" => self.enter(),
            "ArrowLeft" | "ArrowRight" => {
                let dir = if key == "ArrowLeft" { -1 } else { 1 };
                self.goal_x = None;
                if self.has_selection() && !shift {
                    let (a, b) = self.ordered();
                    self.set_caret(if dir < 0 { a } else { b }, false);
                } else {
                    let here = self.focus.clone();
                    let p = if ctrl { self.step_word(&here, dir) } else { self.step(&here, dir) };
                    self.set_caret(p, shift);
                }
                Ok(())
            }
            "ArrowUp" => {
                self.move_vertical(-1, shift);
                Ok(())
            }
            "ArrowDown" => {
                self.move_vertical(1, shift);
                Ok(())
            }
            "Home" => {
                if ctrl {
                    let s = self.doc.start_of(StoryRef::Body);
                    self.set_caret(s, shift);
                } else {
                    self.move_line_edge(false, shift);
                }
                Ok(())
            }
            "End" => {
                if ctrl {
                    let e = self.doc.end_of(StoryRef::Body);
                    self.set_caret(e, shift);
                } else {
                    self.move_line_edge(true, shift);
                }
                Ok(())
            }
            other => bail!("unknown key {other}"),
        }
    }

    // ---- editing ----

    /// Deletes the selection; the caret ends where it was.
    fn delete_selection(&mut self) -> Result<()> {
        let (a, b) = self.ordered();
        let at = self.doc.delete_range(&a, &b).map_err(|e| anyhow!("{e}"))?;
        self.set_caret(at, false);
        Ok(())
    }

    fn delete(&mut self, dir: i32) -> Result<()> {
        if self.has_selection() {
            self.checkpoint();
            self.delete_selection()?;
            self.typing = false;
        } else {
            let here = self.focus.clone();
            let other = self.step(&here, dir);
            if other == here {
                return Ok(());
            }
            self.checkpoint();
            let (a, b) = if dir < 0 { (other, here) } else { (here, other) };
            let at = self.doc.delete_range(&a, &b).map_err(|e| anyhow!("{e}"))?;
            self.set_caret(at, false);
        }
        self.changed();
        Ok(())
    }

    fn enter(&mut self) -> Result<()> {
        self.checkpoint();
        if self.has_selection() {
            self.delete_selection()?;
        }
        let at = self.doc.split_paragraph(&self.focus.clone()).map_err(|e| anyhow!("{e}"))?;
        self.set_caret(at, false);
        self.changed();
        Ok(())
    }

    /// Types `text` at the caret (over the selection, if any). A line break starts a new paragraph.
    pub fn type_text(&mut self, text: &str) -> Result<()> {
        self.obj = None;
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if text.is_empty() {
            return Ok(());
        }
        let join = self.typing && !self.has_selection() && !text.contains('\n') && !self.undo.is_empty();
        if !join {
            self.checkpoint();
        }
        let pending = std::mem::take(&mut self.pending);
        if self.has_selection() {
            self.delete_selection()?;
        }
        let mut pos = self.focus.clone();
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                pos = self.doc.split_paragraph(&pos).map_err(|e| anyhow!("{e}"))?;
            }
            if !line.is_empty() {
                let mut props = self.doc.para_at(&pos).map(|p| p.props_at(pos.off).clone()).unwrap_or_default();
                pending.apply(&mut props);
                pos = self.doc.insert_text(&pos, line, &props).map_err(|e| anyhow!("{e}"))?;
            }
        }
        self.set_caret(pos, false);
        self.typing = !text.contains('\n');
        self.goal_x = None;
        self.changed();
        Ok(())
    }

    // ---- formatting ----

    fn apply_chars(&mut self, f: &dyn Fn(&mut CharProps), set_pending: impl FnOnce(&mut Pending)) -> Result<()> {
        if self.has_selection() {
            self.checkpoint();
            let (a, b) = self.ordered();
            self.doc.format_range(&a, &b, f).map_err(|e| anyhow!("{e}"))?;
            self.typing = false;
            self.changed();
        } else {
            set_pending(&mut self.pending);
        }
        Ok(())
    }

    /// Formatting from the toolbar. `kind`: bold, italic, underline (toggles); size (points), sizeDelta (±points),
    /// font, color (`#rrggbb`), highlight (`#rrggbb` or `none`); align (left, center, right, justify).
    pub fn format(&mut self, kind: &str, value: &str) -> Result<()> {
        let now = self.format_at();
        match kind {
            "bold" => {
                let v = !now.bold;
                self.apply_chars(&|p| p.bold = Some(v), |pd| pd.bold = Some(v))
            }
            "italic" => {
                let v = !now.italic;
                self.apply_chars(&|p| p.italic = Some(v), |pd| pd.italic = Some(v))
            }
            "underline" => {
                let v = !now.underline;
                let u = if v { wordcraft_doc::props::Underline::Single } else { wordcraft_doc::props::Underline::None };
                self.apply_chars(&move |p| p.underline = Some(u), |pd| pd.underline = Some(v))
            }
            "size" | "sizeDelta" => {
                let n: f32 = value.parse().map_err(|_| anyhow!("not a size: {value}"))?;
                let size = if kind == "size" { n } else { now.size + n };
                let size = size.clamp(1.0, 400.0);
                self.apply_chars(&move |p| p.size = Some(size), |pd| pd.size = Some(size))
            }
            "font" => {
                let name = value.trim().to_string();
                if name.is_empty() {
                    bail!("no font name");
                }
                let n2 = name.clone();
                self.apply_chars(&move |p| p.font = Some(name.clone()), move |pd| pd.font = Some(n2))
            }
            "color" => {
                let c = Rgb::parse(value).ok_or_else(|| anyhow!("not a colour: {value}"))?;
                self.apply_chars(&move |p| p.color = Some(TextColor::Rgb(c)), |pd| pd.color = Some(c))
            }
            "highlight" => {
                let c = if value == "none" { None } else { Some(Rgb::parse(value).ok_or_else(|| anyhow!("not a colour: {value}"))?) };
                self.apply_chars(&move |p| p.shading = c, |pd| pd.shading = Some(c))
            }
            "align" => {
                let a = match value {
                    "left" => Align::Left,
                    "center" => Align::Center,
                    "right" => Align::Right,
                    "justify" => Align::Justify,
                    other => bail!("unknown alignment {other}"),
                };
                self.checkpoint();
                let (x, y) = self.ordered();
                self.doc.format_paragraphs(&x, &y, &move |p| p.align = Some(a)).map_err(|e| anyhow!("{e}"))?;
                self.typing = false;
                self.changed();
                Ok(())
            }
            other => bail!("unknown format {other}"),
        }
    }

    /// The text of the document, paragraph by paragraph (for tests and checks).
    pub fn paragraphs(&self) -> Vec<String> {
        self.doc.para_paths(StoryRef::Body).iter().filter_map(|p| self.doc.para(StoryRef::Body, p)).map(|p| p.plain_text()).collect()
    }

    /// One page (from 0) as PNG; `scale` is pixels per point.
    pub fn render(&mut self, page: usize, scale: f64) -> Result<Vec<u8>> {
        let scale = if scale.is_finite() { scale.clamp(0.1, 6.0) as f32 } else { 1.0 };
        self.layout();
        let layout = self.layout.as_ref().expect("laid out above");
        let pg = layout.pages.get(page).ok_or_else(|| anyhow!("page {page} out of range ({} pages)", layout.pages.len()))?;
        Ok(wordcraft_render::render_page(&self.doc, pg, scale, &wordcraft_render::RenderOptions::default()).to_png())
    }

    /// Writes the working copy as a new .docx.
    // ---- tables ----

    fn table_info(&self) -> Option<TableInfo> {
        let (tp, r, c) = self.focus.path.cell()?;
        let t = self.doc.table(self.focus.story, &tp)?;
        t.rows.get(r)?.cells.get(c)?;
        Some(TableInfo { rows: t.rows.len(), cols: t.cols(), row: r, col: t.grid_col(r, c) })
    }

    /// The start of cell (`r`, `c`) of the table at `tp`.
    fn cell_start(&self, tp: &Path, r: usize, c: usize) -> Pos {
        let mut p = tp.0.clone();
        p.extend([r as u32, c as u32, 0]);
        self.doc.clamp(&Pos::new(self.focus.story, Path(p), 0))
    }

    /// Tab: the next cell (Shift+Tab: the one before); Tab in the last cell adds a row.
    fn next_cell(&mut self, forward: bool) -> Result<()> {
        let Some((tp, r, c)) = self.focus.path.cell() else { return Ok(()) };
        let Some(t) = self.doc.table(self.focus.story, &tp) else { return Ok(()) };
        let (rows, n) = (t.rows.len(), t.rows.get(r).map_or(0, |row| row.cells.len()));
        let (r2, c2) = if forward {
            if c + 1 < n {
                (r, c + 1)
            } else if r + 1 < rows {
                (r + 1, 0)
            } else {
                return self.table_op("row_end", "");
            }
        } else if c > 0 {
            (r, c - 1)
        } else if r > 0 {
            (r - 1, t.rows[r - 1].cells.len().saturating_sub(1))
        } else {
            return Ok(());
        };
        let p = self.cell_start(&tp, r2, c2);
        self.goal_x = None;
        self.set_caret(p, false);
        Ok(())
    }

    /// A change to the table the caret is in. `op`: `row_above`, `row_below`, `col_left`, `col_right`,
    /// `delete_row`, `delete_col`, `row_end` (a row after the last one) or `fill` (the cell's background,
    /// `#rrggbb` or `none`). One undo step.
    pub fn table_op(&mut self, op: &str, value: &str) -> Result<()> {
        let story = self.focus.story;
        let Some((tp, r, c)) = self.focus.path.cell() else { bail!("click a table cell first") };
        let fill = match (op, value) {
            ("fill", "none") => Some(None),
            ("fill", v) => Some(Some(Rgb::parse(v).ok_or_else(|| anyhow!("bad colour {v}"))?)),
            _ => None,
        };
        self.checkpoint();
        let done = (|| -> Result<(usize, usize)> {
            let t = self.doc.table_mut(story, &tp).map_err(|e| anyhow!("{e}"))?;
            let cell = t.rows.get(r).and_then(|row| row.cells.get(c)).ok_or_else(|| anyhow!("that cell is gone"))?;
            let span = cell.span();
            let g = t.grid_col(r, c);
            let (mut r2, mut c2) = (r, c);
            match op {
                "row_above" => {
                    t.insert_row(r, r);
                    r2 = r + 1;
                }
                "row_below" => t.insert_row(r + 1, r),
                "row_end" => {
                    let n = t.rows.len();
                    t.insert_row(n, n - 1);
                    (r2, c2) = (n, 0);
                }
                "col_left" => {
                    t.insert_col(g);
                    c2 = c + 1;
                }
                "col_right" => t.insert_col(g + span),
                "delete_row" => {
                    if t.rows.len() < 2 {
                        bail!("a table needs at least one row");
                    }
                    t.delete_row(r);
                    r2 = r.min(t.rows.len() - 1);
                }
                "delete_col" => {
                    if t.cols() < 2 {
                        bail!("a table needs at least one column");
                    }
                    t.delete_col(g);
                    c2 = c;
                }
                "fill" => {
                    t.rows[r].cells[c].props.shading = fill.flatten();
                }
                other => bail!("unknown table change {other}"),
            }
            Ok((r2, c2))
        })();
        match done {
            Err(e) => {
                self.undo.pop();
                Err(e)
            }
            Ok((r2, c2)) => {
                let p = if op == "fill" { self.focus.clone() } else { self.cell_start(&tp, r2, c2) };
                self.set_caret(p, false);
                self.changed();
                Ok(())
            }
        }
    }

    // ---- pictures and shapes ----

    fn object_kind(&self) -> Option<(&InlineObject, &'static str)> {
        let (story, path, off) = self.obj.as_ref()?;
        let o = self.doc.para(*story, path)?.object_at(*off)?;
        let kind = match o {
            InlineObject::Image { .. } => "picture",
            InlineObject::Shape { .. } => "shape",
            InlineObject::Group { .. } => "group",
            _ => "other",
        };
        Some((o, kind))
    }

    fn object_info(&self) -> Option<ObjectInfo> {
        let (o, kind) = self.object_kind()?;
        let (story, path, off) = self.obj.clone()?;
        let hit = self.layout.as_ref()?.object(&Pos::new(story, path, off), self.obj_page)?;
        let (_, _, float) = o.frame()?;
        let crop = match o {
            InlineObject::Image { crop, .. } => Some(*crop),
            _ => None,
        };
        let wrap = match float.wrap {
            Wrap::Inline => "inline",
            Wrap::Square => "square",
            Wrap::Tight => "tight",
            Wrap::Through => "through",
            Wrap::TopAndBottom => "topbottom",
            Wrap::BehindText => "behind",
            Wrap::InFrontOfText => "front",
        };
        Some(ObjectInfo {
            page: hit.page,
            kind: kind.into(),
            x: hit.rect.x,
            y: hit.rect.y,
            w: hit.rect.w,
            h: hit.rect.h,
            rot: hit.spin.deg,
            crop,
            editing: false,
            floating: float.wrap != Wrap::Inline,
            wrap: wrap.into(),
        })
    }

    /// A change to the selected picture or shape. `op`: `xform` (`x,y,w,h,rot` in points; the place only for
    /// a floating object), `fill` / `line` (`#rrggbb` or `none`; shapes), `line_width`, `wrap` (`inline`,
    /// `square`, `tight`, `through`, `topbottom`, `behind` or `front`), `front` `back` `forward` `backward`
    /// (floating objects), `delete`, `duplicate`, `crop` (`left,top,right,bottom` edge moves in points) and
    /// `replace` (a picture file). One undo step.
    pub fn object_op(&mut self, op: &str, value: &str) -> Result<()> {
        let Some((story, path, off)) = self.obj.clone() else { bail!("select a picture or shape first") };
        let pos = Pos::new(story, path.clone(), off);
        let hint = self.obj_page;
        let hit = self.layout().object(&pos, hint).ok_or_else(|| anyhow!("that object is not on a page"))?;
        let media = if op == "replace" { Some(self.load_media(value)?.0) } else { None };
        self.checkpoint();
        let r = self.apply_object(&pos, Frame { x: hit.rect.x, y: hit.rect.y, w: hit.rect.w, h: hit.rect.h }, op, value, media);
        match r {
            Err(e) => {
                self.undo.pop();
                Err(e)
            }
            Ok(sel) => {
                let keep = sel.is_some();
                self.focus = sel.clone().unwrap_or_else(|| self.doc.clamp(&pos));
                self.anchor = self.focus.clone();
                self.obj = sel.map(|p| (p.story, p.path, p.off)).filter(|_| keep);
                self.pending = Pending::default();
                self.typing = false;
                // the layout cache does not see a drawing change its size or place
                self.cache = LayoutCache::new();
                self.drawings_edited = true;
                self.changed();
                Ok(())
            }
        }
    }

    /// Does `op` to the object at `pos` (whose laid-out frame is `rect`); the position of the object that is
    /// selected afterwards (none: it is gone).
    fn apply_object(&mut self, pos: &Pos, rect: Frame, op: &str, value: &str, media: Option<String>) -> Result<Option<Pos>> {
        let nums = |n: usize| -> Result<Vec<f32>> {
            let v: Vec<f32> = value.split(',').map(|p| p.trim().parse::<f32>()).collect::<std::result::Result<_, _>>().map_err(|_| anyhow!("bad numbers {value}"))?;
            if v.len() != n || v.iter().any(|x| !x.is_finite()) {
                bail!("expected {n} numbers, got {value}");
            }
            Ok(v)
        };
        let colour = |v: &str| -> Result<Option<Rgb>> { if v == "none" { Ok(None) } else { Rgb::parse(v).map(Some).ok_or_else(|| anyhow!("bad colour {v}")) } };
        let (story, path, off) = (pos.story, &pos.path, pos.off);
        match op {
            "delete" => {
                let end = Pos::new(story, path.clone(), off + OBJ.len_utf8());
                self.doc.delete_range(pos, &end).map_err(|e| anyhow!("{e}"))?;
                return Ok(None);
            }
            "duplicate" => {
                let mut copy = self.doc.para(story, path).and_then(|p| p.object_at(off)).cloned().ok_or_else(|| anyhow!("that object is gone"))?;
                if let Some(f) = copy.float_mut().filter(|f| f.wrap != Wrap::Inline) {
                    (f.h_rel, f.v_rel, f.h_align, f.v_align) = (Anchor::Page, Anchor::Page, None, None);
                    (f.x, f.y) = (rect.x + 12.0, rect.y + 12.0);
                }
                let at = Pos::new(story, path.clone(), off + OBJ.len_utf8());
                self.doc.insert_object(&at, copy, &CharProps::default()).map_err(|e| anyhow!("{e}"))?;
                return Ok(Some(at));
            }
            "front" | "back" | "forward" | "backward" => {
                self.reorder(pos, op)?;
                return Ok(Some(pos.clone()));
            }
            _ => {}
        }
        let ob = self.doc.para_mut(story, path).map_err(|e| anyhow!("{e}"))?.object_at_mut(off).ok_or_else(|| anyhow!("that object is gone"))?;
        // placing a drawing at page coordinates: the offsets are from the page's corner
        let place = |f: &mut Float, x: f32, y: f32| {
            (f.h_rel, f.v_rel, f.h_align, f.v_align) = (Anchor::Page, Anchor::Page, None, None);
            (f.x, f.y) = (x, y);
        };
        match op {
            "xform" => {
                let v = nums(5)?;
                ob.set_size(v[2].max(4.0), v[3].max(4.0));
                if let Some(f) = ob.float_mut() {
                    f.rot = v[4];
                    if f.wrap != Wrap::Inline {
                        place(f, v[0], v[1]);
                    }
                }
            }
            "fill" => {
                let InlineObject::Shape { fill, .. } = ob else { bail!("only a shape has a fill colour") };
                *fill = colour(value)?.map(|color| Fill::Solid { color, transparency: 0.0 });
            }
            "line" => {
                let InlineObject::Shape { stroke, stroke_width, .. } = ob else { bail!("only a shape has an outline here") };
                *stroke = colour(value)?;
                if stroke.is_some() && *stroke_width <= 0.0 {
                    *stroke_width = 1.0;
                }
            }
            "line_width" => {
                let InlineObject::Shape { stroke, stroke_width, .. } = ob else { bail!("only a shape has an outline here") };
                let w = value.trim().parse::<f32>().map_err(|_| anyhow!("bad width {value}"))?;
                if !w.is_finite() {
                    bail!("bad width");
                }
                *stroke_width = w.clamp(0.0, 40.0);
                if stroke.is_none() {
                    *stroke = Some(Rgb::BLACK);
                }
            }
            "wrap" => {
                let wrap = match value {
                    "inline" => Wrap::Inline,
                    "square" => Wrap::Square,
                    "tight" => Wrap::Tight,
                    "through" => Wrap::Through,
                    "topbottom" => Wrap::TopAndBottom,
                    "behind" => Wrap::BehindText,
                    "front" => Wrap::InFrontOfText,
                    other => bail!("unknown wrapping {other}"),
                };
                let f = ob.float_mut().ok_or_else(|| anyhow!("this object cannot be wrapped"))?;
                if f.wrap == Wrap::Inline && wrap != Wrap::Inline {
                    place(f, rect.x, rect.y);
                }
                f.wrap = wrap;
            }
            "crop" => {
                let InlineObject::Image { crop, w, h, float, .. } = ob else { bail!("only a picture can be cropped") };
                if float.rot.abs() > 0.5 {
                    bail!("straighten the picture before cropping it");
                }
                let d = nums(4)?;
                let (bw, bh) = (rect.w.max(1.0), rect.h.max(1.0));
                let c = *crop;
                let (vw, vh) = ((1.0 - c[0] - c[2]).max(0.05), (1.0 - c[1] - c[3]).max(0.05));
                let l = (c[0] + d[0] * vw / bw).clamp(0.0, 0.9 - c[2].max(0.0));
                let t = (c[1] + d[1] * vh / bh).clamp(0.0, 0.9 - c[3].max(0.0));
                let r = (c[2] - d[2] * vw / bw).clamp(0.0, 0.9 - l);
                let b = (c[3] - d[3] * vh / bh).clamp(0.0, 0.9 - t);
                let (dl, dt) = ((l - c[0]) * bw / vw, (t - c[1]) * bh / vh);
                let (dr, db) = ((c[2] - r) * bw / vw, (c[3] - b) * bh / vh);
                *crop = [l, t, r, b];
                *w = (bw - dl + dr).max(4.0);
                *h = (bh - dt + db).max(4.0);
                if float.wrap != Wrap::Inline {
                    place(float, rect.x + dl, rect.y + dt);
                }
            }
            "replace" => {
                let InlineObject::Image { media: key, crop, .. } = ob else { bail!("only a picture can be replaced") };
                *key = media.ok_or_else(|| anyhow!("no picture given"))?;
                *crop = [0.0; 4];
            }
            other => bail!("unknown change {other}"),
        }
        Ok(Some(pos.clone()))
    }

    /// Moves the floating object at `pos` in the stacking order of the body's floating objects.
    fn reorder(&mut self, pos: &Pos, op: &str) -> Result<()> {
        let mut all: Vec<(u32, Path, usize)> = Vec::new();
        for path in self.doc.para_paths(StoryRef::Body) {
            let Some(p) = self.doc.para(StoryRef::Body, &path) else { continue };
            for (off, o) in p.objects_with_offsets() {
                if let Some((_, _, f)) = o.frame().filter(|(_, _, f)| f.wrap != Wrap::Inline) {
                    all.push((f.z, path.clone(), off));
                }
            }
        }
        // 0 means "in document order": a stable sort keeps that order among equals
        all.sort_by_key(|(z, ..)| *z);
        let at = all.iter().position(|(_, p, o)| *p == pos.path && *o == pos.off).ok_or_else(|| anyhow!("this picture sits in a line of text: make it float first"))?;
        let item = all.remove(at);
        let to = match op {
            "front" => all.len(),
            "back" => 0,
            "forward" => (at + 1).min(all.len()),
            _ => at.saturating_sub(1),
        };
        all.insert(to, item);
        for (i, (_, path, off)) in all.iter().enumerate() {
            if let Some(f) = self.doc.para_mut(StoryRef::Body, path).ok().and_then(|p| p.object_at_mut(*off)).and_then(InlineObject::float_mut) {
                f.z = i as u32 + 1;
            }
        }
        Ok(())
    }

    /// Reads a picture file into the document: its media key and its size in pixels.
    fn load_media(&mut self, path: &str) -> Result<(String, (u32, u32))> {
        let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff") {
            bail!("not a picture file (png, jpg, gif, bmp, webp or tiff)");
        }
        if std::fs::metadata(path).map_err(|e| anyhow!("cannot read {path}: {e}"))?.len() > 40 << 20 {
            bail!("the picture is larger than 40 MB");
        }
        let bytes = std::fs::read(path).map_err(|e| anyhow!("cannot read {path}: {e}"))?;
        let dims = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format()?.into_dimensions().map_err(|e| anyhow!("cannot read the picture: {e}"))?;
        Ok((self.doc.add_media(bytes, &ext), dims))
    }

    /// Puts a picture in the text at the caret (in line with it, at most 400 x 500 points) and selects it.
    pub fn insert_picture(&mut self, path: &str) -> Result<()> {
        let (media, (pw, ph)) = self.load_media(path)?;
        let (nw, nh) = (pw.max(1) as f32 * 0.75, ph.max(1) as f32 * 0.75);
        let k = (400.0 / nw).min(500.0 / nh).min(1.0);
        let at = self.ordered().0;
        self.checkpoint();
        let obj = InlineObject::Image { media, w: nw * k, h: nh * k, alt: String::new(), float: Float::default(), crop: [0.0; 4], fx: Default::default(), ole: None };
        if let Err(e) = self.doc.insert_object(&at, obj, &CharProps::default()) {
            self.undo.pop();
            bail!("{e}");
        }
        self.focus = at.clone();
        self.anchor = at.clone();
        self.obj_page = self.layout.as_ref().and_then(|l| l.caret(&at)).map_or(0, |c| c.page);
        self.cache = LayoutCache::new();
        self.drawings_edited = true;
        self.changed();
        let page = self.layout().caret(&at).map_or(0, |c| c.page);
        self.obj_page = page;
        self.obj = Some((at.story, at.path, at.off));
        self.typing = false;
        Ok(())
    }

    pub fn save_as(&self, path: &str) -> Result<()> {
        if std::path::Path::new(path) == std::path::Path::new(&self.source) {
            bail!("the original file is not overwritten; choose another name");
        }
        let bytes = wordcraft_docx::write(&self.doc).map_err(|e| anyhow!("docx write: {e}"))?;
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(text: &str, name: &str) -> (DocxSession, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("xms-docx-edit-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.docx");
        let doc = Document::from_text(text);
        std::fs::write(&src, wordcraft_docx::write(&doc).unwrap()).unwrap();
        (DocxSession::open(src.to_str().unwrap()).unwrap(), dir)
    }

    #[test]
    fn tables_and_pictures_can_be_edited() {
        let (mut s, dir) = session("Intro\nAfter", "objects");
        // a 3 x 2 table between the two paragraphs
        s.doc.insert_block(StoryRef::Body, &Path::top(1), wordcraft_doc::Block::Table(wordcraft_doc::table::Table::new(3, 2, 300.0))).unwrap();
        s.changed();
        let tp = Path::top(1);
        let start = s.cell_start(&tp, 1, 1);
        s.set_caret(start, false);
        let t = s.state().table.expect("the caret is in a table");
        assert_eq!((t.rows, t.cols, t.row, t.col), (3, 2, 1, 1));
        s.type_text("Q1").unwrap();
        s.table_op("row_below", "").unwrap();
        assert_eq!(s.state().table.unwrap().rows, 4);
        s.table_op("col_right", "").unwrap();
        assert_eq!(s.state().table.unwrap().cols, 3);
        s.table_op("fill", "#336699").unwrap();
        assert_eq!(s.doc.table(StoryRef::Body, &tp).unwrap().rows[1].cells[1].props.shading, Some(Rgb(0x33, 0x66, 0x99)));
        s.table_op("delete_col", "").unwrap();
        s.table_op("delete_row", "").unwrap();
        assert_eq!((s.state().table.unwrap().rows, s.state().table.unwrap().cols), (3, 2));
        // Tab goes on to the next cell, and past the last one adds a row
        let last = s.cell_start(&tp, 2, 1);
        s.set_caret(last, false);
        s.key("Tab", false, false).unwrap();
        assert_eq!(s.state().table.unwrap().rows, 4);
        assert!(s.table_op("bogus", "").is_err());
        while s.undo() {}
        assert!(s.doc.table(StoryRef::Body, &tp).unwrap().rows.len() == 3);

        // a picture
        let png = dir.join("p.png");
        image::RgbImage::from_pixel(120, 60, image::Rgb([200, 40, 40])).save(&png).unwrap();
        let plain = s.doc.para(StoryRef::Body, &Path::top(0)).unwrap().plain_text();
        s.set_caret(Pos::body(0, 0), false);
        s.insert_picture(png.to_str().unwrap()).unwrap();
        let o = s.state().object.expect("the picture is selected");
        assert_eq!(o.kind, "picture");
        assert!(!o.floating && (o.w / o.h - 2.0).abs() < 0.01);
        s.object_op("xform", &format!("{},{},{},{},0", o.x, o.y, o.w * 2.0, o.h * 2.0)).unwrap();
        let fr = s.doc.para(StoryRef::Body, &Path::top(0)).unwrap().object_at(0).unwrap().frame().map(|(w, h, _)| (w, h));
        let o2 = s.state().object.unwrap();
        assert!((o2.w - o.w * 2.0).abs() < 0.5, "{o:?} -> {o2:?} doc {fr:?}");
        // floating: it can be put anywhere on the page, and turned
        s.object_op("wrap", "front").unwrap();
        s.object_op("xform", "200,300,100,50,20").unwrap();
        let o3 = s.state().object.unwrap();
        assert!(o3.floating);
        assert_eq!((o3.x.round(), o3.y.round(), o3.rot.round()), (200.0, 300.0, 20.0));
        s.object_op("xform", "200,300,100,50,0").unwrap();
        s.object_op("crop", "20,0,0,0").unwrap();
        assert!(s.state().object.unwrap().crop.unwrap()[0] > 0.1);
        s.object_op("duplicate", "").unwrap();
        s.object_op("front", "").unwrap();
        s.object_op("back", "").unwrap();
        assert!(s.object_op("fill", "#ffffff").is_err());
        s.object_op("delete", "").unwrap();
        s.object_op("delete", "").unwrap_err();
        assert!(s.state().object.is_none());
        while s.undo() {}
        assert_eq!(s.doc.para(StoryRef::Body, &Path::top(0)).unwrap().plain_text(), plain);
        assert!(!s.save_as(dir.join("out.docx").to_str().unwrap()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn typing_deleting_enter_and_undo() {
        let (mut s, dir) = session("Hello world\nSecond", "type");
        s.type_text("Oh, ").unwrap();
        s.type_text("yes. ").unwrap();
        assert_eq!(s.paragraphs()[0], "Oh, yes. Hello world");
        s.key("End", false, false).unwrap();
        s.type_text("!").unwrap();
        assert_eq!(s.paragraphs()[0], "Oh, yes. Hello world!");
        s.key("Backspace", false, false).unwrap();
        assert_eq!(s.paragraphs()[0], "Oh, yes. Hello world");
        // Enter splits, Backspace at the start joins again
        s.key("Enter", false, false).unwrap();
        assert_eq!(s.paragraphs().len(), 3);
        s.key("Backspace", false, false).unwrap();
        assert_eq!(s.paragraphs().len(), 2);
        // typing in one go is one undo step
        let n = s.undo.len();
        s.type_text("a").unwrap();
        s.type_text("b").unwrap();
        assert_eq!(s.undo.len(), n + 1);
        assert!(s.undo());
        assert_eq!(s.paragraphs()[0], "Oh, yes. Hello world");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn selection_formatting_and_save() {
        let (mut s, dir) = session("Hello world", "format");
        for _ in 0..5 {
            s.key("ArrowRight", true, false).unwrap();
        }
        let st = s.state();
        assert!(st.has_selection);
        assert_eq!(st.selected_text, "Hello");
        assert!(!st.rects.is_empty());
        s.format("bold", "").unwrap();
        assert!(s.state().format.bold);
        s.format("size", "20").unwrap();
        assert_eq!(s.state().format.size, 20.0);
        s.format("align", "center").unwrap();
        assert_eq!(s.state().format.align, "center");
        // typing over the selection replaces it
        s.type_text("Howdy").unwrap();
        assert_eq!(s.paragraphs()[0], "Howdy world");

        let out = dir.join("out.docx");
        assert!(s.save_as(s.source().to_string().as_str()).is_err());
        s.save_as(out.to_str().unwrap()).unwrap();
        let back = DocxSession::open(out.to_str().unwrap()).unwrap();
        assert_eq!(back.paragraphs()[0], "Howdy world");
        assert!(s.render(0, 1.0).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_click_puts_the_caret_in_the_text() {
        let (mut s, dir) = session("Hello world", "click");
        let st = s.state();
        let c = st.caret.expect("a caret");
        s.click(0, c.x + 400.0, c.y + c.h / 2.0, false);
        s.type_text("!").unwrap();
        assert_eq!(s.paragraphs()[0], "Hello world!");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
