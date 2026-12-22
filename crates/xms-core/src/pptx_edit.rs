//! Editing the text of a PowerPoint (.pptx) deck in place on its slide: click into a text box to put the caret
//! there, type, delete, Enter, the arrow keys, and character and paragraph formatting. The working copy lives
//! here, every change is a step that can be undone, and a new file is written on request. The original is
//! never changed.
//!
//! Positions come from the slide's text layout (a click at a point on the slide is a position in the text of
//! the box under it), so the slide the person sees and the text edited are always the same thing.

use anyhow::{anyhow, bail, Result};
use deckcraft_model::edit;
use deckcraft_model::resolve::{self, Ctx};
use deckcraft_model::style::{ColorRef, Fill};
use deckcraft_model::text::{Align, RunProps, TextBody};
use deckcraft_model::{PhType, CustomShow, LayoutId, LayoutType, Presentation, Section, Shape, ShapeId, ShapeKind, Slide, SlideId};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use deckcraft_text::{Pos as TPos, TextLayout};
use kurbo::Point;
use serde::Serialize;

/// Steps kept for undo.
const MAX_UNDO: usize = 80;
/// Longest text handed back for copying, in characters.
const MAX_COPY_CHARS: usize = 200_000;

type Pos = edit::Pos;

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
    pub highlight: Option<String>,
    /// left, center, right or justify
    pub align: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PptxState {
    /// number of slides
    pub pages: usize,
    /// the slides (from 0) that are hidden in the slide show
    pub hidden: Vec<usize>,
    /// changes whenever the deck does
    pub revision: u64,
    pub can_undo: bool,
    pub can_redo: bool,
    pub caret: Option<CaretBox>,
    pub rects: Vec<RectBox>,
    pub has_selection: bool,
    pub selected_text: String,
    pub format: FormatState,
    /// the box being edited
    pub frame: Option<RectBox>,
    /// the table cell being edited, if the caret is in a table
    pub table: Option<TableInfo>,
    /// the shape, picture or table that is selected (or whose text is being edited)
    pub object: Option<ObjectInfo>,
}

/// The selected object: where it is on its slide (points, before rotation) and what it is.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectInfo {
    pub page: usize,
    /// `picture`, `table`, `group`, `shape` or `other`
    pub kind: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// degrees, clockwise
    pub rot: f32,
    /// pictures: the cropped fractions (left, top, right, bottom)
    pub crop: Option<[f32; 4]>,
    /// its text is being edited (the caret is in it)
    pub editing: bool,
}

/// The table the caret is in: its size and the cell (from 0) being edited.
#[derive(Debug, Clone, Serialize)]
pub struct TableInfo {
    pub rows: usize,
    pub cols: usize,
    pub row: usize,
    pub col: usize,
}

/// One undo step: the text box as it was.
#[derive(Clone)]
struct Step {
    slide: usize,
    shape: ShapeId,
    /// the table cell the text is in, when the shape is a table
    cell: Option<(usize, usize)>,
    body: TextBody,
    anchor: Pos,
    focus: Pos,
}

/// The slides of the deck as they were, for undoing a slide operation (the slides are shared, not copied).
#[derive(Clone)]
struct Deck {
    slides: Vec<Arc<Slide>>,
    sections: Vec<Section>,
    custom_shows: Vec<CustomShow>,
    slide: usize,
}

/// One undo step: a text box as it was, or the slides of the deck as they were.
enum Hist {
    Text(Step),
    Slides(Deck),
}

pub struct PptxSession {
    source: String,
    pres: Presentation,
    slide: usize,
    target: Option<ShapeId>,
    /// the cell of the table `target` that is being edited
    cell: Option<(usize, usize)>,
    /// an object selected without editing its text (a picture, a shape with no text)
    picked: Option<ShapeId>,
    anchor: Pos,
    focus: Pos,
    goal_x: Option<f64>,
    /// formatting chosen with nothing selected: it goes on what is typed next
    pending: Option<RunProps>,
    undo: Vec<Hist>,
    redo: Vec<Hist>,
    revision: u64,
    typing: bool,
}

fn find(shapes: &[Shape], id: ShapeId) -> Option<&Shape> {
    for s in shapes {
        if s.id == id {
            return Some(s);
        }
        if let ShapeKind::Group { children, .. } = &s.kind {
            if let Some(f) = find(children, id) {
                return Some(f);
            }
        }
    }
    None
}

fn find_mut(shapes: &mut [Shape], id: ShapeId) -> Option<&mut Shape> {
    for s in shapes {
        if s.id == id {
            return Some(s);
        }
        if let ShapeKind::Group { children, .. } = &mut s.kind {
            if let Some(f) = find_mut(children, id) {
                return Some(f);
            }
        }
    }
    None
}

/// The prompt texts of an editor view as the renderer wants them: one entry per placeholder kind.
fn prompt_list(m: &HashMap<String, String>) -> Vec<(PhType, String)> {
    let kinds: [(&str, &[PhType]); 8] = [
        ("title", &[PhType::Title, PhType::CtrTitle]),
        ("subtitle", &[PhType::SubTitle]),
        ("body", &[PhType::Body, PhType::Obj]),
        ("chart", &[PhType::Chart]),
        ("table", &[PhType::Table]),
        ("picture", &[PhType::Picture, PhType::ClipArt]),
        ("media", &[PhType::Media]),
        ("diagram", &[PhType::Diagram]),
    ];
    let mut out = Vec::new();
    for (key, phs) in kinds {
        if let Some(text) = m.get(key).filter(|t| !t.trim().is_empty() && t.chars().count() <= 80) {
            out.extend(phs.iter().map(|k| (*k, text.clone())));
        }
    }
    out
}

/// Gives `shape` and what is inside it ids the deck has not used.
fn renumber(pres: &mut Presentation, shape: &mut Shape) -> Result<()> {
    shape.id = ShapeId(pres.alloc_id().ok_or_else(|| anyhow!("the deck cannot hold more items"))?);
    if let ShapeKind::Group { children, .. } = &mut shape.kind {
        for c in children {
            renumber(pres, c)?;
        }
    }
    Ok(())
}

/// Does `op` to the top-level shape `id` of `slide`; the id the selection is on afterwards (none: deleted).
fn apply_object(slide: &mut Slide, id: ShapeId, base: deckcraft_model::Xfrm, op: &str, value: &str, copy: Option<Shape>, media: Option<deckcraft_model::MediaId>) -> Result<Option<ShapeId>> {
    let at = slide.shapes.iter().position(|s| s.id == id).ok_or_else(|| anyhow!("that object is gone"))?;
    let nums = |n: usize| -> Result<Vec<f64>> {
        let v: Vec<f64> = value.split(',').map(|p| p.trim().parse::<f64>()).collect::<std::result::Result<_, _>>().map_err(|_| anyhow!("bad numbers {value}"))?;
        if v.len() != n || v.iter().any(|x| !x.is_finite()) {
            bail!("expected {n} numbers, got {value}");
        }
        Ok(v)
    };
    let colour = |v: &str| -> Result<Option<Fill>> { if v == "none" { Ok(Some(Fill::None)) } else { Ok(Some(Fill::solid(ColorRef::rgb(parse_color(v)?)))) } };
    let n = slide.shapes.len();
    match op {
        "xform" => {
            let v = nums(5)?;
            let mut x = base;
            (x.x, x.y, x.w, x.h, x.rot) = (v[0], v[1], v[2].max(2.0), v[3].max(2.0), v[4]);
            slide.shapes[at].xfrm = Some(x);
        }
        "fill" => {
            if !matches!(slide.shapes[at].kind, ShapeKind::Shape) {
                bail!("this object has no fill colour");
            }
            slide.shapes[at].fill = colour(value)?;
        }
        "line" => {
            if matches!(slide.shapes[at].kind, ShapeKind::Table(_) | ShapeKind::Group { .. }) {
                bail!("this object has no outline");
            }
            let line = slide.shapes[at].line.get_or_insert_with(Default::default);
            line.fill = colour(value)?;
            if line.width.is_none() {
                line.width = Some(1.0);
            }
        }
        "line_width" => {
            let w = value.trim().parse::<f64>().map_err(|_| anyhow!("bad width {value}"))?;
            if !w.is_finite() {
                bail!("bad width");
            }
            let line = slide.shapes[at].line.get_or_insert_with(Default::default);
            line.width = Some(w.clamp(0.0, 40.0));
            if line.fill.is_none() {
                line.fill = Some(Fill::solid(ColorRef::rgb(parse_color("#000000")?)));
            }
        }
        "front" => {
            let s = slide.shapes.remove(at);
            slide.shapes.push(s);
        }
        "back" => {
            let s = slide.shapes.remove(at);
            slide.shapes.insert(0, s);
        }
        "forward" if at + 1 < n => slide.shapes.swap(at, at + 1),
        "backward" if at > 0 => slide.shapes.swap(at, at - 1),
        "forward" | "backward" => {}
        "delete" => {
            slide.shapes.remove(at);
            return Ok(None);
        }
        "duplicate" => {
            let mut c = copy.ok_or_else(|| anyhow!("nothing to copy"))?;
            let mut x = base;
            (x.x, x.y) = (x.x + 12.0, x.y + 12.0);
            c.xfrm = Some(x);
            let new = c.id;
            slide.shapes.insert(at + 1, c);
            return Ok(Some(new));
        }
        "crop" => {
            let ShapeKind::Picture { fill } = &mut slide.shapes[at].kind else { bail!("only a picture can be cropped") };
            if base.rot.abs() > 0.5 {
                bail!("straighten the picture before cropping it");
            }
            let d = nums(4)?;
            let (w, h) = (base.w.max(1.0), base.h.max(1.0));
            let c = fill.crop;
            let (vw, vh) = ((1.0 - c[0] - c[2]).max(0.05), (1.0 - c[1] - c[3]).max(0.05));
            let l = (c[0] + d[0] * vw / w).clamp(0.0, 0.9 - c[2].max(0.0));
            let t = (c[1] + d[1] * vh / h).clamp(0.0, 0.9 - c[3].max(0.0));
            let r = (c[2] - d[2] * vw / w).clamp(0.0, 0.9 - l);
            let b = (c[3] - d[3] * vh / h).clamp(0.0, 0.9 - t);
            let (dl, dt) = ((l - c[0]) * w / vw, (t - c[1]) * h / vh);
            let (dr, db) = ((c[2] - r) * w / vw, (c[3] - b) * h / vh);
            fill.crop = [l, t, r, b];
            let mut x = base;
            (x.x, x.y, x.w, x.h) = (base.x + dl, base.y + dt, (base.w - dl + dr).max(2.0), (base.h - dt + db).max(2.0));
            slide.shapes[at].xfrm = Some(x);
        }
        "replace" => {
            let ShapeKind::Picture { fill } = &mut slide.shapes[at].kind else { bail!("only a picture can be replaced") };
            fill.media = media.ok_or_else(|| anyhow!("no picture given"))?;
            fill.crop = [0.0; 4];
            // the box stays; the new picture is stretched to it
        }
        other => bail!("unknown change {other}"),
    }
    Ok(Some(id))
}

/// The text a caret edits in `shape`: its own text, or the text of cell `cell` when it is a table.
fn text_slot(shape: &mut Shape, cell: Option<(usize, usize)>) -> Option<&mut TextBody> {
    match cell {
        Some((r, c)) => {
            let ShapeKind::Table(t) = &mut shape.kind else { return None };
            let text = &mut t.cell_mut(r, c)?.text;
            if text.paragraphs.is_empty() {
                text.paragraphs = TextBody::from_text("").paragraphs;
            }
            Some(text)
        }
        None => Some(shape.text.get_or_insert_with(|| TextBody::from_text(""))),
    }
}

fn tp(p: Pos) -> TPos {
    TPos { para: p.0, ch: p.1 }
}

fn fp(p: TPos) -> Pos {
    (p.para, p.ch)
}

fn hex(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn parse_color(v: &str) -> Result<deckcraft_color::Rgba> {
    deckcraft_color::Rgba::from_hex(v.trim()).ok_or_else(|| anyhow!("not a colour: {v}"))
}

impl PptxSession {
    pub fn open(path: &str) -> Result<Self> {
        let bytes = crate::unlock::bytes_or_read(std::path::Path::new(path))?;
        let pres = deckcraft_pptx::import(&bytes).map_err(|e| anyhow!("pptx import: {e}"))?;
        Ok(Self {
            source: path.to_string(),
            pres,
            slide: 0,
            target: None,
            cell: None,
            picked: None,
            anchor: (0, 0),
            focus: (0, 0),
            goal_x: None,
            pending: None,
            undo: Vec::new(),
            redo: Vec::new(),
            revision: 0,
            typing: false,
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// The deck as edited so far (a copy), for a slide show of the working copy.
    pub fn presentation(&self) -> Presentation {
        self.pres.clone()
    }

    fn shape(&self) -> Option<&Shape> {
        let id = self.target?;
        find(&self.pres.slides.get(self.slide)?.shapes, id)
    }

    fn body(&self) -> Option<&TextBody> {
        let shape = self.shape()?;
        match self.cell {
            Some((r, c)) => match &shape.kind {
                ShapeKind::Table(t) => t.cell(r, c).map(|x| &x.text),
                _ => None,
            },
            None => shape.text.as_ref(),
        }
    }

    fn body_mut(&mut self) -> Result<&mut TextBody> {
        let id = self.target.ok_or_else(|| anyhow!("click on some text first"))?;
        let cell = self.cell;
        let slide = self.pres.slides.get_mut(self.slide).ok_or_else(|| anyhow!("no such slide"))?;
        let slide = std::sync::Arc::make_mut(slide);
        let shape = find_mut(&mut slide.shapes, id).ok_or_else(|| anyhow!("that text is gone"))?;
        text_slot(shape, cell).ok_or_else(|| anyhow!("that cell is gone"))
    }

    /// The cell being edited as the table draws it (style colours applied), with a stand-in shape to resolve it by.
    fn cell_resolved(&self, r: usize, c: usize) -> Option<(Shape, TextBody)> {
        let id = self.target?;
        let placed = self.placed();
        let body = placed.tables.iter().find(|t| t.id == id)?.cells.iter().find(|x| x.row == r && x.col == c)?.body.clone();
        Some((Shape::table_cell(body.clone()), body))
    }

    /// The layout of the text being edited (a text box or a table cell), with its text-to-slide transform.
    fn layout_now<'a>(&self, placed: &'a deckcraft_render::Placed) -> Option<(&'a TextLayout, kurbo::Affine)> {
        let id = self.target?;
        if let Some((r, c)) = self.cell {
            let cell = placed.tables.iter().find(|t| t.id == id)?.cells.iter().find(|x| x.row == r && x.col == c)?;
            return Some((&cell.layout, cell.transform));
        }
        Self::layout_of(placed, id)
    }

    fn has_selection(&self) -> bool {
        self.anchor != self.focus
    }

    fn ordered(&self) -> (Pos, Pos) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    fn set_caret(&mut self, p: Pos, extend: bool) {
        self.focus = p;
        if !extend {
            self.anchor = p;
        }
        self.pending = None;
        self.typing = false;
    }

    /// The caret and selection kept inside the text (after an undo, say).
    fn clamp_selection(&mut self) {
        let (a, f) = (self.anchor, self.focus);
        let (a, f) = match self.body() {
            Some(b) if !b.paragraphs.is_empty() => {
                let c = |p: Pos| {
                    let pi = p.0.min(b.paragraphs.len() - 1);
                    (pi, p.1.min(b.paragraphs[pi].char_len()))
                };
                (c(a), c(f))
            }
            _ => ((0, 0), (0, 0)),
        };
        self.anchor = a;
        self.focus = f;
    }

    /// The text boxes of the slide as laid out now.
    fn placed(&self) -> deckcraft_render::Placed {
        deckcraft_render::place_slide(&self.pres, self.slide)
    }

    /// The layout of the box being edited, with its text-to-slide transform.
    fn layout_of(placed: &deckcraft_render::Placed, id: ShapeId) -> Option<(&TextLayout, kurbo::Affine)> {
        placed.texts.iter().rev().find(|t| t.own && t.owner == id).map(|t| (&t.layout, t.transform))
    }

    // ---- state ----

    pub fn state(&mut self) -> PptxState {
        self.clamp_selection();
        let placed = self.placed();
        let sel = self.has_selection();
        let (a, b) = self.ordered();
        let slide = self.slide;
        let mut caret = None;
        let mut rects = Vec::new();
        let mut frame = None;
        if let Some(id) = self.target {
            let cell_rect = self.cell.and_then(|(r, c)| placed.tables.iter().find(|t| t.id == id)?.cells.iter().find(|x| x.row == r && x.col == c).map(|x| x.rect));
            if let Some(r) = cell_rect {
                frame = Some(RectBox { page: slide, x: r.x0 as f32, y: r.y0 as f32, w: r.width() as f32, h: r.height() as f32 });
            } else if let Some(ps) = placed.shapes.iter().find(|s| s.id == id) {
                frame = Some(RectBox { page: slide, x: ps.rect.x0 as f32, y: ps.rect.y0 as f32, w: ps.rect.width() as f32, h: ps.rect.height() as f32 });
            }
            if let Some((layout, m)) = self.layout_now(&placed) {
                if let Some((x, top, bottom)) = layout.caret(tp(self.focus)) {
                    let p0 = m * Point::new(x, top);
                    let p1 = m * Point::new(x, bottom);
                    caret = Some(CaretBox { page: slide, x: p0.x as f32, y: p0.y.min(p1.y) as f32, h: (p1.y - p0.y).abs() as f32 });
                }
                if sel {
                    rects = layout
                        .selection_rects(tp(a), tp(b))
                        .into_iter()
                        .map(|r| {
                            let r = m.transform_rect_bbox(r);
                            RectBox { page: slide, x: r.x0 as f32, y: r.y0 as f32, w: r.width() as f32, h: r.height() as f32 }
                        })
                        .collect();
                }
            }
        }
        PptxState {
            pages: self.pres.slides.len(),
            hidden: self.pres.slides.iter().enumerate().filter(|(_, s)| s.hidden).map(|(i, _)| i).collect(),
            revision: self.revision,
            can_undo: !self.undo.is_empty(),
            can_redo: !self.redo.is_empty(),
            caret,
            rects,
            has_selection: sel,
            selected_text: self.selected_text(),
            format: self.format_at(),
            frame,
            table: self.table_info(),
            object: self.object_info(),
        }
    }

    fn table_info(&self) -> Option<TableInfo> {
        let (r, c) = self.cell?;
        match &self.shape()?.kind {
            ShapeKind::Table(t) => Some(TableInfo { rows: t.n_rows(), cols: t.n_cols(), row: r, col: c }),
            _ => None,
        }
    }

    fn selected_text(&self) -> String {
        if !self.has_selection() {
            return String::new();
        }
        let (a, b) = self.ordered();
        let mut t = self.body().map(|body| edit::text_range(body, a, b)).unwrap_or_default();
        if t.chars().count() > MAX_COPY_CHARS {
            t = t.chars().take(MAX_COPY_CHARS).collect();
        }
        t
    }

    fn format_at(&self) -> FormatState {
        let blank = FormatState { bold: false, italic: false, underline: false, size: 18.0, font: String::new(), color: "#000000".into(), highlight: None, align: "left".into() };
        let cell_view = self.cell.and_then(|(r, c)| self.cell_resolved(r, c));
        let (shape, body) = match &cell_view {
            Some((s, b)) => (s, b),
            None => {
                let (Some(s), Some(b)) = (self.shape(), self.body()) else { return blank };
                (s, b)
            }
        };
        let Some(slide) = self.pres.slides.get(self.slide) else { return blank };
        let Some(ctx) = Ctx::for_slide(&self.pres, slide) else { return blank };
        let (a, _) = self.ordered();
        let at = if self.has_selection() { (a.0, a.1 + 1) } else { a };
        let mut props = edit::props_at(body, at);
        if let Some(p) = &self.pending {
            props = p.clone();
        }
        let para = body.paragraphs.get(a.0.min(body.paragraphs.len().saturating_sub(1)));
        let Some(para) = para else { return blank };
        let r = resolve::run(&ctx, shape, para, &props);
        let color = match &r.fill {
            Some(Fill::Solid { color }) => {
                let c = ctx.color(color, None);
                hex(c.r, c.g, c.b)
            }
            _ => "#000000".into(),
        };
        let highlight = r.highlight.as_ref().map(|h| {
            let c = ctx.color(h, None);
            hex(c.r, c.g, c.b)
        });
        let align = match resolve::para(&ctx, shape, para).align {
            Some(Align::Center) => "center",
            Some(Align::Right) => "right",
            Some(Align::Justify) | Some(Align::JustLow) | Some(Align::Distributed) => "justify",
            _ => "left",
        };
        FormatState {
            bold: r.bold.unwrap_or(false),
            italic: r.italic.unwrap_or(false),
            underline: r.underline.as_deref().is_some_and(|u| u != "none"),
            size: r.size.unwrap_or(18.0) as f32,
            font: r.font.clone().filter(|f| !f.starts_with('+')).unwrap_or_default(),
            color,
            highlight,
            align: align.into(),
        }
    }

    // ---- history ----

    fn checkpoint(&mut self) {
        let (Some(shape), Some(body)) = (self.target, self.body().cloned()) else { return };
        self.undo.push(Hist::Text(Step { slide: self.slide, shape, cell: self.cell, body, anchor: self.anchor, focus: self.focus }));
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn changed(&mut self) {
        self.revision += 1;
    }

    fn swap_step(&mut self, step: Step) -> Option<Step> {
        let slide = self.pres.slides.get_mut(step.slide)?;
        let slide = std::sync::Arc::make_mut(slide);
        let shape = find_mut(&mut slide.shapes, step.shape)?;
        let slot = text_slot(shape, step.cell)?;
        let before = std::mem::replace(slot, step.body);
        let cur = Step { slide: step.slide, shape: step.shape, cell: step.cell, body: before, anchor: self.anchor, focus: self.focus };
        self.slide = step.slide;
        self.target = Some(step.shape);
        self.cell = step.cell;
        self.anchor = step.anchor;
        self.focus = step.focus;
        self.pending = None;
        self.typing = false;
        self.changed();
        Some(cur)
    }

    pub fn undo(&mut self) -> bool {
        let Some(h) = self.undo.pop() else { return false };
        if let Some(cur) = self.swap_hist(h) {
            self.redo.push(cur);
        }
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(h) = self.redo.pop() else { return false };
        if let Some(cur) = self.swap_hist(h) {
            self.undo.push(cur);
        }
        true
    }

    /// Puts a step back and returns what it replaced (the step that undoes it).
    fn swap_hist(&mut self, h: Hist) -> Option<Hist> {
        match h {
            Hist::Text(step) => self.swap_step(step).map(Hist::Text),
            Hist::Slides(d) => {
                let cur = self.deck();
                self.pres.slides = d.slides;
                self.pres.sections = d.sections;
                self.pres.custom_shows = d.custom_shows;
                self.slide = d.slide.min(self.pres.slides.len().saturating_sub(1));
                self.leave_text();
                self.changed();
                Some(Hist::Slides(cur))
            }
        }
    }

    // ---- slides ----

    fn deck(&self) -> Deck {
        Deck { slides: self.pres.slides.clone(), sections: self.pres.sections.clone(), custom_shows: self.pres.custom_shows.clone(), slide: self.slide }
    }

    /// Nothing is being edited any more (the slide it was on may be gone or have moved).
    fn leave_text(&mut self) {
        self.target = None;
        self.picked = None;
        self.cell = None;
        self.anchor = (0, 0);
        self.focus = (0, 0);
        self.pending = None;
        self.typing = false;
        self.goal_x = None;
    }

    /// Records the slides as they are, to be undone with the change about to be made.
    fn checkpoint_slides(&mut self) {
        self.undo.push(Hist::Slides(self.deck()));
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// The valid, distinct slide numbers (from 0) in `pages`, in order.
    fn picked(&self, pages: &[usize]) -> Result<Vec<usize>> {
        let n = self.pres.slides.len();
        if let Some(p) = pages.iter().find(|p| **p >= n) {
            bail!("slide {} does not exist (the deck has {n})", p + 1);
        }
        let mut v: Vec<usize> = pages.to_vec();
        v.sort_unstable();
        v.dedup();
        if v.is_empty() {
            bail!("no slides selected");
        }
        Ok(v)
    }

    /// Slide `id` joins the section of the slide before it (or the first section).
    fn join_section(&mut self, id: SlideId, at: usize) {
        if self.pres.sections.is_empty() {
            return;
        }
        let prev = at.checked_sub(1).and_then(|i| self.pres.slides.get(i)).map(|s| s.id);
        let si = prev.and_then(|p| self.pres.section_of(p)).unwrap_or(0);
        self.keep_sections_in_order(id, si);
    }

    /// Adds `id` to section `si` and sorts every section's slides into the deck's order.
    fn keep_sections_in_order(&mut self, id: SlideId, si: usize) {
        if let Some(sec) = self.pres.sections.get_mut(si) {
            sec.slides.push(id);
        }
        let order: HashMap<SlideId, usize> = self.pres.slides.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
        for sec in &mut self.pres.sections {
            sec.slides.sort_by_key(|x| order.get(x).copied().unwrap_or(usize::MAX));
        }
    }

    /// A new slide at position `at` (from 0): laid out like the slide before it (a title slide is followed by
    /// Title and Content), with its placeholders empty. Returns its position.
    pub fn insert_blank_slide(&mut self, at: usize) -> Result<usize> {
        let at = at.min(self.pres.slides.len());
        let before = at.checked_sub(1).and_then(|i| self.pres.slides.get(i)).or_else(|| self.pres.slides.get(at)).map(|s| s.layout);
        let is_title = before.and_then(|l| self.pres.layout(l)).is_some_and(|(_, l)| l.kind == LayoutType::Title);
        let layout: LayoutId = match before {
            Some(l) if !is_title => l,
            _ => deckcraft_model::defaults::layout_of_kind(&self.pres, LayoutType::TitleAndContent).or(before).unwrap_or_default(),
        };
        self.checkpoint_slides();
        let Some(slide) = deckcraft_model::defaults::new_slide(&mut self.pres, layout) else {
            self.undo.pop();
            bail!("the deck cannot hold another slide");
        };
        let id = slide.id;
        self.pres.slides.insert(at, Arc::new(slide));
        self.join_section(id, at);
        self.slide = at;
        self.leave_text();
        self.changed();
        Ok(at)
    }

    /// Copies of the slides `pages`, each placed after the last of them, in order. Returns the first copy's position.
    pub fn duplicate_slides(&mut self, pages: &[usize]) -> Result<usize> {
        let pages = self.picked(pages)?;
        let last = *pages.last().unwrap_or(&0);
        let saved = self.deck();
        let next_id = self.pres.next_id;
        let mut copies: Vec<Slide> = Vec::new();
        for i in &pages {
            let mut copy = self.pres.slides[*i].as_ref().clone();
            let ok = (|| -> Option<()> {
                copy.id = SlideId(self.pres.alloc_id()?);
                let mut map: HashMap<ShapeId, ShapeId> = HashMap::new();
                fn rec(p: &mut Presentation, shapes: &mut [Shape], map: &mut HashMap<ShapeId, ShapeId>, depth: usize) -> Option<()> {
                    if depth > 64 {
                        return Some(());
                    }
                    for s in shapes {
                        let id = ShapeId(p.alloc_id()?);
                        map.insert(s.id, id);
                        s.id = id;
                        if let Some(ch) = s.children_mut() {
                            rec(p, ch, map, depth + 1)?;
                        }
                    }
                    Some(())
                }
                rec(&mut self.pres, &mut copy.shapes, &mut map, 0)?;
                // connectors and animations follow the new shape ids
                fn connect(shapes: &mut [Shape], map: &HashMap<ShapeId, ShapeId>, depth: usize) {
                    if depth > 64 {
                        return;
                    }
                    for s in shapes {
                        if let ShapeKind::Connector { start, end } = &mut s.kind {
                            for e in [start, end] {
                                *e = e.and_then(|(id, site)| map.get(&id).map(|n| (*n, site)));
                            }
                        }
                        if let Some(ch) = s.children_mut() {
                            connect(ch, map, depth + 1);
                        }
                    }
                }
                connect(&mut copy.shapes, &map, 0);
                copy.animations.retain_mut(|a| {
                    let Some(n) = map.get(&a.shape) else { return false };
                    a.shape = *n;
                    a.trigger = a.trigger.and_then(|t| map.get(&t).copied());
                    true
                });
                Some(())
            })();
            if ok.is_none() {
                self.pres.next_id = next_id.max(self.pres.next_id);
                bail!("the deck cannot hold more slides");
            }
            copies.push(copy);
        }
        self.undo.push(Hist::Slides(saved));
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        let first = last + 1;
        for (k, copy) in copies.into_iter().enumerate() {
            let src_section = self.pres.section_of(self.pres.slides[pages[k]].id);
            let id = copy.id;
            self.pres.slides.insert(first + k, Arc::new(copy));
            if let Some(si) = src_section {
                self.keep_sections_in_order(id, si);
            }
        }
        self.slide = first;
        self.leave_text();
        self.changed();
        Ok(first)
    }

    /// Deletes the slides `pages`; at least one slide must stay. Returns the slide to show afterwards.
    pub fn delete_slides(&mut self, pages: &[usize]) -> Result<usize> {
        let pages = self.picked(pages)?;
        if pages.len() >= self.pres.slides.len() {
            bail!("a deck needs at least one slide");
        }
        self.checkpoint_slides();
        let gone: HashSet<SlideId> = pages.iter().map(|i| self.pres.slides[*i].id).collect();
        self.pres.slides.retain(|s| !gone.contains(&s.id));
        for sec in &mut self.pres.sections {
            sec.slides.retain(|x| !gone.contains(x));
        }
        for show in &mut self.pres.custom_shows {
            show.slides.retain(|x| !gone.contains(x));
        }
        self.slide = pages[0].min(self.pres.slides.len() - 1);
        self.leave_text();
        self.changed();
        Ok(self.slide)
    }

    /// Moves the slides `pages` (in their order) so the first of them is at position `to` of the deck once they
    /// are taken out. They join the section of the slide before them.
    pub fn move_slides(&mut self, pages: &[usize], to: usize) -> Result<usize> {
        let pages = self.picked(pages)?;
        let n = self.pres.slides.len();
        let to = to.min(n - pages.len());
        if pages.iter().enumerate().all(|(k, p)| *p == to + k) {
            return Ok(to);
        }
        self.checkpoint_slides();
        let moving: HashSet<usize> = pages.iter().copied().collect();
        let all = std::mem::take(&mut self.pres.slides);
        let (block, mut rest): (Vec<_>, Vec<_>) = all.into_iter().enumerate().partition(|(i, _)| moving.contains(i));
        let block: Vec<Arc<Slide>> = block.into_iter().map(|(_, s)| s).collect();
        let mut rest: Vec<Arc<Slide>> = rest.drain(..).map(|(_, s)| s).collect();
        let tail = rest.split_off(to.min(rest.len()));
        let moved: Vec<SlideId> = block.iter().map(|s| s.id).collect();
        rest.extend(block);
        rest.extend(tail);
        self.pres.slides = rest;
        if !self.pres.sections.is_empty() {
            for sec in &mut self.pres.sections {
                sec.slides.retain(|x| !moved.contains(x));
            }
            let si = to.checked_sub(1).and_then(|i| self.pres.slides.get(i)).and_then(|s| self.pres.section_of(s.id)).unwrap_or(0);
            for id in &moved {
                self.keep_sections_in_order(*id, si);
            }
        }
        self.slide = to;
        self.leave_text();
        self.changed();
        Ok(to)
    }

    /// Hides or shows the slides `pages` in the slide show: all hidden when any is showing, else all shown.
    pub fn toggle_hidden(&mut self, pages: &[usize]) -> Result<()> {
        let pages = self.picked(pages)?;
        let hide = pages.iter().any(|i| !self.pres.slides[*i].hidden);
        self.checkpoint_slides();
        for i in pages {
            Arc::make_mut(&mut self.pres.slides[i]).hidden = hide;
        }
        self.changed();
        Ok(())
    }

    // ---- caret and selection ----

    /// A click at a point of slide `slide`: into the text box under it, or out of any.
    pub fn click(&mut self, slide: usize, x: f32, y: f32, extend: bool) {
        if slide >= self.pres.slides.len() {
            return;
        }
        if slide != self.slide {
            self.slide = slide;
            self.target = None;
            self.cell = None;
        }
        self.goal_x = None;
        let pt = Point::new(x as f64, y as f64);
        let placed = self.placed();
        let Some(slide_ref) = self.pres.slides.get(self.slide) else { return };
        // the topmost shape with text under the point
        let hit = placed.shapes.iter().rev().find(|s| {
            !s.is_group
                && s.rect.contains(pt)
                && find(&slide_ref.shapes, s.id).is_some_and(|sh| {
                    !sh.locked
                        && match &sh.kind {
                            ShapeKind::Table(_) => true,
                            ShapeKind::Chart(_) | ShapeKind::Group { .. } => false,
                            _ => sh.text.is_some(),
                        }
                })
        });
        // a table: the cell under the point (none on the gap between cells)
        let is_table = hit.is_some_and(|h| find(&slide_ref.shapes, h.id).is_some_and(|sh| matches!(sh.kind, ShapeKind::Table(_))));
        let cell_hit = hit.filter(|_| is_table).and_then(|h| placed.tables.iter().find(|t| t.id == h.id)?.cells.iter().find(|c| c.rect.contains(pt)).map(|c| (c.row, c.col)));
        let hit = hit.filter(|_| !is_table || cell_hit.is_some());
        let Some(hit) = hit else {
            if !extend {
                // no text here: a picture or shape under the point is selected as a whole
                let under = placed.shapes.iter().enumerate().rev().find(|(_, s)| {
                    s.rect.contains(pt) && !s.is_group && find(&slide_ref.shapes, s.id).is_some_and(|sh| !sh.locked)
                });
                self.picked = under.map(|(mut i, _)| {
                    while let Some(p) = placed.shapes[i].parent {
                        i = p;
                    }
                    placed.shapes[i].id
                });
                self.target = None;
                self.cell = None;
                self.anchor = (0, 0);
                self.focus = (0, 0);
                self.pending = None;
            }
            return;
        };
        let id = hit.id;
        self.picked = None;
        // dragging out of a cell into another does not change the cell
        if extend && self.target == Some(id) && self.cell.is_some() && cell_hit != self.cell {
            return;
        }
        if self.target != Some(id) || self.cell != cell_hit {
            self.target = Some(id);
            self.cell = cell_hit;
            self.anchor = (0, 0);
            self.focus = (0, 0);
        }
        let pos = match self.layout_now(&placed) {
            Some((layout, m)) => fp(layout.hit(m.inverse() * pt)),
            None => (0, 0),
        };
        self.set_caret(pos, extend);
    }

    pub fn select_word(&mut self, slide: usize, x: f32, y: f32) {
        self.click(slide, x, y, false);
        let here = self.focus;
        if let Some(body) = self.body() {
            let (a, b) = edit::word_at(body, here);
            self.anchor = a;
            self.focus = b;
        }
    }

    pub fn select_all(&mut self) {
        if let Some(body) = self.body() {
            let end = edit::end(body);
            self.anchor = (0, 0);
            self.focus = end;
            self.pending = None;
            self.typing = false;
        }
    }

    fn move_vertical(&mut self, down: bool, extend: bool) {
        if self.target.is_none() {
            return;
        }
        let placed = self.placed();
        let Some((layout, _)) = self.layout_now(&placed) else { return };
        let here = self.focus;
        let x = match self.goal_x {
            Some(x) => x,
            None => layout.caret(tp(here)).map(|c| c.0).unwrap_or(0.0),
        };
        let to = fp(layout.vertical(tp(here), down, x));
        self.set_caret(to, extend);
        self.goal_x = Some(x);
    }

    fn move_line_edge(&mut self, end: bool, extend: bool) {
        if self.target.is_none() {
            return;
        }
        let placed = self.placed();
        let Some((layout, _)) = self.layout_now(&placed) else { return };
        let (a, b) = layout.line_bounds(tp(self.focus));
        self.set_caret(fp(if end { b } else { a }), extend);
    }

    pub fn key(&mut self, key: &str, shift: bool, ctrl: bool) -> Result<()> {
        if self.target.is_none() {
            if self.picked.is_some() && matches!(key, "Delete" | "Backspace") {
                return self.object_op("delete", "");
            }
            return Ok(());
        }
        match key {
            "Backspace" => self.delete(false, ctrl),
            "Delete" => self.delete(true, ctrl),
            "Enter" => self.type_text("\n"),
            "Tab" => self.next_cell(!shift),
            "ArrowLeft" | "ArrowRight" => {
                let fwd = key == "ArrowRight";
                self.goal_x = None;
                if self.has_selection() && !shift {
                    let (a, b) = self.ordered();
                    self.set_caret(if fwd { b } else { a }, false);
                } else if let Some(body) = self.body() {
                    let here = self.focus;
                    let p = if ctrl { edit::word_move(body, here, fwd) } else { edit::char_move(body, here, fwd) };
                    self.set_caret(p, shift);
                }
                Ok(())
            }
            "ArrowUp" | "ArrowDown" => {
                self.move_vertical(key == "ArrowDown", shift);
                Ok(())
            }
            "Home" | "End" => {
                let end = key == "End";
                if ctrl {
                    let p = if end { self.body().map(edit::end).unwrap_or((0, 0)) } else { (0, 0) };
                    self.set_caret(p, shift);
                } else {
                    self.move_line_edge(end, shift);
                }
                Ok(())
            }
            other => bail!("unknown key {other}"),
        }
    }

    // ---- objects: shapes, pictures, tables as a whole ----

    /// What is selected: the box being edited, or the object clicked.
    fn selected(&self) -> Option<ShapeId> {
        self.target.or(self.picked)
    }

    /// The box of a top-level shape of the current slide, as drawn.
    fn obj_xfrm(&self, id: ShapeId) -> Option<deckcraft_model::Xfrm> {
        let slide = self.pres.slides.get(self.slide)?;
        let shape = slide.shapes.iter().find(|s| s.id == id)?;
        let ctx = Ctx::for_slide(&self.pres, slide)?;
        Some(resolve::xfrm(&ctx, shape))
    }

    fn object_info(&self) -> Option<ObjectInfo> {
        let id = self.selected()?;
        let slide = self.pres.slides.get(self.slide)?;
        let shape = slide.shapes.iter().find(|s| s.id == id)?;
        let x = self.obj_xfrm(id)?;
        let (kind, crop) = match &shape.kind {
            ShapeKind::Picture { fill } => ("picture", Some(fill.crop.map(|c| c as f32))),
            ShapeKind::Table(_) => ("table", None),
            ShapeKind::Group { .. } => ("group", None),
            ShapeKind::Shape => ("shape", None),
            _ => ("other", None),
        };
        Some(ObjectInfo { page: self.slide, kind: kind.into(), x: x.x as f32, y: x.y as f32, w: x.w as f32, h: x.h as f32, rot: x.rot as f32, crop, editing: self.target.is_some() })
    }

    /// A change to the selected object. `op`: `xform` (`x,y,w,h,rot` in points), `fill` / `line` (`#rrggbb` or
    /// `none`), `line_width` (points), `front` `back` `forward` `backward`, `delete`, `duplicate`, `crop`
    /// (`left,top,right,bottom` edge moves in points) and `replace` (a picture file). One undo step.
    pub fn object_op(&mut self, op: &str, value: &str) -> Result<()> {
        let Some(id) = self.selected() else { bail!("select a shape or picture first") };
        let Some(base) = self.obj_xfrm(id) else { bail!("select the whole object (not something inside a group)") };
        // a copy gets its own ids before the slide is borrowed
        let copy = if op == "duplicate" {
            let mut c = self.pres.slides[self.slide].shapes.iter().find(|s| s.id == id).cloned().ok_or_else(|| anyhow!("that object is gone"))?;
            renumber(&mut self.pres, &mut c)?;
            Some(c)
        } else {
            None
        };
        let replacement = if op == "replace" { Some(self.load_media(value)?.0) } else { None };
        self.checkpoint_slides();
        let slide = Arc::make_mut(&mut self.pres.slides[self.slide]);
        let r = apply_object(slide, id, base, op, value, copy, replacement);
        match r {
            Err(e) => {
                self.undo.pop();
                Err(e)
            }
            Ok(now) => {
                match now {
                    Some(id) => {
                        self.picked = Some(id).filter(|_| self.target.is_none());
                    }
                    None => self.leave_text(),
                }
                if matches!(op, "duplicate") {
                    self.target = None;
                    self.cell = None;
                    self.picked = now;
                }
                self.pending = None;
                self.typing = false;
                self.changed();
                Ok(())
            }
        }
    }

    /// Reads a picture file into the deck: its media id and its size in pixels.
    fn load_media(&mut self, path: &str) -> Result<(deckcraft_model::MediaId, (u32, u32))> {
        let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let ct = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "webp" => "image/webp",
            "tif" | "tiff" => "image/tiff",
            _ => bail!("not a picture file (png, jpg, gif, bmp, webp or tiff)"),
        };
        if std::fs::metadata(path).map_err(|e| anyhow!("cannot read {path}: {e}"))?.len() > 40 << 20 {
            bail!("the picture is larger than 40 MB");
        }
        let bytes = std::fs::read(path).map_err(|e| anyhow!("cannot read {path}: {e}"))?;
        let dims = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format()?.into_dimensions().map_err(|e| anyhow!("cannot read the picture: {e}"))?;
        let name = std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or("image").to_string();
        let id = self.pres.add_media(&name, ct, bytes).ok_or_else(|| anyhow!("the deck cannot hold more items"))?;
        Ok((id, dims))
    }

    /// Puts a picture in the middle of the current slide (at most 60 % of the slide each way) and selects it.
    pub fn insert_picture(&mut self, path: &str) -> Result<()> {
        let (media, (pw, ph)) = self.load_media(path)?;
        let sz = self.pres.slide_size;
        let (nw, nh) = (pw.max(1) as f64 * 0.75, ph.max(1) as f64 * 0.75);
        let k = (sz.width * 0.6 / nw).min(sz.height * 0.6 / nh).min(1.0);
        let (w, h) = (nw * k, nh * k);
        let id = ShapeId(self.pres.alloc_id().ok_or_else(|| anyhow!("the deck cannot hold more items"))?);
        let name = std::path::Path::new(path).file_stem().and_then(|n| n.to_str()).unwrap_or("Picture").to_string();
        self.checkpoint_slides();
        let slide = Arc::make_mut(&mut self.pres.slides[self.slide]);
        slide.shapes.push(Shape {
            id,
            name,
            xfrm: Some(deckcraft_model::Xfrm::new((sz.width - w) / 2.0, (sz.height - h) / 2.0, w, h)),
            kind: ShapeKind::Picture { fill: deckcraft_model::style::PictureFill { media, ..Default::default() } },
            ..Default::default()
        });
        self.leave_text();
        self.picked = Some(id);
        self.changed();
        Ok(())
    }

    // ---- tables ----

    /// Tab: the next cell (Shift+Tab: the one before), its text selected. Tab in the last cell adds a row.
    fn next_cell(&mut self, forward: bool) -> Result<()> {
        let (Some(id), Some(cur)) = (self.target, self.cell) else { return Ok(()) };
        let order: Vec<(usize, usize)> = {
            let placed = self.placed();
            let Some(t) = placed.tables.iter().find(|t| t.id == id) else { return Ok(()) };
            t.cells.iter().map(|c| (c.row, c.col)).collect()
        };
        let i = order.iter().position(|p| *p == cur).unwrap_or(0);
        if forward && i + 1 >= order.len() {
            return self.table_op("row_end", "");
        }
        let next = if forward { order[i + 1] } else { order[i.saturating_sub(1)] };
        self.cell = Some(next);
        self.pending = None;
        self.goal_x = None;
        self.select_all();
        Ok(())
    }

    /// A change to the table the caret is in. `op`: `row_above`, `row_below`, `col_left`, `col_right`,
    /// `delete_row`, `delete_col`, `row_end` (a row after the last one) or `fill` (the cell's background, `#rrggbb`
    /// or `none`). One undo step.
    pub fn table_op(&mut self, op: &str, value: &str) -> Result<()> {
        let (Some(id), Some((r, c))) = (self.target, self.cell) else { bail!("click a table cell first") };
        fn run(pres: &mut Presentation, slide: usize, id: ShapeId, op: &str, value: &str, r: usize, c: usize) -> Result<(usize, usize)> {
            let sl = pres.slides.get_mut(slide).ok_or_else(|| anyhow!("no such slide"))?;
            let sl = Arc::make_mut(sl);
            let shape = find_mut(&mut sl.shapes, id).ok_or_else(|| anyhow!("that table is gone"))?;
            let ShapeKind::Table(t) = &mut shape.kind else { bail!("that is not a table") };
            let (rs, cs) = t.cell(r, c).map(|x| (x.row_span.max(1) as usize, x.grid_span.max(1) as usize)).unwrap_or((1, 1));
            let full = || anyhow!("the table cannot hold more cells");
            let (mut r2, mut c2) = (r, c);
            match op {
                "row_above" => {
                    t.insert_row(r).then_some(()).ok_or_else(full)?;
                    r2 += 1;
                }
                "row_below" => t.insert_row(r + rs).then_some(()).ok_or_else(full)?,
                "row_end" => {
                    let n = t.n_rows();
                    t.insert_row(n).then_some(()).ok_or_else(full)?;
                    (r2, c2) = (n, 0);
                }
                "col_left" => {
                    t.insert_col(c).then_some(()).ok_or_else(full)?;
                    c2 += 1;
                }
                "col_right" => t.insert_col(c + cs).then_some(()).ok_or_else(full)?,
                "delete_row" => {
                    if !t.delete_row(r) {
                        bail!("a table needs at least one row");
                    }
                    r2 = r.min(t.n_rows() - 1);
                }
                "delete_col" => {
                    if !t.delete_col(c) {
                        bail!("a table needs at least one column");
                    }
                    c2 = c.min(t.n_cols() - 1);
                }
                "fill" => {
                    let fill = if value == "none" { None } else { Some(Fill::solid(ColorRef::rgb(parse_color(value)?))) };
                    t.cell_mut(r, c).ok_or_else(|| anyhow!("that cell is gone"))?.fill = fill;
                }
                other => bail!("unknown table change {other}"),
            }
            Ok((r2, c2))
        }
        self.checkpoint_slides();
        match run(&mut self.pres, self.slide, id, op, value, r, c) {
            Err(e) => {
                self.undo.pop();
                Err(e)
            }
            Ok(at) => {
                self.cell = Some(at);
                self.anchor = (0, 0);
                self.focus = (0, 0);
                self.pending = None;
                self.typing = false;
                self.goal_x = None;
                self.changed();
                Ok(())
            }
        }
    }

    // ---- editing ----

    fn delete(&mut self, forward: bool, word: bool) -> Result<()> {
        if self.has_selection() {
            self.checkpoint();
            let (a, b) = self.ordered();
            let at = edit::delete(self.body_mut()?, a, b);
            self.set_caret(at, false);
            self.changed();
            return Ok(());
        }
        let here = self.focus;
        let Some(body) = self.body() else { return Ok(()) };
        let other = if word { edit::word_move(body, here, forward) } else { edit::char_move(body, here, forward) };
        if other == here {
            return Ok(());
        }
        self.checkpoint();
        let at = if word { edit::delete_word(self.body_mut()?, here, forward) } else {
            let (a, b) = if forward { (here, other) } else { (other, here) };
            edit::delete(self.body_mut()?, a, b)
        };
        self.set_caret(at, false);
        self.changed();
        Ok(())
    }

    /// Types `text` at the caret (over the selection, if any). A line break starts a new paragraph.
    pub fn type_text(&mut self, text: &str) -> Result<()> {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if text.is_empty() || self.target.is_none() {
            return Ok(());
        }
        // consecutive typing at the caret is one undo step
        let join = self.typing && !self.has_selection() && !text.contains('\n');
        if !join {
            self.checkpoint();
        }
        if self.has_selection() {
            let (a, b) = self.ordered();
            let at = edit::delete(self.body_mut()?, a, b);
            self.set_caret(at, false);
        }
        let at = self.focus;
        let props = self.pending.take();
        let after = edit::insert(self.body_mut()?, at, &text, props);
        self.focus = after;
        self.anchor = after;
        self.goal_x = None;
        self.typing = !text.contains('\n');
        self.changed();
        Ok(())
    }

    fn apply_chars(&mut self, f: &dyn Fn(&mut RunProps)) -> Result<()> {
        if self.target.is_none() {
            bail!("click on some text first");
        }
        if !self.has_selection() {
            // nothing selected: what is typed next gets it
            let mut p = match &self.pending {
                Some(p) => p.clone(),
                None => self.body().map(|b| edit::props_at(b, self.focus)).unwrap_or_default(),
            };
            f(&mut p);
            self.pending = Some(p);
            return Ok(());
        }
        self.checkpoint();
        let (a, b) = self.ordered();
        edit::format(self.body_mut()?, a, b, f);
        self.typing = false;
        self.changed();
        Ok(())
    }

    pub fn format(&mut self, kind: &str, value: &str) -> Result<()> {
        let now = self.format_at();
        match kind {
            "bold" => {
                let v = !now.bold;
                self.apply_chars(&move |p| p.bold = Some(v))
            }
            "italic" => {
                let v = !now.italic;
                self.apply_chars(&move |p| p.italic = Some(v))
            }
            "underline" => {
                let v = if now.underline { "none" } else { "sng" };
                self.apply_chars(&move |p| p.underline = Some(v.to_string()))
            }
            "size" | "sizeDelta" => {
                let n: f64 = value.parse().map_err(|_| anyhow!("not a size: {value}"))?;
                let size = if kind == "size" { n } else { now.size as f64 + n };
                let size = size.clamp(1.0, 400.0);
                self.apply_chars(&move |p| p.size = Some(size))
            }
            "font" => {
                let name = value.trim().to_string();
                if name.is_empty() {
                    bail!("no font name");
                }
                self.apply_chars(&move |p| p.font = Some(name.clone()))
            }
            "color" => {
                let c = parse_color(value)?;
                self.apply_chars(&move |p| p.fill = Some(Fill::solid(ColorRef::rgb(c))))
            }
            "highlight" => {
                let c = if value == "none" { None } else { Some(parse_color(value)?) };
                self.apply_chars(&move |p| p.highlight = c.map(ColorRef::rgb))
            }
            "align" => {
                let al = match value {
                    "left" => Align::Left,
                    "center" => Align::Center,
                    "right" => Align::Right,
                    "justify" => Align::Justify,
                    other => bail!("unknown alignment {other}"),
                };
                if self.target.is_none() {
                    bail!("click on some text first");
                }
                self.checkpoint();
                let (a, b) = self.ordered();
                for p in self.body_mut()?.paragraphs.iter_mut().skip(a.0).take(b.0 + 1 - a.0) {
                    p.props.align = Some(al);
                }
                self.typing = false;
                self.changed();
                Ok(())
            }
            other => bail!("unknown format {other}"),
        }
    }

    /// The text of slide `index`, one entry per box paragraph (for tests and checks).
    pub fn texts(&self, index: usize) -> Vec<String> {
        let Some(slide) = self.pres.slides.get(index) else { return vec![] };
        fn walk(shapes: &[Shape], out: &mut Vec<String>) {
            for s in shapes {
                if let Some(b) = &s.text {
                    out.extend(b.paragraphs.iter().map(|p| p.runs.iter().map(|r| r.text.as_str()).collect::<String>()));
                }
                if let ShapeKind::Table(t) = &s.kind {
                    for cell in t.rows.iter().flat_map(|r| r.cells.iter()) {
                        out.extend(cell.text.paragraphs.iter().map(|p| p.runs.iter().map(|r| r.text.as_str()).collect::<String>()));
                    }
                }
                if let ShapeKind::Group { children, .. } = &s.kind {
                    walk(children, out);
                }
            }
        }
        let mut v = vec![];
        walk(&slide.shapes, &mut v);
        v
    }

    /// One slide (from 0) as PNG; `scale` is pixels per point.
    ///
    /// With `prompts` the slide is drawn as in an editor: empty placeholders show their prompt ("Click to add
    /// title") and a dashed outline, so it is clear where to click. The keys are `title`, `subtitle`, `body`,
    /// `chart`, `table`, `picture`, `media` and `diagram`; a kind without an entry keeps the built-in English prompt.
    pub fn render(&mut self, slide: usize, scale: f64, prompts: Option<&HashMap<String, String>>) -> Result<Vec<u8>> {
        if slide >= self.pres.slides.len() {
            bail!("slide {slide} out of range ({} slides)", self.pres.slides.len());
        }
        let scale = if scale.is_finite() { scale.clamp(0.1, 6.0) } else { 1.0 };
        let list: Vec<(PhType, String)> = prompts.map(prompt_list).unwrap_or_default();
        // the box being typed into shows no prompt
        let editing = self.target.filter(|_| self.slide == slide);
        let opts = deckcraft_render::RenderOpts { scale, edit: prompts.is_some(), prompts: &list, editing_text: editing, ..Default::default() };
        let img = deckcraft_render::render_slide(&self.pres, slide, &opts);
        Ok(img.to_png_at(deckcraft_render::dpi_for_scale(scale)))
    }

    /// Writes the working copy as a new .pptx.
    pub fn save_as(&self, path: &str) -> Result<()> {
        if std::path::Path::new(path) == std::path::Path::new(&self.source) {
            bail!("the original file is not overwritten; choose another name");
        }
        let bytes = deckcraft_pptx::export(&self.pres).map_err(|e| anyhow!("pptx write: {e}"))?;
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckcraft_model::Table;

    fn sample() -> Option<std::path::PathBuf> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/Elm Elementary School.pptx");
        p.exists().then_some(p)
    }

    /// Clicks into the first text of slide 0 and returns where it was clicked.
    fn click_text(s: &mut PptxSession) -> bool {
        let placed = s.placed();
        let Some(t) = placed.texts.iter().find(|t| t.own && t.layout.runs.iter().any(|r| !r.glyphs.is_empty())) else { return false };
        let run = t.layout.runs.iter().find(|r| !r.glyphs.is_empty()).unwrap();
        let g = run.glyphs[0];
        let p = t.transform * Point::new(g.1 + 1.0, g.2 - run.size * 0.3);
        s.click(0, p.x as f32, p.y as f32, false);
        s.target.is_some()
    }

    #[test]
    fn click_type_format_undo_and_save() {
        let Some(path) = sample() else { return };
        let mut s = PptxSession::open(path.to_str().unwrap()).unwrap();
        assert!(click_text(&mut s), "a click on text finds its box");
        let st = s.state();
        assert!(st.caret.is_some() && st.frame.is_some());
        let before = s.texts(0);
        s.key("Home", false, true).unwrap();
        s.type_text("Hi ").unwrap();
        s.type_text("there ").unwrap();
        assert_ne!(s.texts(0), before);
        assert!(s.texts(0).iter().any(|t| t.starts_with("Hi there ")));
        // typing in one go is one undo step
        assert!(s.undo());
        assert_eq!(s.texts(0), before);
        assert!(s.redo());
        // select a word and format it
        s.key("Home", false, true).unwrap();
        for _ in 0..2 {
            s.key("ArrowRight", true, false).unwrap();
        }
        assert!(s.state().has_selection);
        s.format("bold", "").unwrap();
        assert!(s.state().format.bold);
        s.format("size", "30").unwrap();
        assert_eq!(s.state().format.size, 30.0);
        s.format("align", "center").unwrap();
        assert_eq!(s.state().format.align, "center");
        s.key("Backspace", false, false).unwrap();
        assert!(s.render(0, 0.5, None).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));

        let dir = std::env::temp_dir().join(format!("xms-pptx-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("out.pptx");
        assert!(s.save_as(s.source().to_string().as_str()).is_err());
        s.save_as(out.to_str().unwrap()).unwrap();
        let back = PptxSession::open(out.to_str().unwrap()).unwrap();
        assert_eq!(back.texts(0), s.texts(0));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn slides_are_added_copied_moved_hidden_and_deleted_with_undo() {
        let Some(path) = sample() else { return };
        let mut s = PptxSession::open(path.to_str().unwrap()).unwrap();
        let n = s.state().pages;
        assert!(n >= 2, "the sample has more than one slide");
        let first = s.texts(0);
        let second = s.texts(1);

        // a blank slide goes where asked and takes the layout of the slide before it
        assert_eq!(s.insert_blank_slide(1).unwrap(), 1);
        assert_eq!(s.state().pages, n + 1);
        assert_eq!(s.texts(0), first);
        assert_eq!(s.texts(2), second);
        assert!(s.render(1, 0.3, None).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));

        // a copy follows its original and has its own ids
        assert_eq!(s.duplicate_slides(&[0]).unwrap(), 1);
        assert_eq!(s.texts(1), first);
        let ids: Vec<u32> = s.pres.slides.iter().map(|x| x.id.0).collect();
        assert_eq!(ids.len(), ids.iter().collect::<HashSet<_>>().len(), "slide ids stay unique");

        // moving puts the slide at the asked place; moving where it already is changes nothing
        let rev = s.state().revision;
        assert_eq!(s.move_slides(&[1], 1).unwrap(), 1);
        assert_eq!(s.state().revision, rev);
        let last = s.state().pages - 1;
        let tail = s.texts(last);
        assert_eq!(s.move_slides(&[last], 0).unwrap(), 0);
        assert_eq!(s.texts(0), tail);

        // hide toggles, and showing again needs every slide of the pick to be hidden
        s.toggle_hidden(&[0, 1]).unwrap();
        assert_eq!(s.state().hidden, vec![0, 1]);
        s.toggle_hidden(&[0, 1]).unwrap();
        assert!(s.state().hidden.is_empty());

        // the last slide of a deck cannot be deleted
        let all: Vec<usize> = (0..s.state().pages).collect();
        assert!(s.delete_slides(&all).is_err());
        let before = s.state().pages;
        s.delete_slides(&[0]).unwrap();
        assert_eq!(s.state().pages, before - 1);

        // every slide operation is one undo step, in reverse order, and redo brings it back
        assert!(s.undo());
        assert_eq!(s.state().pages, before);
        assert_eq!(s.texts(0), tail);
        assert!(s.redo());
        assert_eq!(s.state().pages, before - 1);
        while s.undo() {}
        assert_eq!(s.state().pages, n);
        assert_eq!(s.texts(0), first);
        assert_eq!(s.texts(1), second);
        assert!(!s.state().can_undo && s.state().can_redo);
    }
    #[test]
    fn table_cells_are_typed_into_and_rows_and_columns_change_with_undo() {
        let Some(path) = sample() else { return };
        let mut s = PptxSession::open(path.to_str().unwrap()).unwrap();
        // a 3 x 2 table on the first slide
        let id = ShapeId(s.pres.alloc_id().unwrap());
        {
            let slide = std::sync::Arc::make_mut(&mut s.pres.slides[0]);
            slide.shapes.push(Shape {
                id,
                xfrm: Some(deckcraft_model::Xfrm::new(60.0, 200.0, 300.0, 90.0)),
                kind: ShapeKind::Table(Table::new(3, 2, 300.0, 30.0)),
                ..Default::default()
            });
        }
        s.changed();
        let centre = |s: &mut PptxSession, r: usize, c: usize| {
            let placed = s.placed();
            let cell = placed.tables.iter().find(|t| t.id == id).unwrap().cells.iter().find(|x| x.row == r && x.col == c).unwrap();
            ((cell.rect.x0 + cell.rect.x1) as f32 / 2.0, (cell.rect.y0 + cell.rect.y1) as f32 / 2.0)
        };
        let cells = |s: &PptxSession| match &find(&s.pres.slides[0].shapes, id).unwrap().kind {
            ShapeKind::Table(t) => t.rows.iter().map(|r| r.cells.iter().map(|c| c.text.paragraphs.iter().map(|p| p.runs.iter().map(|r| r.text.as_str()).collect::<String>()).collect::<Vec<_>>().join("\n")).collect::<Vec<_>>()).collect::<Vec<_>>(),
            _ => panic!(),
        };

        // click an empty cell and type into it
        let (x, y) = centre(&mut s, 1, 1);
        s.click(0, x, y, false);
        let st = s.state();
        let t = st.table.expect("the caret is in a table");
        assert_eq!((t.rows, t.cols, t.row, t.col), (3, 2, 1, 1));
        assert!(st.caret.is_some() && st.frame.is_some());
        s.type_text("Q1").unwrap();
        assert_eq!(cells(&s)[1][1], "Q1");
        s.format("bold", "").unwrap();
        assert!(s.state().format.bold);
        assert!(s.render(0, 0.5, None).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));

        // Tab moves on, Shift+Tab back; Tab past the last cell adds a row
        s.key("Tab", false, false).unwrap();
        let t = s.state().table.unwrap();
        assert_eq!((t.row, t.col), (2, 0));
        s.key("Tab", true, false).unwrap();
        assert_eq!(s.state().table.unwrap().col, 1);
        s.key("Tab", false, false).unwrap();
        s.key("Tab", false, false).unwrap();
        let t = s.state().table.unwrap();
        assert_eq!((t.rows, t.row, t.col), (3, 2, 1));
        s.key("Tab", false, false).unwrap();
        let t = s.state().table.unwrap();
        assert_eq!((t.rows, t.row, t.col), (4, 3, 0));

        // rows and columns, each an undo step
        s.table_op("col_left", "").unwrap();
        assert_eq!(s.state().table.unwrap().cols, 3);
        // the caret stays on its own cell; move it onto the new column and delete that
        let (r, c) = s.cell.unwrap();
        s.cell = Some((r, c - 1));
        s.table_op("delete_col", "").unwrap();
        assert_eq!(s.state().table.unwrap().cols, 2);
        s.table_op("fill", "#336699").unwrap();
        s.table_op("row_above", "").unwrap();
        assert_eq!(s.state().table.unwrap().rows, 5);
        assert_eq!(cells(&s)[1][1], "Q1");
        s.table_op("delete_row", "").unwrap();
        assert_eq!(s.state().table.unwrap().rows, 4);
        assert!(s.table_op("bogus", "").is_err());
        assert!(s.undo() && s.undo() && s.undo());
        assert_eq!(cells(&s)[0].len(), 2);
        assert_eq!(cells(&s).len(), 4);
        while s.undo() {}
        assert_eq!(cells(&s).len(), 3);
        assert_eq!(cells(&s)[1][1], "");
        assert!(s.redo());
        assert!(s.render(0, 0.5, None).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));
    }
    #[test]
    fn pictures_and_shapes_are_inserted_moved_styled_ordered_cropped_and_removed_with_undo() {
        let Some(path) = sample() else { return };
        let mut s = PptxSession::open(path.to_str().unwrap()).unwrap();
        let dir = std::env::temp_dir().join(format!("xms-pptx-pic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("red.png");
        image::RgbImage::from_pixel(200, 100, image::Rgb([220, 30, 30])).save(&png).unwrap();
        let blue = dir.join("blue.png");
        image::RgbImage::from_pixel(50, 50, image::Rgb([30, 30, 220])).save(&blue).unwrap();
        let count = |s: &PptxSession| s.pres.slides[0].shapes.len();
        let n = count(&s);

        s.insert_picture(png.to_str().unwrap()).unwrap();
        assert_eq!(count(&s), n + 1);
        let o = s.state().object.expect("the new picture is selected");
        assert_eq!(o.kind, "picture");
        assert!((o.w / o.h - 2.0).abs() < 0.01, "keeps its proportions");
        assert!(s.render(0, 0.4, None).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));

        // move, resize and turn it in one step
        s.object_op("xform", "100,80,300,150,30").unwrap();
        let o = s.state().object.unwrap();
        assert_eq!((o.x, o.y, o.w, o.h, o.rot), (100.0, 80.0, 300.0, 150.0, 30.0));
        // an outline, but no fill colour for a picture
        s.object_op("line", "#00aa00").unwrap();
        s.object_op("line_width", "3").unwrap();
        assert!(s.object_op("fill", "#ffffff").is_err());
        // crop needs it straight; then 20 % off the left edge
        assert!(s.object_op("crop", "60,0,0,0").is_err());
        s.object_op("xform", "100,80,300,150,0").unwrap();
        s.object_op("crop", "60,0,0,0").unwrap();
        let o = s.state().object.unwrap();
        assert!((o.crop.unwrap()[0] - 0.2).abs() < 1e-4);
        assert!((o.x - 160.0).abs() < 1e-3 && (o.w - 240.0).abs() < 1e-3);
        // replace keeps the box and clears the crop
        s.object_op("replace", blue.to_str().unwrap()).unwrap();
        let o = s.state().object.unwrap();
        assert_eq!(o.crop.unwrap(), [0.0; 4]);
        assert!((o.w - 240.0).abs() < 1e-3);

        // order: front, back, and one step
        s.object_op("back", "").unwrap();
        assert_eq!(s.pres.slides[0].shapes[0].name, "red");
        s.object_op("front", "").unwrap();
        assert_eq!(s.pres.slides[0].shapes.last().unwrap().name, "red");
        s.object_op("backward", "").unwrap();
        // copy and delete
        s.object_op("duplicate", "").unwrap();
        assert_eq!(count(&s), n + 2);
        let ids: HashSet<u32> = s.pres.slides[0].shapes.iter().map(|x| x.id.0).collect();
        assert_eq!(ids.len(), n + 2, "ids stay unique");
        s.object_op("delete", "").unwrap();
        assert_eq!(count(&s), n + 1);
        assert!(s.state().object.is_none());
        // Delete on a selected picture removes it too
        s.click(0, 400.0, 150.0, false);
        if s.state().object.is_some() {
            s.key("Delete", false, false).unwrap();
        }
        // everything undoes, step by step
        while s.undo() {}
        assert_eq!(count(&s), n);
        assert!(s.render(0, 0.3, None).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_new_slide_can_be_typed_into() {
        let Some(path) = sample() else { return };
        let mut s = PptxSession::open(path.to_str().unwrap()).unwrap();
        let at = s.insert_blank_slide(1).unwrap();
        s.slide = at;
        let placed = s.placed();
        let boxes: Vec<_> = placed.shapes.iter().map(|p| (p.id, p.rect)).collect();
        assert!(!boxes.is_empty(), "the new slide has placeholders");
        let mut typed = false;
        for (_, r) in boxes {
            s.click(at, (r.x0 + 4.0) as f32, (r.y0 + 4.0) as f32, false);
            if s.target.is_some() && s.type_text("Hello").is_ok() && s.texts(at).iter().any(|t| t.contains("Hello")) {
                typed = true;
                break;
            }
        }
        assert!(typed, "a click in an empty placeholder lets text be typed");
    }
    #[test]
    fn an_empty_placeholder_shows_its_prompt_only_when_asked() {
        let Some(path) = sample() else { return };
        let mut s = PptxSession::open(path.to_str().unwrap()).unwrap();
        let at = s.insert_blank_slide(1).unwrap();
        let plain = s.render(at, 1.0, None).unwrap();
        let mut p = HashMap::new();
        p.insert("title".to_string(), "单击此处添加标题".to_string());
        p.insert("body".to_string(), "单击此处添加文本".to_string());
        let hinted = s.render(at, 1.0, Some(&p)).unwrap();
        assert!(hinted.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_ne!(plain, hinted, "prompts and outlines are drawn on the empty slide");
        // other texts: the same prompts on the slide, a different text is a different picture
        p.insert("title".to_string(), "Title here".to_string());
        assert_ne!(hinted, s.render(at, 1.0, Some(&p)).unwrap());
        // a filled placeholder shows no prompt: typing changes the picture, and the prompt of that box is gone
        s.slide = at;
        let r = s.placed().shapes.iter().map(|x| x.rect).next().unwrap();
        s.click(at, (r.x0 + 4.0) as f32, (r.y0 + 4.0) as f32, false);
        s.type_text("Hello").unwrap();
        assert_ne!(hinted, s.render(at, 1.0, Some(&p)).unwrap());
    }
}
