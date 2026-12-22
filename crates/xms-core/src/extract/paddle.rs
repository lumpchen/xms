//! Offline OCR with PP-OCRv4 (PaddleOCR) ONNX models run through ONNX Runtime — no Python, no
//! Tesseract. Detection (DB) finds text boxes, recognition (CRNN + CTC) reads each box.
//!
//! Models live in a folder holding `det.onnx`, `rec.onnx` and, when the recogniser does not carry
//! its own character list, `keys.txt`. Lookup: `XMS_PADDLE_DIR` → `paddle/` or `models/paddle/`
//! next to the executable → `models/paddle/` in any parent folder (a source checkout).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{anyhow, Context, Result};
use image::{imageops::FilterType, RgbImage};
use ort::session::Session;
use ort::value::Tensor;

/// Longest side the detector sees; bigger pages are scaled down to it.
const DET_MAX_SIDE: u32 = 1536;
const DET_THRESH: f32 = 0.3;
const BOX_SCORE: f32 = 0.55;
const UNCLIP: f32 = 1.6;
const REC_HEIGHT: u32 = 48;
const REC_MAX_WIDTH: u32 = 1600;

pub struct Paddle {
    det: Mutex<Session>,
    rec: Mutex<Session>,
    /// Index 0 is the CTC blank.
    chars: Vec<String>,
    _env: ort::environment::Environment,
}

#[derive(Debug, Clone)]
struct TextBox {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

static ENGINE: OnceLock<Option<Paddle>> = OnceLock::new();

/// The shared engine, loaded on first use. `None` when the models are missing or fail to load.
pub fn engine() -> Option<&'static Paddle> {
    ENGINE
        .get_or_init(|| {
            let dir = find_models()?;
            match Paddle::load(&dir) {
                Ok(p) => Some(p),
                Err(e) => {
                    eprintln!("paddle ocr: could not load {}: {e:#}", dir.display());
                    None
                }
            }
        })
        .as_ref()
}

/// Whether the model files are present (cheap: does not load them).
pub fn models_present() -> bool {
    find_models().is_some()
}

fn find_models() -> Option<PathBuf> {
    let ok = |d: &Path| d.join("det.onnx").is_file() && d.join("rec.onnx").is_file();
    if let Ok(p) = std::env::var("XMS_PADDLE_DIR") {
        let p = PathBuf::from(p);
        if ok(&p) {
            return Some(p);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent().map(Path::to_path_buf);
    while let Some(d) = dir {
        for sub in ["paddle", "models/paddle", "models/PaddleOCR"] {
            let c = d.join(sub);
            if ok(&c) {
                return Some(c);
            }
        }
        dir = d.parent().map(Path::to_path_buf);
    }
    None
}

impl Paddle {
    pub fn load(dir: &Path) -> Result<Self> {
        let env = ort::init().with_name("xms-ocr").build().map_err(|e| anyhow!("{e}"))?;
        let session = |f: &str| -> Result<Session> {
            Session::builder(&env)
                .map_err(|e| anyhow!("{e}"))?
                .with_intra_threads(2)
                .map_err(|e| anyhow!("{e}"))?
                .commit_from_file(dir.join(f))
                .map_err(|e| anyhow!("{f}: {e}"))
        };
        let det = session("det.onnx")?;
        let rec = session("rec.onnx")?;
        // The character list ships inside RapidOCR's recogniser; fall back to keys.txt.
        let mut chars: Vec<String> = vec!["".into()]; // blank
        let embedded = rec
            .metadata()
            .ok()
            .and_then(|m| m.custom("character"))
            .filter(|s| !s.is_empty());
        let list = match embedded {
            Some(s) => s,
            None => std::fs::read_to_string(dir.join("keys.txt")).context("no character list (keys.txt)")?,
        };
        chars.extend(list.split('\n').map(|s| s.trim_end_matches('\r').to_string()));
        if chars.last().map(|s| !s.is_empty()).unwrap_or(false) || chars.len() < 3 {
            chars.push(" ".into());
        }
        Ok(Self { det: Mutex::new(det), rec: Mutex::new(rec), chars, _env: env })
    }

    /// Read all text in an encoded image (png/jpeg/…): lines top to bottom, left to right.
    pub fn read(&self, encoded: &[u8]) -> Result<String> {
        let img = image::load_from_memory(encoded)?.to_rgb8();
        self.read_rgb(&img)
    }

    pub fn read_rgb(&self, img: &RgbImage) -> Result<String> {
        let boxes = self.detect(img)?;
        let mut items: Vec<(TextBox, String)> = Vec::new();
        for b in boxes {
            let (x0, y0) = (b.x0.max(0.0) as u32, b.y0.max(0.0) as u32);
            let x1 = (b.x1.ceil() as u32).min(img.width());
            let y1 = (b.y1.ceil() as u32).min(img.height());
            if x1 <= x0 + 2 || y1 <= y0 + 2 {
                continue;
            }
            let crop = image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image();
            let text = self.recognise(&crop)?;
            if !text.trim().is_empty() {
                items.push((b, text));
            }
        }
        Ok(join_lines(items))
    }

    fn detect(&self, img: &RgbImage) -> Result<Vec<TextBox>> {
        let (w, h) = img.dimensions();
        let scale = (DET_MAX_SIDE as f32 / w.max(h) as f32).min(1.0);
        let nw = (((w as f32 * scale) / 32.0).round().max(1.0) as u32) * 32;
        let nh = (((h as f32 * scale) / 32.0).round().max(1.0) as u32) * 32;
        let resized = image::imageops::resize(img, nw, nh, FilterType::Triangle);
        let (mean, std) = ([0.485f32, 0.456, 0.406], [0.229f32, 0.224, 0.225]);
        let plane = (nw * nh) as usize;
        let mut data = vec![0f32; 3 * plane];
        for (i, p) in resized.pixels().enumerate() {
            for c in 0..3 {
                data[c * plane + i] = (p[c] as f32 / 255.0 - mean[c]) / std[c];
            }
        }
        let input = Tensor::from_array(([1usize, 3, nh as usize, nw as usize], data)).map_err(|e| anyhow!("{e}"))?;
        let prob: Vec<f32> = {
            let mut s = self.det.lock().map_err(|_| anyhow!("det lock"))?;
            let out = s.run(ort::inputs!["x" => input]).map_err(|e| anyhow!("det: {e}"))?;
            let (_, v) = out[0].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
            v.to_vec()
        };
        if std::env::var_os("XMS_OCR_DEBUG").is_some() {
            let mx = prob.iter().cloned().fold(0f32, f32::max);
            eprintln!("det: img {w}x{h} -> {nw}x{nh}, prob len {} max {mx}", prob.len());
        }
        let (sx, sy) = (w as f32 / nw as f32, h as f32 / nh as f32);
        Ok(boxes_from_map(&prob, nw as usize, nh as usize)
            .into_iter()
            .map(|b| TextBox { x0: b.x0 * sx, y0: b.y0 * sy, x1: b.x1 * sx, y1: b.y1 * sy })
            .collect())
    }

    fn recognise(&self, crop: &RgbImage) -> Result<String> {
        let (w, h) = crop.dimensions();
        let rw = ((REC_HEIGHT as f32 * w as f32 / h as f32).ceil() as u32).clamp(8, REC_MAX_WIDTH);
        let resized = image::imageops::resize(crop, rw, REC_HEIGHT, FilterType::Triangle);
        let plane = (rw * REC_HEIGHT) as usize;
        let mut data = vec![0f32; 3 * plane];
        for (i, p) in resized.pixels().enumerate() {
            for c in 0..3 {
                data[c * plane + i] = (p[c] as f32 / 255.0 - 0.5) / 0.5;
            }
        }
        let input = Tensor::from_array(([1usize, 3, REC_HEIGHT as usize, rw as usize], data)).map_err(|e| anyhow!("{e}"))?;
        let mut s = self.rec.lock().map_err(|_| anyhow!("rec lock"))?;
        let out = s.run(ort::inputs!["x" => input]).map_err(|e| anyhow!("rec: {e}"))?;
        let (shape, v) = out[0].try_extract_tensor::<f32>().map_err(|e| anyhow!("{e}"))?;
        let classes = *shape.last().ok_or_else(|| anyhow!("rec output shape"))? as usize;
        if classes == 0 {
            return Ok(String::new());
        }
        let mut text = String::new();
        let mut last = 0usize;
        for step in v.chunks(classes) {
            let (mut best, mut bv) = (0usize, f32::MIN);
            for (i, &x) in step.iter().enumerate() {
                if x > bv {
                    bv = x;
                    best = i;
                }
            }
            if best != 0 && best != last {
                if let Some(c) = self.chars.get(best) {
                    text.push_str(c);
                }
            }
            last = best;
        }
        Ok(text)
    }
}

/// Connected regions of the probability map → boxes grown by the DB "unclip" distance.
fn boxes_from_map(prob: &[f32], w: usize, h: usize) -> Vec<TextBox> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if seen[start] || prob[start] <= DET_THRESH {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
        let (mut sum, mut n) = (0f32, 0usize);
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
            sum += prob[i];
            n += 1;
            let mut push = |nx: usize, ny: usize| {
                let j = ny * w + nx;
                if !seen[j] && prob[j] > DET_THRESH {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(x - 1, y);
            }
            if x + 1 < w {
                push(x + 1, y);
            }
            if y > 0 {
                push(x, y - 1);
            }
            if y + 1 < h {
                push(x, y + 1);
            }
        }
        let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
        if bw.min(bh) < 3.0 || sum / (n as f32) < BOX_SCORE {
            continue;
        }
        let d = bw * bh * UNCLIP / (2.0 * (bw + bh));
        out.push(TextBox {
            x0: (x0 as f32 - d).max(0.0),
            y0: (y0 as f32 - d).max(0.0),
            x1: (x1 as f32 + 1.0 + d).min(w as f32),
            y1: (y1 as f32 + 1.0 + d).min(h as f32),
        });
    }
    out
}

/// Boxes on one line (their vertical middles within the line's height) are joined left to right.
fn join_lines(mut items: Vec<(TextBox, String)>) -> String {
    items.sort_by(|a, b| a.0.y0.partial_cmp(&b.0.y0).unwrap_or(std::cmp::Ordering::Equal));
    let mut lines: Vec<Vec<(TextBox, String)>> = Vec::new();
    for it in items {
        let mid = (it.0.y0 + it.0.y1) / 2.0;
        match lines.iter_mut().find(|l| {
            let (y0, y1) = (l[0].0.y0, l[0].0.y1);
            mid > y0 && mid < y1
        }) {
            Some(l) => l.push(it),
            None => lines.push(vec![it]),
        }
    }
    let mut out = String::new();
    for mut l in lines {
        l.sort_by(|a, b| a.0.x0.partial_cmp(&b.0.x0).unwrap_or(std::cmp::Ordering::Equal));
        let line: Vec<String> = l.into_iter().map(|(_, t)| t).collect();
        out.push_str(&line.join(" "));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    /// `XMS_OCR_SAMPLE=<png/jpg> cargo test --release --features paddle-ocr paddle_reads -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn paddle_reads_a_sample() {
        let Ok(p) = std::env::var("XMS_OCR_SAMPLE") else { return };
        let e = super::engine().expect("models");
        let t0 = std::time::Instant::now();
        let text = e.read(&std::fs::read(p).unwrap()).unwrap();
        println!("{} ms\n{text}", t0.elapsed().as_millis());
        assert!(!text.trim().is_empty());
    }
}
