//! Forensic ("invisible") watermarks: a delivery ID hidden in the look of a page, so that a leaked screenshot of a
//! copy can be traced back to the person it was delivered to.
//!
//! The ID travels in the pixels, because a screenshot only holds what was drawn. Each copy gets a faint, repeating
//! texture (a *tile* of [`TILE`] × [`TILE`] samples) that darkens the page by a few levels out of 255. The tile is the
//! sum of keyed random patterns, one per payload bit (plus one known sync pattern), each signed by its bit. Reading
//! goes the other way: fold the picture into one tile (the page's own content averages out, the texture adds up), find
//! where the sync pattern sits, and correlate with each bit's pattern.
//!
//! What this survives: viewing at another zoom (the size of the tile is searched), JPEG, a cut-out, small brightness
//! changes. What it does not: photos of a screen, heavy crops, copies compared against each other. The payload is a
//! 32-bit delivery ID and a CRC; a few weak bits are repaired by trying them flipped against the CRC.

use std::f32::consts::PI;

use sha2::{Digest, Sha256};

/// Version of the watermark scheme (tile size, frequencies, payload layout). Recorded with every delivery, so a
/// later scheme can be added and old copies still read with the one they were made with: bump it with any change
/// to what `tile_levels` makes or `detect` expects, and keep the old code reachable under its number.
pub const ALGO_VERSION: u32 = 1;

/// Side of the repeating tile, in samples.
const TILE: usize = 128;
/// Delivery ID bits and CRC bits.
const ID_BITS: usize = 32;
const CRC_BITS: usize = 16;
/// Bits carried by one copy.
pub const PAYLOAD_BITS: usize = ID_BITS + CRC_BITS;
/// The patterns are made of frequencies from `FREQ_LO` to `FREQ_HI` cycles per tile: faint grain, not stripes (which
/// the eye sees) or pixel noise (which compression and scaling remove).
const FREQ_LO: f32 = 2.5;
const FREQ_HI: f32 = 18.0;
/// The frequencies are shared out in groups: one per payload bit, some for the sync pattern, and decoys that carry
/// nothing, measured to learn how big a chance correlation is.
const SYNC_GROUPS: usize = 4;
const DECOYS: usize = 8;
const GROUPS: usize = PAYLOAD_BITS + SYNC_GROUPS + DECOYS;
/// The sync pattern is this many times as strong as one bit's pattern.
const SYNC_GAIN: f32 = 1.5;
/// Zoom range searched: size of the tile on screen over its size in the overlay.
const SCALE_MIN: f32 = 0.3;
const SCALE_MAX: f32 = 3.3;

// ---------------------------------------------------------------------------------------------------------------
// numbers

#[derive(Clone, Copy, Default)]
struct C {
    re: f32,
    im: f32,
}

impl C {
    fn mul(self, o: C) -> C {
        C { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }
    fn conj(self) -> C {
        C { re: self.re, im: -self.im }
    }
}

/// In-place radix-2 FFT (unnormalised; the inverse divides by the length).
fn fft(buf: &mut [C], inverse: bool) {
    let n = buf.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            buf.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = 2.0 * PI / len as f32 * if inverse { 1.0 } else { -1.0 };
        let w = C { re: ang.cos(), im: ang.sin() };
        for start in (0..n).step_by(len) {
            let mut cur = C { re: 1.0, im: 0.0 };
            for k in 0..len / 2 {
                let (a, b) = (buf[start + k], buf[start + k + len / 2].mul(cur));
                buf[start + k] = C { re: a.re + b.re, im: a.im + b.im };
                buf[start + k + len / 2] = C { re: a.re - b.re, im: a.im - b.im };
                cur = cur.mul(w);
            }
        }
        len <<= 1;
    }
    if inverse {
        let s = 1.0 / n as f32;
        buf.iter_mut().for_each(|c| {
            c.re *= s;
            c.im *= s;
        });
    }
}

/// 2-D FFT of a `TILE` × `TILE` array.
fn fft2(a: &mut [C], inverse: bool) {
    for row in a.chunks_mut(TILE) {
        fft(row, inverse);
    }
    let mut col = vec![C::default(); TILE];
    for x in 0..TILE {
        for y in 0..TILE {
            col[y] = a[y * TILE + x];
        }
        fft(&mut col, inverse);
        for y in 0..TILE {
            a[y * TILE + x] = col[y];
        }
    }
}

fn spectrum_of(a: &[f32]) -> Vec<C> {
    let mut f: Vec<C> = a.iter().map(|&v| C { re: v, im: 0.0 }).collect();
    fft2(&mut f, false);
    f
}

/// A small keyed random generator (SplitMix64) seeded from the key, a tag and an index.
struct Rng(u64);

impl Rng {
    fn new(key: &[u8], tag: &str, k: u32) -> Self {
        let mut h = Sha256::new();
        h.update(key);
        h.update(tag.as_bytes());
        h.update(k.to_le_bytes());
        let d = h.finalize();
        Rng(u64::from_le_bytes(d[..8].try_into().unwrap()))
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Sets a pattern's mean to 0 and its variance to 1.
fn normalised(mut p: Vec<f32>) -> Vec<f32> {
    let mean = p.iter().sum::<f32>() / p.len() as f32;
    p.iter_mut().for_each(|v| *v -= mean);
    let sd = (p.iter().map(|v| v * v).sum::<f32>() / p.len() as f32).sqrt().max(1e-9);
    p.iter_mut().for_each(|v| *v /= sd);
    p
}

/// The keyed patterns: one for each of the `GROUPS`, band-limited grain made of a share of the frequencies of the
/// band, chosen and given their phases by the key. Groups share no frequency, so their patterns are exactly
/// orthogonal: a bit's pattern is not disturbed by the others', whatever the page's content.
fn group_patterns(key: &[u8]) -> Vec<Vec<f32>> {
    let signed = |u: usize| if u < TILE / 2 { u as i32 } else { u as i32 - TILE as i32 };
    // one of every pair of mirrored frequencies: the other is its conjugate, so the result is real
    let mut freqs: Vec<(usize, usize)> = Vec::new();
    for v in 0..TILE {
        for u in 0..TILE {
            let (fu, fv) = (signed(u), signed(v));
            if !(fv > 0 || (fv == 0 && fu > 0)) {
                continue;
            }
            if (FREQ_LO..=FREQ_HI).contains(&((fu * fu + fv * fv) as f32).sqrt()) {
                freqs.push((u, v));
            }
        }
    }
    let mut rng = Rng::new(key, "freqs", 0);
    for i in (1..freqs.len()).rev() {
        freqs.swap(i, (rng.next() % (i as u64 + 1)) as usize);
    }
    let mut spectra = vec![vec![C::default(); TILE * TILE]; GROUPS];
    for (n, &(u, v)) in freqs.iter().enumerate() {
        let ph = 2.0 * PI * rng.unit();
        let c = C { re: ph.cos(), im: ph.sin() };
        let f = &mut spectra[n % GROUPS];
        f[v * TILE + u] = c;
        f[((TILE - v) % TILE) * TILE + (TILE - u) % TILE] = c.conj();
    }
    spectra
        .into_iter()
        .map(|mut f| {
            fft2(&mut f, true);
            normalised(f.iter().map(|c| c.re).collect())
        })
        .collect()
}

/// The keyed patterns: one per payload bit, the sync pattern, and decoys.
struct Bank {
    bits: Vec<Vec<f32>>,
    sync: Vec<f32>,
    sync_f: Vec<C>,
    decoys: Vec<Vec<f32>>,
}

impl Bank {
    fn new(key: &[u8]) -> Self {
        let mut g = group_patterns(key);
        let decoys = g.split_off(PAYLOAD_BITS + SYNC_GROUPS);
        let sync = normalised(
            g.split_off(PAYLOAD_BITS).iter().fold(vec![0f32; TILE * TILE], |mut acc, p| {
                acc.iter_mut().zip(p).for_each(|(a, b)| *a += b);
                acc
            }),
        );
        Bank { bits: g, sync_f: spectrum_of(&sync), sync, decoys }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// payload

fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

/// The bits a delivery ID is carried as: the ID, then its CRC, each most significant bit first.
fn payload(id: u32) -> [bool; PAYLOAD_BITS] {
    let crc = crc16(&id.to_be_bytes());
    let mut out = [false; PAYLOAD_BITS];
    for i in 0..ID_BITS {
        out[i] = (id >> (ID_BITS - 1 - i)) & 1 == 1;
    }
    for i in 0..CRC_BITS {
        out[ID_BITS + i] = (crc >> (CRC_BITS - 1 - i)) & 1 == 1;
    }
    out
}

/// The delivery ID in `bits`, when its CRC fits.
fn id_of(bits: &[bool]) -> Option<u32> {
    let id = bits[..ID_BITS].iter().fold(0u32, |a, &b| (a << 1) | b as u32);
    let crc = bits[ID_BITS..PAYLOAD_BITS].iter().fold(0u16, |a, &b| (a << 1) | b as u16);
    (crc16(&id.to_be_bytes()) == crc).then_some(id)
}

// ---------------------------------------------------------------------------------------------------------------
// writing

/// How much the overlay darkens the page on average, in levels, as a multiple of the texture's strength: the texture
/// only darkens (a white page cannot get lighter), so it sits on a little base darkening.
const BASE_DARKENING: f32 = 1.6;

/// The tile of the overlay of delivery `id`: for each sample, how much to darken the page, in levels out of 255 (0 to
/// about 255). `strength` is the standard deviation of the texture in levels; 2 to 3 is hard to see, 1 is hard to read.
pub fn tile_levels(id: u32, key: &[u8], strength: f32) -> Vec<u8> {
    let bank = Bank::new(key);
    let bits = payload(id);
    let amp = strength / ((PAYLOAD_BITS as f32) + SYNC_GAIN * SYNC_GAIN).sqrt();
    let mut t = vec![0f32; TILE * TILE];
    for (k, p) in bank.bits.iter().enumerate() {
        let s = if bits[k] { 1.0 } else { -1.0 };
        t.iter_mut().zip(p).for_each(|(o, v)| *o += s * amp * v);
    }
    t.iter_mut().zip(&bank.sync).for_each(|(o, v)| *o += SYNC_GAIN * amp * v);
    t.iter().map(|v| (BASE_DARKENING * strength + v).clamp(0.0, 255.0).round() as u8).collect()
}

/// Darkens the grey picture `plane` (`w` × `h`, 0 to 255) with the overlay of `id`, as a page seen through it.
pub fn apply(plane: &mut [f32], w: usize, h: usize, id: u32, key: &[u8], strength: f32) {
    let tile = tile_levels(id, key, strength);
    for y in 0..h {
        for x in 0..w {
            let d = tile[(y % TILE) * TILE + x % TILE] as f32 / 255.0;
            plane[y * w + x] *= 1.0 - d;
        }
    }
}

/// The level of a page's background: its most common grey (0 to 255), from a picture of the page.
pub fn page_background(luma: &[f32]) -> f32 {
    let mut hist = [0u32; 256];
    luma.iter().for_each(|v| hist[v.round().clamp(0.0, 255.0) as usize] += 1);
    // the most common level, counting the few levels around it (a photo or gradient has no single level)
    (0..256usize)
        .max_by_key(|&l| (l.saturating_sub(3)..=(l + 3).min(255)).map(|i| hist[i]).sum::<u32>())
        .unwrap_or(255) as f32
}

/// How the overlay is laid on a page with background level `bg`: on a light page it darkens (black, alpha = the
/// darkening); on a dark one that cannot get much darker it brightens instead (white). `gain` makes up for a
/// background that is not white or black: the same change in levels needs more alpha there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Polarity {
    pub brighten: bool,
    pub gain: f32,
}

impl Polarity {
    pub fn for_background(bg: f32) -> Self {
        let brighten = bg < 128.0;
        let room = if brighten { 255.0 - bg } else { bg };
        Polarity { brighten, gain: (255.0 / room.max(1.0)).clamp(1.0, 3.0) }
    }
    pub const LIGHT: Polarity = Polarity { brighten: false, gain: 1.0 };
}

/// A PNG (grey with alpha: black, the darkening as alpha) of `w` × `h` samples to lay over a page.
#[cfg(feature = "pdf-preview")]
pub fn overlay_png(w: usize, h: usize, id: u32, key: &[u8], strength: f32) -> anyhow::Result<Vec<u8>> {
    overlay_png_for(w, h, id, key, strength, Polarity::LIGHT)
}

/// [`overlay_png`] for a page of any background: white and brightening on a dark one.
#[cfg(feature = "pdf-preview")]
pub fn overlay_png_for(w: usize, h: usize, id: u32, key: &[u8], strength: f32, pol: Polarity) -> anyhow::Result<Vec<u8>> {
    let tile: Vec<u8> = tile_levels(id, key, strength).iter().map(|v| (*v as f32 * pol.gain).round().clamp(0.0, 255.0) as u8).collect();
    let colour = if pol.brighten { 255 } else { 0 };
    let mut data = Vec::with_capacity(w * h * 2);
    for y in 0..h {
        for x in 0..w {
            data.push(colour);
            data.push(tile[(y % TILE) * TILE + x % TILE]);
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::GrayscaleAlpha);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Best);
        let mut wr = enc.write_header()?;
        wr.write_image_data(&data)?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// reading

/// What was found in a picture.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Detection {
    pub id: u32,
    /// size of the tile on screen over its size in the overlay (1.0: the picture is at the overlay's own size)
    pub scale: f32,
    /// how sharply the sync pattern stood out (standard deviations); noise stays below about 5
    pub sync: f32,
    /// the weakest payload bit, in standard deviations of chance correlation: 4 and more is solid
    pub confidence: f32,
    /// bits that were wrong and were put right by the CRC
    pub repaired: usize,
}

/// Half the width of the band of levels around the page's background that still counts as background.
const BACKGROUND_BAND: f32 = 14.0;

/// Sums of a picture over boxes, for averaging many pixels into one sample quickly. Only background counts: pixels
/// whose whole 3 × 3 surrounding is close to the level of the page's background (its most common level). The ink of
/// the text is far stronger than the texture and would drown it; the white between the lines carries it.
struct Integral {
    w: usize,
    h: usize,
    /// sum of the background pixels' levels, and how many there are
    s: Vec<f64>,
    n: Vec<u32>,
}

impl Integral {
    fn new(luma: &[f32], w: usize, h: usize) -> Self {
        // The background is the level whose surroundings (± the band) hold the most pixels with a little texture: not
        // the flat greys of a window's frame, which carry none.
        let mut hist = [0u32; 256];
        for y in 1..h.saturating_sub(1) {
            for x in 1..w.saturating_sub(1) {
                let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                for yy in y - 1..=y + 1 {
                    for xx in x - 1..=x + 1 {
                        lo = lo.min(luma[yy * w + xx]);
                        hi = hi.max(luma[yy * w + xx]);
                    }
                }
                if (1.0..=10.0).contains(&(hi - lo)) {
                    hist[luma[y * w + x].round().clamp(0.0, 255.0) as usize] += 1;
                }
            }
        }
        let band = BACKGROUND_BAND as usize;
        let around = |l: usize| (l.saturating_sub(band)..=(l + band).min(255)).map(|i| hist[i]).sum::<u32>();
        let mut bg = (0..256).max_by_key(|&l| around(l)).unwrap_or(255) as f32;
        if around(bg as usize) == 0 {
            let mut all = [0u32; 256];
            luma[..w * h].iter().for_each(|v| all[v.round().clamp(0.0, 255.0) as usize] += 1);
            bg = all.iter().enumerate().max_by_key(|(_, c)| **c).map(|(i, _)| i as f32).unwrap_or(255.0);
        }
        let near: Vec<bool> = luma[..w * h].iter().map(|v| (v - bg).abs() <= BACKGROUND_BAND).collect();
        let mut s = vec![0f64; (w + 1) * (h + 1)];
        let mut n = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let (mut row, mut cnt) = (0f64, 0u32);
            for x in 0..w {
                let flat = (y.saturating_sub(1)..=(y + 1).min(h - 1)).all(|yy| (x.saturating_sub(1)..=(x + 1).min(w - 1)).all(|xx| near[yy * w + xx]));
                if flat {
                    row += luma[y * w + x] as f64;
                    cnt += 1;
                }
                s[(y + 1) * (w + 1) + x + 1] = s[y * (w + 1) + x + 1] + row;
                n[(y + 1) * (w + 1) + x + 1] = n[y * (w + 1) + x + 1] + cnt;
            }
        }
        Integral { w, h, s, n }
    }

    /// Mean of the background pixels in a square of side `2 * half` around (`cx`, `cy`) and how many they are, when
    /// the square lies inside the picture and holds any.
    fn mean(&self, cx: f32, cy: f32, half: f32) -> Option<(f32, f32)> {
        let x0 = (cx - half).round() as i64;
        let y0 = (cy - half).round() as i64;
        let x1 = ((cx + half).round() as i64).max(x0 + 1);
        let y1 = ((cy + half).round() as i64).max(y0 + 1);
        if x0 < 0 || y0 < 0 || x1 > self.w as i64 || y1 > self.h as i64 {
            return None;
        }
        let at = |v: &Vec<f64>, x: i64, y: i64| v[y as usize * (self.w + 1) + x as usize];
        let atn = |x: i64, y: i64| self.n[y as usize * (self.w + 1) + x as usize] as f64;
        let sum = at(&self.s, x1, y1) - at(&self.s, x0, y1) - at(&self.s, x1, y0) + at(&self.s, x0, y0);
        let cnt = atn(x1, y1) - atn(x0, y1) - atn(x1, y0) + atn(x0, y0);
        (cnt > 0.0).then(|| ((sum / cnt) as f32, cnt as f32))
    }
}

/// The picture folded into one tile at zoom `s`: the mean of the background samples that fall on each place of the
/// tile (weighted by how many pixels each stands for), over `rx` × `ry` repeats starting at (`ox`, `oy`). As a
/// darkening (the overlay darkens), with its own mean removed; places never reached stay 0.
fn fold(ig: &Integral, s: f32, ox: f32, oy: f32, rx: usize, ry: usize) -> Vec<f32> {
    let half = s.max(1.0) / 2.0;
    let mut sum = vec![0f32; TILE * TILE];
    let mut wsum = vec![0f32; TILE * TILE];
    for b in 0..ry {
        for a in 0..rx {
            for j in 0..TILE {
                let sy = oy + ((b * TILE + j) as f32 + 0.5) * s;
                for i in 0..TILE {
                    let sx = ox + ((a * TILE + i) as f32 + 0.5) * s;
                    if let Some((v, n)) = ig.mean(sx, sy, half) {
                        sum[j * TILE + i] += v * n;
                        wsum[j * TILE + i] += n;
                    }
                }
            }
        }
    }
    let mut out: Vec<f32> = sum.iter().zip(&wsum).map(|(s, c)| if *c > 0.0 { s / c } else { 0.0 }).collect();
    let (mut total, mut n) = (0f32, 0f32);
    for (v, c) in out.iter().zip(&wsum) {
        if *c > 0.0 {
            total += v;
            n += 1.0;
        }
    }
    let mean = if n > 0.0 { total / n } else { 0.0 };
    for (v, c) in out.iter_mut().zip(&wsum) {
        *v = if *c > 0.0 { mean - *v } else { 0.0 };
    }
    out
}

/// Where the sync pattern lies in the folded tile, and how clearly: (shift x, shift y, z score).
fn find_sync(folded: &[f32], bank: &Bank) -> (usize, usize, f32) {
    let mut f = spectrum_of(folded);
    f.iter_mut().zip(&bank.sync_f).for_each(|(a, b)| *a = a.mul(b.conj()));
    fft2(&mut f, true);
    let c: Vec<f32> = f.iter().map(|v| v.re).collect();
    let n = c.len() as f32;
    let mean = c.iter().sum::<f32>() / n;
    let sd = (c.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n).sqrt().max(1e-9);
    let (best, peak) = c.iter().enumerate().fold((0, f32::MIN), |m, (i, &v)| if v > m.1 { (i, v) } else { m });
    (best % TILE, best / TILE, (peak - mean) / sd)
}

/// Correlation of the folded tile (shifted by `dx`, `dy`) with a pattern.
fn correlate(folded: &[f32], dx: usize, dy: usize, p: &[f32]) -> f32 {
    let mut s = 0f32;
    for y in 0..TILE {
        let fy = ((y + dy) % TILE) * TILE;
        for x in 0..TILE {
            s += folded[fy + (x + dx) % TILE] * p[y * TILE + x];
        }
    }
    s / (TILE * TILE) as f32
}

/// The delivery ID in a folded tile, with its confidence, when there is one.
fn decode(folded: &[f32], dx: usize, dy: usize, sync: f32, scale: f32, bank: &Bank) -> Option<Detection> {
    let decoy: Vec<f32> = bank.decoys.iter().map(|p| correlate(folded, dx, dy, p)).collect();
    let sd = (decoy.iter().map(|v| v * v).sum::<f32>() / decoy.len() as f32).sqrt().max(1e-6);
    let c: Vec<f32> = bank.bits.iter().map(|p| correlate(folded, dx, dy, p)).collect();
    let z: Vec<f32> = c.iter().map(|v| v.abs() / sd).collect();
    let mut bits: Vec<bool> = c.iter().map(|v| *v > 0.0).collect();
    let confidence = z.iter().cloned().fold(f32::MAX, f32::min);
    let ok = |id: u32, repaired: usize| Some(Detection { id, scale, sync, confidence, repaired });
    if let Some(id) = id_of(&bits) {
        return ok(id, 0);
    }
    // the weakest bits are the likeliest to be wrong: try them flipped, one, two and three at a time
    let mut order: Vec<usize> = (0..PAYLOAD_BITS).collect();
    order.sort_by(|a, b| z[*a].total_cmp(&z[*b]));
    let weak = &order[..12];
    for n in 1..=3usize {
        let mut idx: Vec<usize> = (0..n).collect();
        loop {
            idx.iter().for_each(|&i| bits[weak[i]] = !bits[weak[i]]);
            let found = id_of(&bits);
            idx.iter().for_each(|&i| bits[weak[i]] = !bits[weak[i]]);
            if let Some(id) = found {
                return ok(id, n);
            }
            // next combination of n out of weak.len()
            let mut k = n;
            while k > 0 && idx[k - 1] == weak.len() - n + k - 1 {
                k -= 1;
            }
            if k == 0 {
                break;
            }
            idx[k - 1] += 1;
            for j in k..n {
                idx[j] = idx[j - 1] + 1;
            }
        }
    }
    None
}

/// How many whole tiles of size `s` fit in `len` samples.
fn reps(len: usize, s: f32) -> usize {
    (len as f32 / (TILE as f32 * s)).floor() as usize
}

/// Looks for a delivery ID in the grey picture `luma` (`w` × `h`, 0 to 255) made with `key`. The picture can be at any
/// zoom (the size of the tile is searched for), moved or cut.
pub fn detect(luma: &[f32], w: usize, h: usize, key: &[u8]) -> Option<Detection> {
    if let Some(d) = detect_one(luma, w, h, key) {
        return Some(d);
    }
    // a dark page carries the texture as brightening: read the picture upside down in level
    if luma.len() >= w * h && page_background(&luma[..w * h]) < 128.0 {
        let inverted: Vec<f32> = luma[..w * h].iter().map(|v| 255.0 - v).collect();
        return detect_one(&inverted, w, h, key);
    }
    None
}

fn detect_one(luma: &[f32], w: usize, h: usize, key: &[u8]) -> Option<Detection> {
    if w < TILE / 2 || h < TILE / 2 || luma.len() < w * h {
        return None;
    }
    let bank = Bank::new(key);
    let ig = Integral::new(luma, w, h);

    // a sample of the picture a few tiles wide, centred
    let probe = |s: f32| -> Option<f32> {
        let r = reps(w, s).min(reps(h, s)).min(5);
        if r < 2 {
            return None;
        }
        let span = r as f32 * TILE as f32 * s;
        let f = fold(&ig, s, (w as f32 - span) / 2.0, (h as f32 - span) / 2.0, r, r);
        Some(find_sync(&f, &bank).2)
    };

    // coarse search over the zoom range, then the best few are refined and read
    let mut scored: Vec<(f32, f32)> = Vec::new();
    let mut s = SCALE_MIN;
    while s <= SCALE_MAX {
        if let Some(z) = probe(s) {
            scored.push((z, s));
        }
        s *= 1.02;
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut tried: Vec<f32> = Vec::new();
    for &(z0, s0) in scored.iter().take(8) {
        if z0 < 3.0 || tried.iter().any(|t| (t / s0 - 1.0).abs() < 0.03) {
            continue;
        }
        tried.push(s0);
        // finer steps around it, on the same sample
        let mut best = (z0, s0);
        let mut s = s0 * 0.975;
        while s <= s0 * 1.025 {
            if let Some(z) = probe(s) {
                if z > best.0 {
                    best = (z, s);
                }
            }
            s *= 1.004;
        }
        // finest steps on the whole picture
        let whole = |s: f32| -> Option<(Vec<f32>, usize, usize, f32)> {
            let (rx, ry) = (reps(w, s), reps(h, s));
            if rx < 2 || ry < 2 {
                return None;
            }
            let f = fold(&ig, s, (w as f32 - rx as f32 * TILE as f32 * s) / 2.0, (h as f32 - ry as f32 * TILE as f32 * s) / 2.0, rx, ry);
            let (dx, dy, z) = find_sync(&f, &bank);
            Some((f, dx, dy, z))
        };
        let mut top: Option<(Vec<f32>, usize, usize, f32, f32)> = None;
        let mut s = best.1 * 0.996;
        while s <= best.1 * 1.004 {
            if let Some((f, dx, dy, z)) = whole(s) {
                if top.as_ref().map_or(true, |t| z > t.3) {
                    top = Some((f, dx, dy, z, s));
                }
            }
            s *= 1.0006;
        }
        if let Some((f, dx, dy, z, s)) = top {
            // the CRC is the proof; a repaired read, which the CRC vouches for less, also needs a clear sync
            if z >= 3.5 {
                if let Some(d) = decode(&f, dx, dy, z, s, &bank) {
                    if d.repaired == 0 || z >= 5.0 {
                        return Some(d);
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8] = b"test key";

    /// A page-like picture: white, with lines of dark "text".
    fn page(w: usize, h: usize, seed: u64) -> Vec<f32> {
        let mut rng = Rng(seed);
        let mut p = vec![255f32; w * h];
        let mut y = 40;
        while y + 12 < h {
            let mut x = 50;
            while x + 8 < w - 50 {
                let word = 15 + (rng.next() % 40) as usize;
                if rng.next() % 5 != 0 {
                    for yy in y..y + 9 {
                        for xx in x..(x + word).min(w - 50) {
                            if rng.next() % 3 != 0 {
                                p[yy * w + xx] = 30.0;
                            }
                        }
                    }
                }
                x += word + 8;
            }
            y += 17;
        }
        p
    }

    /// `p` shown at zoom `z`: boxes averaged when shrinking, bilinear when enlarging.
    fn zoom(p: &[f32], w: usize, h: usize, z: f32) -> (Vec<f32>, usize, usize) {
        let (nw, nh) = ((w as f32 * z) as usize, (h as f32 * z) as usize);
        let mut sat = vec![0f64; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0f64;
            for x in 0..w {
                row += p[y * w + x] as f64;
                sat[(y + 1) * (w + 1) + x + 1] = sat[y * (w + 1) + x + 1] + row;
            }
        }
        let at = |x: usize, y: usize| sat[y * (w + 1) + x];
        let px = |x: usize, y: usize| p[y.min(h - 1) * w + x.min(w - 1)];
        let mut out = vec![0f32; nw * nh];
        for y in 0..nh {
            for x in 0..nw {
                let (sx, sy) = ((x as f32 + 0.5) / z - 0.5, (y as f32 + 0.5) / z - 0.5);
                out[y * nw + x] = if z < 1.0 {
                    let (x0, x1) = ((x as f32 / z) as usize, (((x + 1) as f32 / z).ceil() as usize).min(w));
                    let (y0, y1) = ((y as f32 / z) as usize, (((y + 1) as f32 / z).ceil() as usize).min(h));
                    ((at(x1, y1) - at(x0, y1) - at(x1, y0) + at(x0, y0)) / ((x1 - x0).max(1) * (y1 - y0).max(1)) as f64) as f32
                } else {
                    let (fx, fy) = (sx.max(0.0), sy.max(0.0));
                    let (ix, iy) = (fx as usize, fy as usize);
                    let (ax, ay) = (fx - ix as f32, fy - iy as f32);
                    px(ix, iy) * (1.0 - ax) * (1.0 - ay) + px(ix + 1, iy) * ax * (1.0 - ay) + px(ix, iy + 1) * (1.0 - ax) * ay + px(ix + 1, iy + 1) * ax * ay
                };
            }
        }
        (out, nw, nh)
    }

    #[test]
    fn the_payload_round_trips_and_a_wrong_crc_is_refused() {
        let id = 0xDEAD_BEEF;
        let bits = payload(id);
        assert_eq!(id_of(&bits), Some(id));
        let mut bad = bits;
        bad[3] = !bad[3];
        assert_eq!(id_of(&bad), None);
    }

    #[test]
    fn the_fft_inverts() {
        let mut a: Vec<C> = (0..TILE * TILE).map(|i| C { re: ((i * 7919) % 255) as f32, im: 0.0 }).collect();
        let orig: Vec<f32> = a.iter().map(|c| c.re).collect();
        fft2(&mut a, false);
        fft2(&mut a, true);
        assert!(a.iter().zip(&orig).all(|(c, o)| (c.re - o).abs() < 0.05 && c.im.abs() < 0.05));
    }

    #[test]
    fn patterns_are_keyed_zero_mean_and_exactly_orthogonal() {
        let a = group_patterns(KEY);
        let other = group_patterns(b"another key");
        let dot = |x: &[f32], y: &[f32]| x.iter().zip(y).map(|(p, q)| p * q).sum::<f32>() / x.len() as f32;
        assert_eq!(a.len(), GROUPS);
        assert!((dot(&a[0], &a[0]) - 1.0).abs() < 1e-3);
        assert!(dot(&a[0], &a[1]).abs() < 1e-3 && dot(&a[5], &a[40]).abs() < 1e-3);
        assert!(dot(&a[0], &other[0]).abs() < 0.2);
        assert!(a[0].iter().sum::<f32>().abs() < 0.1);
    }

    #[test]
    fn an_id_is_read_back_from_a_page_at_its_own_size_and_not_without_the_key() {
        let (w, h) = (900, 1100);
        let mut p = page(w, h, 1);
        apply(&mut p, w, h, 123_456_789, KEY, 2.5);
        let d = detect(&p, w, h, KEY).expect("detected");
        assert_eq!(d.id, 123_456_789);
        assert!((d.scale - 1.0).abs() < 0.02, "{d:?}");
        assert!(detect(&p, w, h, b"wrong key").is_none());
        // a page without a watermark has no ID
        assert!(detect(&page(w, h, 2), w, h, KEY).is_none());
    }

    #[test]
    fn it_reads_other_zooms_a_cut_out_and_jpeg() {
        let (w, h) = (1000, 1300);
        let mut p = page(w, h, 3);
        apply(&mut p, w, h, 42, KEY, 3.0);
        for z in [0.5f32, 0.75, 1.33, 2.0] {
            let (q, qw, qh) = zoom(&p, w, h, z);
            let d = detect(&q, qw, qh, KEY).unwrap_or_else(|| panic!("zoom {z}"));
            assert_eq!(d.id, 42, "zoom {z}: {d:?}");
        }
        // a cut-out that starts off the tile grid
        let (cw, ch) = (600, 700);
        let mut cut = vec![0f32; cw * ch];
        for y in 0..ch {
            cut[y * cw..(y + 1) * cw].copy_from_slice(&p[(y + 217) * w + 93..(y + 217) * w + 93 + cw]);
        }
        assert_eq!(detect(&cut, cw, ch, KEY).expect("cut-out").id, 42);
        // JPEG at 60
        let gray: Vec<u8> = p.iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect();
        let img = image::GrayImage::from_raw(w as u32, h as u32, gray).unwrap();
        let mut buf = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 60).encode_image(&img).unwrap();
        let back = image::load_from_memory(&buf).unwrap().to_luma8();
        let jp: Vec<f32> = back.as_raw().iter().map(|v| *v as f32).collect();
        assert_eq!(detect(&jp, w, h, KEY).expect("jpeg").id, 42);
    }
}
