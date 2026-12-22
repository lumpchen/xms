//! Playing a PowerPoint (.pptx) deck as a slide show: which slide is up, which build step plays next, the
//! slide's transition, the speaker notes. DeckCraft's show state decides what a click, an arrow key or Back
//! does (hidden slides skipped, builds played one click at a time); this module turns that into frames.
//!
//! The picture of any moment is asked for by (phase, time): the transition into the slide, a build step at
//! `t` seconds, or the slide at rest. The caller keeps the clock, so a slow frame never lengthens a
//! transition: it just shows fewer frames.

use anyhow::{anyhow, bail, Result};
use deckcraft_anim::{ShowAction, ShowState};
use deckcraft_model::text::TextBody;
use deckcraft_model::{Presentation, Shape, ShapeId, ShapeKind};
use deckcraft_render::{Image, ParaState, RenderOpts, ShapeState, SlideParts, SlidePart};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Mutex};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ShowInfo {
    /// the slide up (from 0)
    pub slide: usize,
    pub slides: usize,
    /// slide size in points
    pub slide_w: f64,
    pub slide_h: f64,
    /// its place among the slides the show visits (from 1), and how many there are
    pub position: usize,
    pub total: usize,
    /// build steps of the slide, and how many have played
    pub steps: usize,
    pub step: usize,
    /// a build step is playing (or starts by itself once the transition is over)
    pub playing: bool,
    /// seconds of the transition into this slide (0: none)
    pub transition: f64,
    /// seconds of the build step that plays now
    pub step_duration: f64,
    /// the show is over (past the last slide, or left)
    pub ended: bool,
    pub notes: String,
}

/// What a transition needs, drawn once: the two slides (and their parts), so each frame only mixes them.
struct TransitionPictures {
    key: (usize, Option<usize>, u64),
    old: Option<Image>,
    new: Image,
    parts: Option<SlideParts>,
}

pub struct ShowSession {
    pres: Presentation,
    st: ShowState,
    /// transition of the slide just moved to, until something else happens
    transition: f64,
    left: bool,
    /// the slide the show came from at the last move (the outgoing slide of its transition)
    came_from: Option<usize>,
    /// the slide's background and master graphics at the last size drawn: builds redraw only the shapes
    backdrop: Option<((usize, u64), Image)>,
    pictures: Option<TransitionPictures>,
    /// slides drawn at rest ((slide, step, scale) → picture), the last few: the next and previous slide are drawn
    /// while the current one is up, so turning to them shows at once
    rested: Vec<((usize, usize, u64), Image)>,
}

/// Worker threads for the rasteriser, as the editor's own slide show uses.
fn render_threads() -> u16 {
    std::thread::available_parallelism().map(|n| n.get().min(8) as u16).unwrap_or(0)
}

/// `over` laid on `back` (premultiplied RGBA of the same size).
fn over(back: &Image, top: &Image) -> Image {
    if back.width != top.width || back.height != top.height || back.pixels.len() != top.pixels.len() {
        return top.clone();
    }
    let mut out = back.clone();
    for (o, t) in out.pixels.chunks_exact_mut(4).zip(top.pixels.chunks_exact(4)) {
        let k = 255 - t[3] as u32;
        for i in 0..4 {
            o[i] = (t[i] as u32 + (o[i] as u32 * k + 127) / 255).min(255) as u8;
        }
    }
    out
}

/// Width and height (little-endian u32 each), then straight RGBA: what the page puts on a canvas as it is.
fn raw(img: &Image) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + img.pixels.len());
    out.extend_from_slice(&img.width.to_le_bytes());
    out.extend_from_slice(&img.height.to_le_bytes());
    out.extend_from_slice(&img.to_straight());
    out
}

/// A show on a thread of its own. The rasteriser keeps its fonts and glyphs per thread, so a show that
/// always draws on the same one stays warm; frames are asked for from whichever thread the app picks.
pub struct ShowWorker {
    tx: Mutex<mpsc::Sender<Box<dyn FnOnce(&mut ShowSession) + Send>>>,
}

impl ShowWorker {
    pub fn start(mut session: ShowSession) -> ShowWorker {
        let (tx, rx) = mpsc::channel::<Box<dyn FnOnce(&mut ShowSession) + Send>>();
        std::thread::Builder::new()
            .name("xms-slide-show".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    job(&mut session);
                }
            })
            .ok();
        ShowWorker { tx: Mutex::new(tx) }
    }

    /// Runs `f` on the show's thread and waits for it.
    pub fn call<T: Send + 'static>(&self, f: impl FnOnce(&mut ShowSession) -> T + Send + 'static) -> Result<T> {
        let (rtx, rrx) = mpsc::channel();
        let job: Box<dyn FnOnce(&mut ShowSession) + Send> = Box::new(move |s| {
            let _ = rtx.send(f(s));
        });
        self.tx.lock().map_err(|_| anyhow!("the show is gone"))?.send(job).map_err(|_| anyhow!("the show is gone"))?;
        rrx.recv().map_err(|_| anyhow!("the show stopped while drawing"))
    }
}

fn notes_text(b: &TextBody) -> String {
    b.paragraphs.iter().map(|p| p.runs.iter().map(|r| r.text.as_str()).collect::<String>()).collect::<Vec<_>>().join("\n").trim().to_string()
}

fn state_for(tl: &deckcraft_anim::Timeline, id: ShapeId, step: usize, t: f64) -> ShapeState {
    let a = tl.state(id, None, step, t);
    ShapeState { paras: tl.paragraph_targets(id).into_iter().map(|p| (p, ParaState::from(tl.state(id, Some(p), step, t)))).collect(), ..ShapeState::from(a) }
}

impl ShowSession {
    /// Starts at slide `start` (from 0), also when it is hidden.
    pub fn new(pres: Presentation, start: usize) -> Result<Self> {
        if pres.slides.is_empty() {
            bail!("the presentation has no slides");
        }
        let start = start.min(pres.slides.len() - 1);
        let st = ShowState::start_at(&pres, start);
        Ok(Self { pres, st, transition: 0.0, left: false, came_from: None, backdrop: None, pictures: None, rested: Vec::new() })
    }

    pub fn open(path: &str, start: usize) -> Result<Self> {
        let bytes = crate::unlock::bytes_or_read(std::path::Path::new(path))?;
        let pres = deckcraft_pptx::import(&bytes).map_err(|e| anyhow!("pptx import: {e}"))?;
        Self::new(pres, start)
    }

    fn slide_transition(&self, i: usize) -> f64 {
        match self.pres.slides.get(i).and_then(|s| s.transition.as_ref()) {
            Some(t) if t.kind != "none" && !t.kind.is_empty() => (t.duration_ms as f64 / 1000.0).clamp(0.05, 10.0),
            _ => 0.0,
        }
    }

    pub fn info(&self) -> ShowInfo {
        let slide = self.st.slide.min(self.pres.slides.len().saturating_sub(1));
        let order = deckcraft_anim::show_order(&self.pres);
        let timeline = ShowState::timeline(&self.pres, slide);
        let playing = self.st.playing && !self.st.ended;
        ShowInfo {
            slide,
            slides: self.pres.slides.len(),
            slide_w: self.pres.slide_size.width,
            slide_h: self.pres.slide_size.height,
            position: order.iter().position(|&i| i == slide).map(|p| p + 1).unwrap_or(0),
            total: order.len(),
            steps: ShowState::steps(&self.pres, slide),
            step: self.st.step,
            playing,
            transition: self.transition,
            step_duration: if playing { timeline.step_duration(self.st.step) } else { 0.0 },
            ended: self.st.ended || self.left,
            notes: self.pres.slides.get(slide).map(|s| notes_text(&s.notes)).unwrap_or_default(),
        }
    }

    fn apply(&mut self, action: ShowAction, from: usize) -> ShowInfo {
        self.came_from = match action {
            ShowAction::Slide(i) if i != from => Some(from),
            _ => None,
        };
        self.transition = match action {
            ShowAction::Slide(i) => self.slide_transition(i),
            _ => 0.0,
        };
        if matches!(action, ShowAction::Exit | ShowAction::End) {
            self.left = true;
        }
        self.info()
    }

    /// Click, → or Space: finish the step that is playing, else play the next one, else the next slide.
    pub fn next(&mut self) -> ShowInfo {
        let from = self.st.slide;
        let a = self.st.next(&self.pres);
        self.apply(a, from)
    }

    /// ← or Backspace: undo the last step, else the previous slide fully built.
    pub fn prev(&mut self) -> ShowInfo {
        let from = self.st.slide;
        let a = self.st.prev(&self.pres);
        let mut info = self.apply(a, from);
        // a slide reached by going back shows at once
        self.transition = 0.0;
        info.transition = 0.0;
        info
    }

    /// The step that was playing is over.
    pub fn step_done(&mut self) -> ShowInfo {
        let from = self.st.slide;
        let a = self.st.step_done(&self.pres);
        self.apply(a, from)
    }

    /// Jumps to slide `i` (from 0), hidden or not.
    pub fn goto(&mut self, i: usize) -> ShowInfo {
        let i = i.min(self.pres.slides.len().saturating_sub(1));
        let from = self.st.slide;
        let a = self.st.goto(&self.pres, i);
        self.apply(a, from)
    }

    /// Slide `slide` with `step` build steps played, at rest, at `scale` pixels per point. Kept for next time.
    fn rest(&mut self, slide: usize, step: usize, scale: f64) -> Image {
        let key = (slide, step, scale.to_bits());
        if let Some((_, img)) = self.rested.iter().find(|(k, _)| *k == key) {
            return img.clone();
        }
        let tl = ShowState::timeline(&self.pres, slide);
        let f = |id: ShapeId| state_for(&tl, id, step, 0.0);
        let opts = RenderOpts { scale, threads: render_threads(), state: if tl.is_empty() { None } else { Some(&f) }, ..Default::default() };
        let img = deckcraft_render::render_slide(&self.pres, slide, &opts);
        self.rested.push((key, img.clone()));
        if self.rested.len() > 6 {
            self.rested.remove(0);
        }
        img
    }

    /// Draws the slides a click or a key is likely to turn to (the next one as it first appears, the previous one
    /// fully built), so that turning to them costs only sending the picture.
    pub fn prefetch(&mut self, scale: f64) {
        let scale = if scale.is_finite() { scale.clamp(0.1, 6.0) } else { 1.0 };
        let here = self.st.slide;
        if let Some(n) = self.st.peek_next(&self.pres).filter(|&n| n != here) {
            self.rest(n, 0, scale);
        }
        let order = deckcraft_anim::show_order(&self.pres);
        if let Some(p) = order.iter().position(|&i| i == here).and_then(|p| p.checked_sub(1)).and_then(|p| order.get(p).copied()) {
            let done = ShowState::steps(&self.pres, p);
            self.rest(p, done, scale);
        }
    }

    /// Everything the page needs to play the transition into the slide itself, on the graphics card: the pictures the
    /// transition mixes (drawn once) and the placement of every layer at `frames` evenly spaced moments. Nothing more
    /// crosses over while it plays. `None` when the transition is not made of layers (morph) or there is none.
    ///
    /// All 32-bit words, little-endian: `w h nimg`, then per picture `id` and `w*h` RGBA words (straight alpha);
    /// then `frames`, and per frame `nlayers`, per layer `tex nv ni`, `nv` vertices of five floats (x y u v alpha;
    /// x y in 0..1 from the top left) and `ni` triangles of three indices. Picture ids: 0 old, 1 new, 2 old
    /// background, 3 new background, 4 old content, 5 new content; 6 is black and 7 white (no picture).
    pub fn transition_pack(&mut self, scale: f64, frames: usize) -> Result<Option<Vec<u8>>> {
        let scale = if scale.is_finite() { scale.clamp(0.1, 6.0) } else { 1.0 };
        let slide = self.st.slide.min(self.pres.slides.len().saturating_sub(1));
        let Some(tr) = self.pres.slides.get(slide).and_then(|s| s.transition.as_ref()) else { return Ok(None) };
        let (kind, option) = (tr.kind.clone(), tr.option.clone());
        if kind == "morph" {
            // a morph moves, resizes and re-sets its text and outlines at every moment, so the backend draws each frame
            return Ok(None);
        }
        if kind == "none" || kind.is_empty() {
            return Ok(None);
        }
        let frames = frames.clamp(2, 300);
        let step = self.st.step;
        let new = self.rest(slide, step, scale);
        let old = match self.came_from {
            Some(i) if i < self.pres.slides.len() => {
                let done = ShowState::steps(&self.pres, i);
                Some(self.rest(i, done, scale))
            }
            _ => None,
        };
        let opts = RenderOpts { scale, threads: render_threads(), ..Default::default() };
        let parts = deckcraft_anim::uses_slide_parts(&kind, &option).then(|| SlideParts::render(&self.pres, self.came_from, slide, &opts));
        let mut pics: Vec<(u32, &Image)> = vec![(1, &new)];
        if let Some(o) = &old {
            pics.push((0, o));
        }
        if let Some(p) = &parts {
            if let Some(i) = &p.old_back {
                pics.push((2, i));
            }
            pics.push((3, &p.new_back));
            if let Some(i) = &p.old_content {
                pics.push((4, i));
            }
            pics.push((5, &p.new_content));
        }
        let have = |id: u32| pics.iter().any(|(k, _)| *k == id);
        let (w, h) = (new.width, new.height);
        let mut out: Vec<u8> = Vec::new();
        let word = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        word(&mut out, w);
        word(&mut out, h);
        word(&mut out, pics.len() as u32);
        for (id, img) in &pics {
            if img.width != w || img.height != h {
                bail!("the transition pictures differ in size");
            }
            word(&mut out, *id);
            out.extend_from_slice(&img.to_straight());
        }
        let aspect = self.pres.slide_size.width / self.pres.slide_size.height.max(1.0);
        word(&mut out, frames as u32);
        for f in 0..frames {
            let t = f as f64 / (frames - 1) as f64;
            let mut layers = Vec::new();
            for l in deckcraft_anim::transition_frame(&kind, &option, t, aspect) {
                // what the page can draw: a part without the parts draws its whole slide (or nothing); no outgoing slide is black
                let src = if l.source.is_part() && parts.is_none() {
                    match l.source.whole() {
                        Some(s) => s,
                        None => continue,
                    }
                } else {
                    l.source
                };
                let id = match src {
                    deckcraft_anim::Source::Old => 0,
                    deckcraft_anim::Source::New => 1,
                    deckcraft_anim::Source::OldBack => 2,
                    deckcraft_anim::Source::NewBack => 3,
                    deckcraft_anim::Source::OldContent => 4,
                    deckcraft_anim::Source::NewContent => 5,
                    deckcraft_anim::Source::Black => 6,
                    deckcraft_anim::Source::White => 7,
                };
                let id = if id < 6 && !have(id) {
                    if id == 4 {
                        continue;
                    }
                    6
                } else {
                    id
                };
                layers.push((id, deckcraft_anim::layer_mesh(&l)));
            }
            word(&mut out, layers.len() as u32);
            for (id, (verts, tris)) in layers {
                word(&mut out, id);
                word(&mut out, verts.len() as u32);
                word(&mut out, tris.len() as u32);
                for v in &verts {
                    for x in [v.pos[0], v.pos[1], v.uv[0], v.uv[1], v.a] {
                        out.extend_from_slice(&(x as f32).to_le_bytes());
                    }
                }
                for t in &tris {
                    for k in t {
                        word(&mut out, *k);
                    }
                }
            }
        }
        Ok(Some(out))
    }

    /// What the page needs to play the build step that is up on the graphics card: the slide cut into pictures in
    /// drawing order (the background, then the shapes that do not move in runs, each moving shape alone, a moving
    /// shape's paragraphs that build one by one each alone), and for `frames`-many moments of the step how every
    /// moving piece is placed. Colour changes (fill colour, desaturation) are five pictures of the shape the page
    /// mixes between. `None` only when the step has something this cannot show (an effect on a shape inside a group,
    /// a flipped shape, too many pieces): the page then asks for each frame.
    ///
    /// 32-bit little-endian words: `ntex`, floats `slide_w slide_h` (points); per picture words `w h`, floats
    /// `x y w h` (its place on the slide, points), then `w*h` RGBA words (straight alpha); `nlayers`, then per layer
    /// words `moving tex` and floats `cx cy w h rot` (the shape's centre and box in points, its turn in degrees);
    /// `frames`, then per frame and per moving layer (in layer order) sixteen floats: `opacity offset_x offset_y
    /// scale_x scale_y rotate_deg has_clip left top right bottom local_x local_y tex_a tex_b mix` (clip in 0..1 of the
    /// box; local offset in the shape's own axes; the two pictures to mix, by index).
    pub fn step_pack(&mut self, scale: f64, frames: usize) -> Result<Option<Vec<u8>>> {
        if !(self.st.playing && !self.st.ended) {
            return Ok(None);
        }
        let scale = if scale.is_finite() { scale.clamp(0.1, 6.0) } else { 1.0 };
        let slide = self.st.slide.min(self.pres.slides.len().saturating_sub(1));
        let step = self.st.step;
        let tl = ShowState::timeline(&self.pres, slide);
        let dur = tl.step_duration(step);
        if !(dur > 0.0) || tl.is_empty() {
            return Ok(None);
        }
        let shapes: &Vec<Shape> = &self.pres.slides[slide].shapes;
        fn walk(sh: &Shape, top: usize, map: &mut HashMap<ShapeId, usize>) {
            map.insert(sh.id, top);
            if let ShapeKind::Group { children, .. } = &sh.kind {
                for c in children {
                    walk(c, top, map);
                }
            }
        }
        let mut owner: HashMap<ShapeId, usize> = HashMap::new();
        for (i, sh) in shapes.iter().enumerate() {
            walk(sh, i, &mut owner);
        }
        #[derive(Clone, PartialEq)]
        enum Kind {
            Plain,
            /// colour changes: pictures at five moments
            Keyed,
            /// paragraphs that build by themselves
            Paras(Vec<usize>),
        }
        let mut moving: HashMap<usize, Kind> = HashMap::new();
        for (&id, &top) in &owner {
            let a = tl.state(id, None, step, 0.0);
            let b = tl.state(id, None, step, dur / 2.0);
            let c = tl.state(id, None, step, dur);
            let mut targets = tl.paragraph_targets(id);
            targets.sort_unstable();
            targets.dedup();
            if a == b && b == c && targets.is_empty() {
                continue;
            }
            if shapes[top].id != id {
                return Ok(None);
            }
            if shapes[top].xfrm.as_ref().is_some_and(|x| x.flip_h || x.flip_v) {
                return Ok(None);
            }
            let colour = |s: &deckcraft_anim::AnimState| s.tint.is_some() || s.text_desaturation != 0.0;
            if targets.is_empty() {
                moving.insert(top, if colour(&a) || colour(&b) || colour(&c) { Kind::Keyed } else { Kind::Plain });
            } else {
                let n = shapes[top].text.as_ref().map_or(0, |t| t.paragraphs.len());
                if targets.iter().any(|p| *p >= n) || colour(&a) || colour(&b) || colour(&c) {
                    return Ok(None);
                }
                for p in &targets {
                    let ps = [0.0, dur / 2.0, dur].map(|t| tl.state(id, Some(*p), step, t));
                    if ps.iter().any(colour) {
                        return Ok(None);
                    }
                }
                moving.insert(top, Kind::Paras(targets));
            }
        }
        if moving.is_empty() {
            return Ok(None);
        }
        let placed = deckcraft_render::place_slide(&self.pres, slide);
        let threads = render_threads();
        let plain = RenderOpts { scale, threads, ..Default::default() };
        let hidden = || ShapeState { visible: false, ..Default::default() };
        let (sw, sh_) = (self.pres.slide_size.width, self.pres.slide_size.height);
        struct Tex {
            img: Image,
            org: [f64; 2],
            size: [f64; 2],
        }
        let back = deckcraft_render::render_slide_part(&self.pres, slide, SlidePart::Backdrop, &plain);
        let k = back.width as f64 / sw.max(1.0);
        let mut texs: Vec<Tex> = vec![Tex { img: back, org: [0.0, 0.0], size: [sw, sh_] }];
        // `crop` is the box in points to keep (None: the whole slide)
        let mut add = |texs: &mut Vec<Tex>, img: Image, crop: Option<[f64; 4]>| -> u32 {
            let t = match crop {
                None => Tex { img, org: [0.0, 0.0], size: [sw, sh_] },
                Some([x0, y0, x1, y1]) => {
                    // A shape may sit partly or wholly off the slide (animated in from outside); clamp the crop to
                    // the picture instead of letting px0 pass its right or bottom edge.
                    let (iw, ih) = (img.width as usize, img.height as usize);
                    let px0 = ((x0 * k).floor().max(0.0) as usize).min(iw);
                    let py0 = ((y0 * k).floor().max(0.0) as usize).min(ih);
                    let px1 = ((x1 * k).ceil().max(0.0) as usize).min(iw).max(px0);
                    let py1 = ((y1 * k).ceil().max(0.0) as usize).min(ih).max(py0);
                    let (copy_w, copy_h) = (px1 - px0, py1 - py0);
                    let (cw, ch) = (copy_w.max(1), copy_h.max(1));
                    let mut pixels = vec![0u8; cw * ch * 4];
                    for y in 0..copy_h {
                        let src = ((py0 + y) * iw + px0) * 4;
                        let dst = y * cw * 4;
                        if copy_w > 0 {
                            pixels[dst..dst + copy_w * 4].copy_from_slice(&img.pixels[src..src + copy_w * 4]);
                        }
                    }
                    Tex { org: [px0 as f64 / k, py0 as f64 / k], size: [cw as f64 / k, ch as f64 / k], img: Image { width: cw as u32, height: ch as u32, pixels } }
                }
            };
            texs.push(t);
            texs.len() as u32 - 1
        };
        enum Unit {
            Still,
            Shape(ShapeId),
            Para(ShapeId, usize),
        }
        struct Layer {
            unit: Unit,
            /// pictures: one, or five for a colour change
            tex: Vec<u32>,
            geom: [f64; 5],
        }
        let mut layers: Vec<Layer> = vec![Layer { unit: Unit::Still, tex: vec![0], geom: [0.0; 5] }];
        let mut run: HashSet<usize> = HashSet::new();
        let flush = |run: &mut HashSet<usize>, texs: &mut Vec<Tex>, layers: &mut Vec<Layer>, add: &mut dyn FnMut(&mut Vec<Tex>, Image, Option<[f64; 4]>) -> u32| {
            if run.is_empty() {
                return;
            }
            let any = owner.iter().any(|(id, top)| run.contains(top) && state_for(&tl, *id, step, 0.0).visible);
            if any {
                let f = |id: ShapeId| match owner.get(&id) {
                    Some(t) if run.contains(t) => state_for(&tl, id, step, 0.0),
                    _ => hidden(),
                };
                let o = RenderOpts { scale, threads, state: Some(&f), ..Default::default() };
                let img = deckcraft_render::render_slide_part(&self.pres, slide, SlidePart::Content, &o);
                let t = add(texs, img, None);
                layers.push(Layer { unit: Unit::Still, tex: vec![t], geom: [0.0; 5] });
            }
            run.clear();
        };
        for (i, sh) in shapes.iter().enumerate() {
            let Some(kind) = moving.get(&i) else {
                run.insert(i);
                continue;
            };
            flush(&mut run, &mut texs, &mut layers, &mut add);
            let Some(ps) = placed.shapes.iter().find(|p| p.id == sh.id) else { return Ok(None) };
            let (rw, rh) = (ps.rect.width(), ps.rect.height());
            let phi = sh.xfrm.as_ref().map_or(0.0, |x| x.rot);
            let (bw, bh) = match (&sh.xfrm, phi != 0.0) {
                (Some(x), true) => (x.w, x.h),
                (None, true) => return Ok(None),
                _ => (rw, rh),
            };
            let m = (rw.max(rh) * 0.12).max(36.0);
            let crop = Some([(ps.rect.x0 - m).max(0.0), (ps.rect.y0 - m).max(0.0), (ps.rect.x1 + m).min(sw), (ps.rect.y1 + m).min(sh_)]);
            let geom = [(ps.rect.x0 + ps.rect.x1) / 2.0, (ps.rect.y0 + ps.rect.y1) / 2.0, bw, bh, phi];
            let id = sh.id;
            let draw = |st: ShapeState| {
                let f = |q: ShapeId| match owner.get(&q) {
                    Some(t) if *t == i => st.clone(),
                    _ => hidden(),
                };
                let o = RenderOpts { scale, threads, state: Some(&f), ..Default::default() };
                deckcraft_render::render_slide_part(&self.pres, slide, SlidePart::Content, &o)
            };
            match kind {
                Kind::Plain => {
                    let t = add(&mut texs, draw(ShapeState::default()), crop);
                    layers.push(Layer { unit: Unit::Shape(id), tex: vec![t], geom });
                }
                Kind::Keyed => {
                    let mut keys = Vec::new();
                    for q in 0..5 {
                        let a = tl.state(id, None, step, dur * q as f64 / 4.0);
                        keys.push(add(&mut texs, draw(ShapeState { tint: a.tint, text_desaturation: a.text_desaturation, ..Default::default() }), crop));
                    }
                    layers.push(Layer { unit: Unit::Shape(id), tex: keys, geom });
                }
                Kind::Paras(targets) => {
                    let n = sh.text.as_ref().map_or(0, |t| t.paragraphs.len());
                    let off = |p: usize| (p, ParaState { visible: false, ..Default::default() });
                    let t = add(&mut texs, draw(ShapeState { paras: targets.iter().map(|p| off(*p)).collect(), ..Default::default() }), crop);
                    layers.push(Layer { unit: Unit::Shape(id), tex: vec![t], geom });
                    for p in targets {
                        let st = ShapeState { text_only: true, paras: (0..n).filter(|q| q != p).map(off).collect(), ..Default::default() };
                        let t = add(&mut texs, draw(st), crop);
                        layers.push(Layer { unit: Unit::Para(id, *p), tex: vec![t], geom });
                    }
                }
            }
            if texs.len() > 24 {
                return Ok(None);
            }
        }
        flush(&mut run, &mut texs, &mut layers, &mut add);
        if texs.len() > 24 || texs.iter().map(|t| t.img.width as usize * t.img.height as usize).sum::<usize>() > 16_000_000 {
            return Ok(None);
        }
        let mut out: Vec<u8> = Vec::new();
        let word = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        let float = |out: &mut Vec<u8>, v: f64| out.extend_from_slice(&(if v.is_finite() { v as f32 } else { 0.0 }).to_le_bytes());
        word(&mut out, texs.len() as u32);
        float(&mut out, sw);
        float(&mut out, sh_);
        for t in &texs {
            word(&mut out, t.img.width);
            word(&mut out, t.img.height);
            for v in [t.org[0], t.org[1], t.size[0], t.size[1]] {
                float(&mut out, v);
            }
            out.extend_from_slice(&t.img.to_straight());
        }
        word(&mut out, layers.len() as u32);
        for l in &layers {
            word(&mut out, !matches!(l.unit, Unit::Still) as u32);
            word(&mut out, l.tex[0]);
            for v in l.geom {
                float(&mut out, v);
            }
        }
        let frames = frames.clamp(2, 600);
        word(&mut out, frames as u32);
        for f in 0..frames {
            let u = f as f64 / (frames - 1) as f64;
            let t = dur * u;
            for l in layers.iter().filter(|l| !matches!(l.unit, Unit::Still)) {
                let (id, para) = match l.unit {
                    Unit::Shape(id) => (id, None),
                    Unit::Para(id, p) => (id, Some(p)),
                    Unit::Still => continue,
                };
                let a = tl.state(id, None, step, t);
                let mut opacity = if a.visible { a.opacity.clamp(0.0, 1.0) } else { 0.0 };
                let mut local = (0.0, 0.0);
                if let Some(p) = para {
                    let ps = tl.state(id, Some(p), step, t);
                    opacity *= if ps.visible { ps.opacity.clamp(0.0, 1.0) } else { 0.0 };
                    local = (ps.offset_x, ps.offset_y);
                }
                let clip = a.clip.map_or([0.0, 0.0, 0.0, 1.0, 1.0], |[x0, y0, x1, y1]| [1.0, x0, y0, x1, y1]);
                let (ta, tb, mix) = if l.tex.len() > 1 {
                    let pos = u * (l.tex.len() - 1) as f64;
                    let ia = (pos.floor() as usize).min(l.tex.len() - 1);
                    let ib = (ia + 1).min(l.tex.len() - 1);
                    (l.tex[ia], l.tex[ib], pos - ia as f64)
                } else {
                    (l.tex[0], l.tex[0], 0.0)
                };
                for v in [opacity, a.offset_x, a.offset_y, a.scale_x, a.scale_y, a.rotate] {
                    float(&mut out, v);
                }
                for v in clip {
                    float(&mut out, v);
                }
                for v in [local.0, local.1, ta as f64, tb as f64, mix] {
                    float(&mut out, v);
                }
            }
        }
        Ok(Some(out))
    }

    /// The picture: `phase` is `transition` (`t` is progress from 0 to 1), `step` (`t` seconds into the
    /// step that plays) or `static` (the slide at rest; `t` is ignored). `scale` is pixels per point.
    /// Returned as width, height and straight RGBA (see [`raw`]).
    ///
    /// Drawn the way the editor's slide show does it: the rasteriser runs on several threads; a transition
    /// draws its two slides once and each frame only mixes them; a build step draws the slide's shapes over
    /// a background drawn once.
    pub fn frame(&mut self, phase: &str, t: f64, scale: f64) -> Result<Vec<u8>> {
        let scale = if scale.is_finite() { scale.clamp(0.1, 6.0) } else { 1.0 };
        let slide = self.st.slide.min(self.pres.slides.len().saturating_sub(1));
        let t = if t.is_finite() { t.max(0.0) } else { 0.0 };
        let threads = render_threads();
        let key = (slide, scale.to_bits());
        let img = match phase {
            "transition" => {
                let (kind, option) = self
                    .pres
                    .slides
                    .get(slide)
                    .and_then(|s| s.transition.as_ref())
                    .map(|tr| (tr.kind.clone(), tr.option.clone()))
                    .unwrap_or_default();
                let opts = RenderOpts { scale, threads, ..Default::default() };
                if kind == "morph" {
                    deckcraft_render::render_transition(&self.pres, slide, t.min(1.0), &opts)
                } else {
                    let pk = (slide, self.came_from, scale.to_bits());
                    if self.pictures.as_ref().is_none_or(|p| p.key != pk) {
                        let step = self.st.step;
                        let new = self.rest(slide, step, scale);
                        let old = self.came_from.map(|i| deckcraft_render::render_slide(&self.pres, i, &opts));
                        let parts = deckcraft_anim::uses_slide_parts(&kind, &option).then(|| SlideParts::render(&self.pres, self.came_from, slide, &opts));
                        self.pictures = Some(TransitionPictures { key: pk, old, new, parts });
                    }
                    let Some(p) = self.pictures.as_ref() else { bail!("no transition pictures") };
                    let aspect = self.pres.slide_size.width / self.pres.slide_size.height.max(1.0);
                    let layers = deckcraft_anim::transition_frame(&kind, &option, t.min(1.0), aspect);
                    deckcraft_render::composite_transition(p.old.as_ref(), &p.new, p.parts.as_ref(), &layers)
                }
            }
            "step" | "static" => {
                let tl = ShowState::timeline(&self.pres, slide);
                let (step, t) = if phase == "step" { (self.st.step, t) } else { (self.st.step, 0.0) };
                let f = |id: ShapeId| state_for(&tl, id, step, t);
                let opts = RenderOpts { scale, threads, state: if tl.is_empty() { None } else { Some(&f) }, ..Default::default() };
                if phase == "step" {
                    if self.backdrop.as_ref().is_none_or(|(k, _)| *k != key) {
                        let plain = RenderOpts { scale, threads, ..Default::default() };
                        self.backdrop = Some((key, deckcraft_render::render_slide_part(&self.pres, slide, SlidePart::Backdrop, &plain)));
                    }
                    let content = deckcraft_render::render_slide_part(&self.pres, slide, SlidePart::Content, &opts);
                    match &self.backdrop {
                        Some((_, back)) => over(back, &content),
                        None => content,
                    }
                } else {
                    self.rest(slide, step, scale)
                }
            }
            other => bail!("unknown phase {other}"),
        };
        Ok(raw(&img))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Option<ShowSession> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/Elm Elementary School.pptx");
        p.exists().then(|| ShowSession::open(p.to_str().unwrap(), 0).unwrap())
    }

    #[test]
    fn the_show_walks_through_the_slides_and_draws_them() {
        let Some(mut s) = sample() else { return };
        let first = s.info();
        assert_eq!(first.slide, 0);
        assert!(first.total >= 1 && first.position == 1);
        let f = s.frame("static", 0.0, 0.3).unwrap();
        let (w, h) = (u32::from_le_bytes(f[0..4].try_into().unwrap()) as usize, u32::from_le_bytes(f[4..8].try_into().unwrap()) as usize);
        assert_eq!(f.len(), 8 + w * h * 4);
        // a transition draws its two slides once; the frames after the first only mix them
        let t0 = std::time::Instant::now();
        let _ = s.frame("static", 0.0, 2.0).unwrap();
        eprintln!("static frame at 2 px/pt: {:?}", t0.elapsed());
        // clicking on plays the builds, then turns the slide; the clock is the caller's
        let mut guard = 0;
        while s.info().slide == 0 && !s.info().ended && guard < 200 {
            let i = s.next();
            if i.playing {
                assert!(s.frame("step", i.step_duration / 2.0, 0.3).is_ok());
                if let Some(p) = s.step_pack(0.3, 12).unwrap() {
                    let w = |k: usize| u32::from_le_bytes(p[k * 4..k * 4 + 4].try_into().unwrap()) as usize;
                    // pictures, then the layers, then the frames
                    let mut at = 3;
                    for _ in 0..w(0) {
                        at += 2 + 4 + w(at) * w(at + 1);
                    }
                    let layers = w(at);
                    assert!(layers >= 2);
                    at += 1 + layers * 7;
                    assert_eq!(w(at), 12);
                }
                s.step_done();
            }
            guard += 1;
        }
        let moved = s.info();
        if moved.total > 1 {
            assert_eq!(moved.slide, 1);
            if moved.transition > 0.0 {
                assert!(s.frame("transition", 0.5, 0.3).is_ok());
                if let Some(p) = s.transition_pack(0.3, 10).unwrap() {
                    let w = |i: usize| u32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap()) as usize;
                    let (pw, ph, n) = (w(0), w(1), w(2));
                    assert!(pw > 0 && ph > 0 && n >= 1);
                    let frames_at = 3 + n * (1 + pw * ph);
                    assert_eq!(w(frames_at), 10);
                }
            }
            assert_eq!(s.prev().slide, 0);
        }
        assert!(s.frame("bogus", 0.0, 1.0).is_err());
    }
}
