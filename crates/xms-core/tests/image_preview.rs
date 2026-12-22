#![cfg(feature = "image-preview")]

use image::{ImageFormat, RgbImage};
use xms_core::preview::img;

fn sample(w: u32, h: u32, fmt: ImageFormat) -> Vec<u8> {
    let im = RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 128]));
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(im).write_to(&mut out, fmt).unwrap();
    out.into_inner()
}

fn dims(png: &[u8]) -> (u32, u32) {
    let im = image::load_from_memory(png).unwrap();
    (im.width(), im.height())
}

#[test]
fn shrinks_but_never_enlarges() {
    let big = sample(1600, 800, ImageFormat::Jpeg);
    let png = img::render_png(&big, 400).unwrap();
    assert_eq!(&png[..4], b"\x89PNG");
    assert_eq!(dims(&png), (400, 200));

    let small = sample(100, 50, ImageFormat::Png);
    assert_eq!(dims(&img::render_png(&small, 400).unwrap()), (100, 50));
    assert!(img::render_png(b"not an image", 400).is_err());
}

#[test]
fn scan_makes_image_thumbnail_and_preview() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.jpg"), sample(1200, 900, ImageFormat::Jpeg)).unwrap();
    std::fs::write(dir.path().join("b.png"), sample(300, 300, ImageFormat::Png)).unwrap();
    let mut lib = xms_core::Library::open_in_memory().unwrap();
    let sid = lib.add_source(dir.path().to_str().unwrap(), &["jpg".to_string(), "png".to_string()]).unwrap();
    assert_eq!(lib.scan_source(sid).unwrap().added, 2);
    for d in lib.list_documents(5, 0).unwrap() {
        let t = lib.get_thumbnail(d.id).unwrap().expect("thumbnail");
        assert!(dims(&t).0.max(dims(&t).1) <= 320);
        let p = lib.render_preview(d.id, 0, 1.6).unwrap();
        assert_eq!(&p[..4], b"\x89PNG");
        assert!(lib.render_preview(d.id, 1, 1.6).is_err());
    }
}
