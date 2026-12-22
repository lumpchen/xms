//! The forensic watermark through the real chain: a PDF is given the overlay, the copy is drawn by the page renderer
//! (as a viewer would), the picture is then treated the way a leaked screenshot is, and the ID is read from it.
#![cfg(feature = "pdf-edit")]

use xms_core::forensic::{detect, Detection};
use xms_core::pdf_edit::forensic_copy;
use xms_core::preview::pdf;

const KEY: &[u8] = b"prototype key";

fn gray(png: &[u8]) -> (Vec<f32>, usize, usize) {
    let img = image::load_from_memory(png).unwrap().to_luma8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    (img.as_raw().iter().map(|v| *v as f32).collect(), w, h)
}

fn jpeg(p: &[f32], w: usize, h: usize, q: u8) -> Vec<f32> {
    let img = image::GrayImage::from_raw(w as u32, h as u32, p.iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect()).unwrap();
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, q).encode_image(&img).unwrap();
    image::load_from_memory(&buf).unwrap().to_luma8().as_raw().iter().map(|v| *v as f32).collect()
}

fn resize(p: &[f32], w: usize, h: usize, z: f32) -> (Vec<f32>, usize, usize) {
    let img = image::GrayImage::from_raw(w as u32, h as u32, p.iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect()).unwrap();
    let (nw, nh) = ((w as f32 * z) as u32, (h as f32 * z) as u32);
    let r = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle);
    (r.as_raw().iter().map(|v| *v as f32).collect(), nw as usize, nh as usize)
}

fn crop(p: &[f32], w: usize, x: usize, y: usize, cw: usize, ch: usize) -> Vec<f32> {
    (0..ch).flat_map(|r| p[(y + r) * w + x..(y + r) * w + x + cw].to_vec()).collect()
}

#[test]
fn a_delivery_id_survives_what_happens_to_a_screenshot() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("copy.pdf");
    let id = 20_240_517;
    forensic_copy(std::path::Path::new("tests/fixtures/sample.pdf"), &out, id, KEY, 2.5).unwrap();
    let (orig, copy) = (std::fs::read("tests/fixtures/sample.pdf").unwrap(), std::fs::read(&out).unwrap());
    println!("size: original {} B, copy {} B", orig.len(), copy.len());

    // what a viewer shows at 96 dpi (scale 1.33), and what the original looks like
    let shot = pdf::render_page_png(&copy, 0, 1.333).unwrap();
    let (p, w, h) = gray(&shot);
    let plain = gray(&pdf::render_page_png(&orig, 0, 1.333).unwrap()).0;
    let mean_dark = plain.iter().zip(&p).map(|(a, b)| a - b).sum::<f32>() / p.len() as f32;
    let max_dark = plain.iter().zip(&p).map(|(a, b)| a - b).fold(0f32, f32::max);
    println!("page {w}x{h}; mean darkening {mean_dark:.2} levels, largest {max_dark:.0}");

    let check = |name: &str, d: Option<Detection>| {
        match &d {
            Some(d) => println!("{name:<28} -> id {} scale {:.2} sync {:.1} weakest bit {:.1} repaired {}", d.id, d.scale, d.sync, d.confidence, d.repaired),
            None => println!("{name:<28} -> nothing found"),
        }
        d.map_or(false, |d| d.id == id)
    };
    let mut results = vec![("screenshot at 133%", check("screenshot at 133%", detect(&p, w, h, KEY)))];
    for q in [90u8, 70, 50] {
        let j = jpeg(&p, w, h, q);
        let name = format!("JPEG {q}");
        results.push((Box::leak(name.clone().into_boxed_str()) as &str, check(&name, detect(&j, w, h, KEY))));
    }
    for z in [0.5f32, 0.75, 1.5] {
        let (r, rw, rh) = resize(&p, w, h, z);
        let name = format!("resized to {:.0}%", z * 100.0);
        results.push((Box::leak(name.clone().into_boxed_str()) as &str, check(&name, detect(&r, rw, rh, KEY))));
    }
    let (r, rw, rh) = resize(&p, w, h, 0.75);
    let name = "75% then JPEG 60".to_string();
    results.push((Box::leak(name.clone().into_boxed_str()) as &str, check(&name, detect(&jpeg(&r, rw, rh, 60), rw, rh, KEY))));
    let c = crop(&p, w, w / 5, h / 6, w / 2, h / 2);
    results.push(("cut-out, a quarter of the page", check("cut-out, a quarter of the page", detect(&c, w / 2, h / 2, KEY))));
    results.push(("other key", detect(&p, w, h, b"wrong").is_none()));
    let (plain_g, pw, ph) = gray(&pdf::render_page_png(&orig, 0, 1.333).unwrap());
    results.push(("no watermark", detect(&plain_g, pw, ph, KEY).is_none()));

    let failed: Vec<&str> = results.iter().filter(|(_, ok)| !ok).map(|(n, _)| *n).collect();
    println!("failed: {failed:?}");
    assert!(results[0].1 && results[1].1, "plain screenshot and JPEG 90 must read: {failed:?}");
}

/// The page inside a viewer window: grey margins, a white toolbar strip with a few dark marks.
fn in_window(p: &[f32], w: usize, h: usize) -> (Vec<f32>, usize, usize) {
    let (ww, wh) = (w + 420, h + 260);
    let mut win = vec![60f32; ww * wh];
    for y in 0..70 {
        for x in 0..ww {
            win[y * ww + x] = if (x / 90 + y / 20) % 3 == 0 && y > 25 && y < 45 { 40.0 } else { 245.0 };
        }
    }
    for y in 0..h {
        for x in 0..w {
            win[(y + 120) * ww + x + 150] = p[y * w + x];
        }
    }
    (win, ww, wh)
}

/// How faint can the texture be? Prints, for several strengths, what is read after harsher treatment.
#[test]
#[ignore]
fn how_faint_can_the_texture_be() {
    let dir = tempfile::tempdir().unwrap();
    let id = 777_000_123;
    for strength in [0.8f32, 1.2, 1.6, 2.0, 2.5] {
        let out = dir.path().join(format!("s{strength}.pdf"));
        forensic_copy(std::path::Path::new("tests/fixtures/sample.pdf"), &out, id, KEY, strength).unwrap();
        let copy = std::fs::read(&out).unwrap();
        let (p, w, h) = gray(&pdf::render_page_png(&copy, 0, 1.333).unwrap());
        let plain = gray(&pdf::render_page_png(&std::fs::read("tests/fixtures/sample.pdf").unwrap(), 0, 1.333).unwrap()).0;
        let mean = plain.iter().zip(&p).map(|(a, b)| a - b).sum::<f32>() / p.len() as f32;
        let ok = |d: Option<Detection>| match d {
            Some(d) if d.id == id => format!("ok({:.0}σ,r{})", d.confidence, d.repaired),
            Some(_) => "WRONG".to_string(),
            None => "-".to_string(),
        };
        let (win, ww, wh) = in_window(&p, w, h);
        let (r75, w75, h75) = resize(&p, w, h, 0.75);
        let (r50, w50, h50) = resize(&p, w, h, 0.5);
        println!(
            "strength {strength}: darkening {mean:.1} | plain {} | jpeg50 {} | 75%+jpeg60 {} | 50%+jpeg70 {} | window {} | quarter {}",
            ok(detect(&p, w, h, KEY)),
            ok(detect(&jpeg(&p, w, h, 50), w, h, KEY)),
            ok(detect(&jpeg(&r75, w75, h75, 60), w75, h75, KEY)),
            ok(detect(&jpeg(&r50, w50, h50, 70), w50, h50, KEY)),
            ok(detect(&win, ww, wh, KEY)),
            ok(detect(&crop(&p, w, w / 5, h / 6, w / 2, h / 2), w / 2, h / 2, KEY)),
        );
    }
}

#[test]
fn a_leaked_screenshot_leads_to_the_recipient() {
    use xms_core::Library;
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::open_in_memory().unwrap();
    let src = dir.path().join("plan.pdf");
    std::fs::copy("tests/fixtures/sample.pdf", &src).unwrap();
    let before = std::fs::read(&src).unwrap();

    let alice = lib.deliver_pdf(&src, "Alice <alice@example.com>", "Q3 draft", &dir.path().join("out"), 2.5).unwrap();
    let bob = lib.deliver_pdf(&src, "Bob", "", &dir.path().join("out"), 2.5).unwrap();
    assert_ne!(alice.id, bob.id);
    assert_eq!(std::fs::read(&src).unwrap(), before, "the original stays as it is");
    assert!(std::path::Path::new(&bob.output).exists());
    // the same key marks every copy; two copies differ
    assert_ne!(std::fs::read(&alice.output).unwrap(), std::fs::read(&bob.output).unwrap());
    assert_eq!(lib.list_deliveries().unwrap().len(), 2);

    // Bob's copy is shown on a screen, captured and saved as a JPEG
    let shot = pdf::render_page_png(&std::fs::read(&bob.output).unwrap(), 0, 1.0).unwrap();
    let leak = dir.path().join("leak.jpg");
    image::load_from_memory(&shot).unwrap().to_rgb8().save_with_format(&leak, image::ImageFormat::Jpeg).unwrap();
    let t = lib.trace_image(&leak).unwrap().expect("a watermark");
    assert_eq!(t.detection.id, bob.id);
    assert_eq!(t.delivery.unwrap().recipient, "Bob");

    // the leaked file may be the PDF itself
    let t = lib.trace_file(std::path::Path::new(&alice.output)).unwrap().expect("a watermark in the PDF");
    assert_eq!(t.delivery.unwrap().recipient, "Alice <alice@example.com>");
    let fp = lib.trace_file(&src).unwrap();
    assert!(fp.is_none(), "the original has none: {:?}", fp.map(|t| t.detection));

    // a picture with no watermark, and a copy that is not in this library
    let plain = dir.path().join("plain.png");
    std::fs::write(&plain, pdf::render_page_png(&before, 0, 1.0).unwrap()).unwrap();
    assert!(lib.trace_image(&plain).unwrap().is_none());
    let other = Library::open_in_memory().unwrap();
    assert!(other.trace_image(&leak).unwrap().is_none(), "another library has another key");
}

/// Detection rate per kind of treatment over several delivery IDs, as a table, plus false positives on unmarked pages.
/// `cargo test -p xms-core --features pdf-edit --test forensic_pdf robustness_report -- --ignored --nocapture`
#[test]
#[ignore]
fn robustness_report() {
    let dir = tempfile::tempdir().unwrap();
    let src = std::path::Path::new("tests/fixtures/sample.pdf");
    let orig = std::fs::read(src).unwrap();
    let ids = [3u32, 1_000_001, 77_777_777, 123_456_789, 2_000_000_000, 987_654_321, 42, 31_415_926];
    for strength in [1.4f32] {
        type Treat = Box<dyn Fn(&[f32], usize, usize) -> (Vec<f32>, usize, usize)>;
        let treats: Vec<(&str, Treat)> = vec![
            ("screenshot 100%", Box::new(|p, w, h| (p.to_vec(), w, h))),
            ("JPEG 90", Box::new(|p, w, h| (jpeg(p, w, h, 90), w, h))),
            ("JPEG 70", Box::new(|p, w, h| (jpeg(p, w, h, 70), w, h))),
            ("JPEG 50", Box::new(|p, w, h| (jpeg(p, w, h, 50), w, h))),
            ("resize 150%", Box::new(|p, w, h| resize(p, w, h, 1.5))),
            ("resize 75%", Box::new(|p, w, h| resize(p, w, h, 0.75))),
            ("resize 50%", Box::new(|p, w, h| resize(p, w, h, 0.5))),
            ("75% + JPEG 60", Box::new(|p, w, h| { let (r, a, b) = resize(p, w, h, 0.75); (jpeg(&r, a, b, 60), a, b) })),
            ("50% + JPEG 70", Box::new(|p, w, h| { let (r, a, b) = resize(p, w, h, 0.5); (jpeg(&r, a, b, 70), a, b) })),
            ("crop: half page", Box::new(|p, w, h| (crop(p, w, w / 4, h / 4, w / 2, h / 2), w / 2, h / 2))),
            ("crop: quarter page", Box::new(|p, w, h| (crop(p, w, w / 5, h / 6, w / 2, h / 2), w / 2, h / 2))),
            ("in a window", Box::new(in_window)),
        ];
        let mut hit = vec![0usize; treats.len()];
        let mut wrong = 0usize;
        let mut mean_dark = 0f32;
        for (n, id) in ids.iter().enumerate() {
            let out = dir.path().join(format!("b{strength}-{n}.pdf"));
            forensic_copy(src, &out, *id, KEY, strength).unwrap();
            let (p, w, h) = gray(&pdf::render_page_png(&std::fs::read(&out).unwrap(), 0, 1.333).unwrap());
            let plain = gray(&pdf::render_page_png(&orig, 0, 1.333).unwrap()).0;
            mean_dark += plain.iter().zip(&p).map(|(a, b)| a - b).sum::<f32>() / p.len() as f32 / ids.len() as f32;
            for (k, (_, t)) in treats.iter().enumerate() {
                let (q, qw, qh) = t(&p, w, h);
                match detect(&q, qw, qh, KEY) {
                    Some(d) if d.id == *id => hit[k] += 1,
                    Some(_) => wrong += 1,
                    None => {}
                }
            }
        }
        // pages without a watermark, as seen after the same treatments
        let (plain, w, h) = gray(&pdf::render_page_png(&orig, 0, 1.333).unwrap());
        let mut false_pos = 0;
        for (_, t) in &treats {
            let (q, qw, qh) = t(&plain, w, h);
            if detect(&q, qw, qh, KEY).is_some() {
                false_pos += 1;
            }
        }
        println!("\n### strength {strength} (mean darkening {mean_dark:.1} levels, {} IDs)\n| treatment | read correctly |\n|---|---|", ids.len());
        for (k, (name, _)) in treats.iter().enumerate() {
            println!("| {name} | {}/{} |", hit[k], ids.len());
        }
        println!("wrong ID: {wrong}; false positives on unmarked page: {false_pos}/{}", treats.len());
    }
}

/// The watermark is an image laid over the page: the page's own text and drawing stay as they were.
#[test]
fn the_pages_own_text_stays_text() {
    let dir = tempfile::tempdir().unwrap();
    let src = std::path::Path::new("tests/fixtures/sample.pdf");
    let out = dir.path().join("copy.pdf");
    forensic_copy(src, &out, 99, KEY, 1.4).unwrap();
    let words = |p: &std::path::Path| xms_core::extract::extract(p, "pdf", &xms_core::extract::ocr::OcrConfig::disabled()).unwrap().text.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    let (a, b) = (words(src), words(&out));
    assert!(!a.is_empty());
    assert_eq!(a, b, "the same words are found in the copy");
}

/// One copy per recipient from a session: each has its own ID, the session is left as it was, and a leak is traced.
#[test]
fn a_batch_makes_one_traceable_copy_each() {
    use xms_core::pdf_edit::EditSession;
    use xms_core::Library;
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::open_in_memory().unwrap();
    let src = dir.path().join("deck.pdf");
    std::fs::copy("tests/fixtures/sample.pdf", &src).unwrap();
    let mut s = EditSession::open(0, &src.to_string_lossy()).unwrap();
    let rev = s.revision();
    let who: Vec<(String, String)> = ["Ann", "Ben", "Cy"].iter().map(|n| (n.to_string(), "batch".to_string())).collect();
    let made: Vec<_> = lib.deliver_batch(&mut s, &who, &dir.path().join("out"), 1.4).unwrap().into_iter().map(|r| r.unwrap()).collect();
    assert_eq!(made.len(), 3);
    assert_eq!(s.revision(), rev, "the session is as it was");
    assert!(made.iter().all(|d| std::path::Path::new(&d.output).exists() && d.output.contains(&format!(".{}.", d.id)) && d.algo == xms_core::forensic::ALGO_VERSION));
    let ben = &made[1];
    let t = lib.trace_file(std::path::Path::new(&ben.output)).unwrap().expect("a watermark");
    assert_eq!(t.delivery.unwrap().recipient, "Ben");
}

#[test]
fn a_dark_page_carries_the_id_too() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("dark-copy.pdf");
    let src = std::path::Path::new("tests/fixtures/dark.pdf");
    let id = 4_242_424;
    forensic_copy(src, &out, id, KEY, 1.4).unwrap();
    let (orig, copy) = (std::fs::read(src).unwrap(), std::fs::read(&out).unwrap());
    let plain = gray(&pdf::render_page_png(&orig, 0, 1.333).unwrap());
    let (p, w, h) = gray(&pdf::render_page_png(&copy, 0, 1.333).unwrap());
    let mean = p.iter().zip(&plain.0).map(|(a, b)| a - b).sum::<f32>() / p.len() as f32;
    let max = p.iter().zip(&plain.0).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
    println!("page {w}x{h}; mean change {mean:+.2} levels, largest {max:.0}");
    assert!(detect(&plain.0, plain.1, plain.2, KEY).is_none(), "the original must carry nothing");
    let d = detect(&p, w, h, KEY);
    println!("{d:?}");
    assert_eq!(d.map(|d| d.id), Some(id));
    let j = jpeg(&p, w, h, 70);
    assert_eq!(detect(&j, w, h, KEY).map(|d| d.id), Some(id), "JPEG 70");
    let (r, rw, rh) = resize(&p, w, h, 0.75);
    assert_eq!(detect(&r, rw, rh, KEY).map(|d| d.id), Some(id), "75%");
}
