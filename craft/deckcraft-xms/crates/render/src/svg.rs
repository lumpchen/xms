//! SVG pictures (`image/svg+xml`), the vector form PowerPoint stores icons and stock graphics in:
//! parsed and drawn by resvg into a bitmap of the size the slide needs, so they go through the same
//! crop, tile and recolour path as any other picture.
//!
//! Not drawn: `<text>` (resvg's text support needs a font database and this build has none, so
//! text-as-text is skipped; text converted to outlines, which is how icons are exported, draws),
//! and raster images embedded in the SVG.

use resvg::{tiny_skia, usvg};

/// Largest side drawn.
const MAX_SIDE: u32 = 4096;
/// Largest SVG file read.
const MAX_BYTES: usize = 32 << 20;

/// Is `bytes` an SVG document? Looks for an `<svg` start tag near the top (after an optional BOM,
/// XML declaration, doctype or comments).
pub fn is_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(2048)];
    head.windows(4).any(|w| w.eq_ignore_ascii_case(b"<svg"))
}

/// Draw the SVG `bytes` into straight RGBA with its longer side `side` px (transparent where it
/// draws nothing). `None` when it doesn't parse or has no size.
pub fn rasterize(bytes: &[u8], side: u32) -> Option<image::RgbaImage> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let (tw, th) = (tree.size().width(), tree.size().height());
    if !(tw.is_finite() && th.is_finite() && tw > 0.0 && th > 0.0) {
        return None;
    }
    let k = side.clamp(16, MAX_SIDE) as f32 / tw.max(th);
    let w = ((tw * k).round() as u32).clamp(1, MAX_SIDE);
    let h = ((th * k).round() as u32).clamp(1, MAX_SIDE);
    let mut pm = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(w as f32 / tw, h as f32 / th), &mut pm.as_mut());
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for p in pm.pixels() {
        let c = p.demultiply();
        out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    image::RgbaImage::from_raw(w, h, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED_SQUARE: &[u8] =
        br##"<?xml version="1.0"?><svg viewBox="0 0 20 10" xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10" fill="#ff0000"/></svg>"##;

    #[test]
    fn an_svg_is_drawn_at_the_requested_size_with_its_aspect_ratio() {
        let img = rasterize(RED_SQUARE, 200).unwrap();
        assert_eq!(img.dimensions(), (200, 100));
        assert_eq!(img.get_pixel(20, 50).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(150, 50).0[3], 0, "where the SVG draws nothing it stays transparent");
    }

    #[test]
    fn decode_image_reads_an_svg() {
        assert!(is_svg(RED_SQUARE));
        assert!(crate::decode_image(RED_SQUARE).is_some());
    }

    #[test]
    fn junk_and_sizeless_svgs_are_refused_not_crashed_on() {
        assert!(!is_svg(b"\x89PNG\r\n\x1a\n"));
        assert!(rasterize(b"<svg", 64).is_none());
        assert!(rasterize(br#"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0"/>"#, 64).is_none());
    }
}
