#![cfg(feature = "pdf-edit")]

use xms_core::pdf_edit::{EditSession, TextFormat};
use xms_core::preview::pdf;

fn fixture() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/sample.pdf")).unwrap()
}

fn open() -> (tempfile::TempDir, String, EditSession) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.pdf");
    std::fs::write(&path, fixture()).unwrap();
    let path = path.to_string_lossy().into_owned();
    let s = EditSession::open(1, &path).unwrap();
    (dir, path, s)
}

#[test]
fn rotate_delete_move_insert_and_undo() {
    let (_dir, _path, mut s) = open();
    let n = s.page_count().unwrap();
    assert!(n >= 3, "fixture needs several pages, got {n}");
    assert!(!s.can_undo());

    s.rotate(&[0], 90).unwrap();
    assert_eq!(s.rotations().unwrap()[0], 90);
    s.rotate(&[0], -180).unwrap();
    assert_eq!(s.rotations().unwrap()[0], 270);
    s.undo();
    s.undo();
    assert_eq!(s.rotations().unwrap()[0], 0);
    s.redo();
    assert_eq!(s.rotations().unwrap()[0], 90);

    // a new edit drops what was undone
    s.undo();
    s.delete(&[1]).unwrap();
    assert_eq!(s.page_count().unwrap(), n - 1);
    assert!(!s.can_redo());

    s.insert_blank(0).unwrap();
    assert_eq!(s.page_count().unwrap(), n);

    // move the first page to the end
    let before = s.page_count().unwrap();
    s.move_pages(&[0], before - 1).unwrap();
    assert_eq!(s.page_count().unwrap(), before);

    // the revision changes with every edit and returns on undo
    let r = s.revision();
    s.undo();
    assert_ne!(s.revision(), r);
    s.redo();
    assert_eq!(s.revision(), r);
}

#[test]
fn cannot_delete_every_page_and_bad_pages_fail_cleanly() {
    let (_dir, _path, mut s) = open();
    let n = s.page_count().unwrap();
    let all: Vec<usize> = (0..n).collect();
    assert!(s.delete(&all).is_err());
    assert!(s.rotate(&[n + 5], 90).is_err());
    assert!(s.rotate(&[0], 45).is_err());
    // failed edits leave the document and history alone
    assert_eq!(s.page_count().unwrap(), n);
    assert!(!s.can_undo());
}

#[test]
fn insert_pdf_extract_and_render() {
    let (_dir, _path, mut s) = open();
    let n = s.page_count().unwrap();
    assert_eq!(s.insert_pdf(1, "other", fixture(), None).unwrap(), n);
    assert_eq!(s.page_count().unwrap(), 2 * n);
    assert_eq!(s.insert_pdf(0, "other", fixture(), Some(&[0, 1])).unwrap(), 2);
    assert_eq!(s.page_count().unwrap(), 2 * n + 2);
    assert!(s.insert_pdf(0, "x", b"not a pdf".to_vec(), None).is_err());

    let part = s.extract_bytes(&[0, 2]).unwrap();
    assert_eq!(pdf::page_count(&part).unwrap(), 2);
    assert!(s.extract_bytes(&[]).is_err());

    let png = s.render(0, 0.3).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    // the edited document renders, and its bytes reopen with the new page count
    assert_eq!(pdf::page_count(&s.to_bytes().unwrap()).unwrap(), 2 * n + 2);
}

#[test]
fn saves_new_files_but_never_the_original() {
    let (dir, path, mut s) = open();
    let original = std::fs::read(&path).unwrap();
    s.delete(&[0]).unwrap();

    assert!(s.save_as(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original, "original must stay untouched");

    let out = dir.path().join("a-edited.pdf");
    s.save_as(out.to_str().unwrap()).unwrap();
    let saved = std::fs::read(&out).unwrap();
    assert_eq!(pdf::page_count(&saved).unwrap(), pdf::page_count(&original).unwrap() - 1);
    assert!(std::fs::read_dir(dir.path()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));

    let part = dir.path().join("a-extract.pdf");
    s.extract_to(&[0], part.to_str().unwrap()).unwrap();
    assert_eq!(pdf::page_count(&std::fs::read(&part).unwrap()).unwrap(), 1);
}

fn tiny_png() -> Vec<u8> {
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 4, image::Rgb([200, 30, 30])))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

#[test]
fn adds_content_to_pages() {
    use xms_core::pdf_edit::{AddSpec, Anchor};
    let (_dir, _path, mut s) = open();
    let n = s.page_count().unwrap();
    let plain = s.render(0, 0.5).unwrap();
    let last = std::cell::RefCell::new(plain.clone());
    let changed = |s: &EditSession| {
        let now = s.render(0, 0.5).unwrap();
        let differs = now != *last.borrow();
        *last.borrow_mut() = now;
        differs
    };

    let specs = [
        AddSpec::HeaderFooter {
            texts: vec!["Top".into(), "".into(), "".into(), "".into(), "<<Page 1 of n>>".into(), "".into()],
            font_size: 12.0,
            color: [0.0, 0.0, 0.0],
            family: "times".into(),
            start_number: 1,
            replace: true,
        },
        AddSpec::Bates { digits: 6, start: 1, prefix: "DOC-".into(), suffix: "".into(), slot: 5, font_size: 10.0, color: [0.0, 0.0, 0.0] },
        AddSpec::Watermark { text: "DRAFT".into(), font_size: 0.0, color: [0.8, 0.0, 0.0], opacity: 0.5, rotation: 45.0, behind: false },
        AddSpec::Text {
            text: "Hello\nworld".into(),
            size: 20.0,
            color: [0.0, 0.0, 1.0],
            family: "helvetica".into(),
            bold: true,
            italic: false,
            anchor: Anchor::MiddleRight,
            margin: 20.0,
        },
    ];
    for spec in &specs {
        s.add_content(&[0, 1], spec, None).unwrap();
        assert!(changed(&s), "{spec:?} left page 1 unchanged");
    }
    assert_eq!(s.page_count().unwrap(), n);

    // a background shows on a page that paints nothing of its own (the fixture's pages paint full-page
    // backdrops, which no background can show through)
    s.insert_blank(0).unwrap();
    let blank = |s: &EditSession| image::load_from_memory(&s.render(0, 0.3).unwrap()).unwrap().to_rgb8().get_pixel(2, 2).0;
    assert_eq!(blank(&s), [255, 255, 255]);
    s.add_content(&[0], &AddSpec::Background { color: [1.0, 0.0, 0.0], opacity: 1.0 }, None).unwrap();
    assert_eq!(blank(&s), [255, 0, 0]);
    s.undo();
    s.undo();
    *last.borrow_mut() = s.render(0, 0.5).unwrap();

    // an image needs its file
    let image = AddSpec::Image { anchor: Anchor::TopLeft, margin: 10.0, width_percent: 30.0 };
    assert!(s.add_content(&[0], &image, None).is_err());
    s.add_content(&[0], &image, Some(("red.png".into(), tiny_png()))).unwrap();
    assert!(changed(&s));

    // each addition is one undo step, and the result still opens
    for _ in 0..specs.len() + 1 {
        s.undo();
    }
    assert!(!s.can_undo());
    assert_eq!(s.render(0, 0.5).unwrap(), plain);
}

#[test]
fn refuses_bad_content_without_changing_anything() {
    use xms_core::pdf_edit::AddSpec;
    let (_dir, _path, mut s) = open();
    let n = s.page_count().unwrap();
    let wm = |t: &str| AddSpec::Watermark { text: t.into(), font_size: 0.0, color: [0.5; 3], opacity: 0.5, rotation: 0.0, behind: false };
    assert!(s.add_content(&[], &wm("X"), None).is_err());
    assert!(s.add_content(&[n + 3], &wm("X"), None).is_err());
    assert!(s.add_content(&[0], &wm("   "), None).is_err());
    assert!(s.add_content(&[0], &wm("水印"), None).is_err(), "standard fonts cannot draw CJK text");
    let bates = AddSpec::Bates { digits: 6, start: 1, prefix: "A#".into(), suffix: "".into(), slot: 5, font_size: 10.0, color: [0.0; 3] };
    assert!(s.add_content(&[0], &bates, None).is_err());
    assert!(!s.can_undo(), "failed additions must leave the history alone");
}

#[test]
fn edits_existing_and_added_items() {
    use xms_core::pdf_edit::{AddSpec, Anchor};
    let (_dir, _path, mut s) = open();
    let items = s.page_items(0, true).unwrap();
    assert!(items.width > 0.0 && items.height > 0.0);
    let texts: Vec<_> = items.items.iter().filter(|i| i.kind == "text").collect();
    println!("fixture page 1: {} texts, {} images", texts.len(), items.items.iter().filter(|i| i.kind == "image").count());

    // retype, move, then delete a paragraph of the page
    if let Some(t) = texts.first() {
        s.item_set_text(0, "text", t.index, "Changed words", &TextFormat { color: Some([1.0, 0.0, 0.0]), bold: Some(true), ..Default::default() }).unwrap();
        let now = s.page_items(0, true).unwrap();
        let moved = now.items.iter().find(|i| i.kind == "text" && i.text.contains("Changed")).expect("edited text is listed");
        let r = moved.rect;
        s.item_place(0, "text", moved.index, [r[0] + 20.0, r[1] - 20.0, r[2] + 20.0, r[3] - 20.0]).unwrap();
        let after = s.page_items(0, true).unwrap();
        let again = after.items.iter().find(|i| i.kind == "text" && i.text.contains("Changed")).unwrap();
        assert!((again.rect[0] - r[0] - 20.0).abs() < 1.5 && (again.rect[1] - r[1] + 20.0).abs() < 1.5, "{r:?} -> {:?}", again.rect);
        s.item_delete(0, "text", again.index).unwrap();
        assert!(!s.page_items(0, true).unwrap().items.iter().any(|i| i.text.contains("Changed")));
    }

    // an added text and an added picture can be listed, retyped, moved and removed
    s.add_content(&[0], &AddSpec::Text { text: "Note".into(), size: 14.0, color: [0.0; 3], family: "helvetica".into(), bold: false, italic: false, anchor: Anchor::TopLeft, margin: 20.0 }, None).unwrap();
    s.add_content(&[0], &AddSpec::Image { anchor: Anchor::BottomRight, margin: 10.0, width_percent: 20.0 }, Some(("red.png".into(), tiny_png()))).unwrap();
    let it = s.page_items(0, true).unwrap();
    let note = it.items.iter().find(|i| i.kind == "addedText").expect("added text listed");
    let pic = it.items.iter().find(|i| i.kind == "addedImage").expect("added image listed");
    s.item_set_text(0, "addedText", note.index, "Longer note", &TextFormat { size: Some(18.0), family: Some("times".into()), italic: Some(true), align: Some("center".into()), ..Default::default() }).unwrap();
    s.item_place(0, "addedImage", pic.index, [100.0, 100.0, 160.0, 130.0]).unwrap();
    let it = s.page_items(0, true).unwrap();
    assert_eq!(it.items.iter().find(|i| i.kind == "addedText").unwrap().text, "Longer note");
    let r = it.items.iter().find(|i| i.kind == "addedImage").unwrap().rect;
    assert!((r[0] - 100.0).abs() < 0.5 && (r[3] - 130.0).abs() < 0.5, "{r:?}");
    s.image_replace(0, "addedImage", pic.index, "blue.png", &tiny_png()).unwrap();
    s.item_delete(0, "addedText", 0).unwrap();
    s.item_delete(0, "addedImage", 0).unwrap();
    assert!(s.page_items(0, true).unwrap().items.iter().all(|i| !i.kind.starts_with("added")));

    // rotated pages report their boxes as shown
    s.rotate(&[0], 90).unwrap();
    let rot = s.page_items(0, true).unwrap();
    assert!(rot.items.iter().all(|i| i.rect[2] <= rot.width + 1.0 && i.rect[3] <= rot.height + 1.0), "{rot:?}");
    assert!(s.item_set_text(0, "addedText", 0, "x", &TextFormat::default()).is_err());
}

#[test]
fn adds_text_and_images_where_asked() {
    let (_dir, _path, mut s) = open();
    let (w, h) = { let i = s.page_items(0, true).unwrap(); (i.width, i.height) };
    // a click: text hangs from the point, a default width, kept on the page
    s.add_text_at(0, [100.0, 500.0, 100.0, 500.0], "Hi", &TextFormat::default()).unwrap();
    // a drag sets the width; a point near the edge is pulled inside
    s.add_text_at(0, [w - 5.0, 300.0, w - 5.0, 300.0], "Edge", &TextFormat { bold: Some(true), ..Default::default() }).unwrap();
    s.add_image_at(0, [50.0, 50.0, 50.0, 200.0], "a.png", &tiny_png()).unwrap();
    s.add_image_at(0, [200.0, 100.0, 400.0, 160.0], "b.png", &tiny_png()).unwrap();
    let it = s.page_items(0, true).unwrap();
    let texts: Vec<_> = it.items.iter().filter(|i| i.kind == "addedText").collect();
    let pics: Vec<_> = it.items.iter().filter(|i| i.kind == "addedImage").collect();
    assert_eq!((texts.len(), pics.len()), (2, 2));
    assert!((texts[0].rect[0] - 100.0).abs() < 0.5 && (texts[0].rect[3] - 500.0).abs() < 0.5, "{:?}", texts[0].rect);
    assert!(texts[1].rect[2] <= w + 0.5, "{:?}", texts[1].rect);
    assert!(pics.iter().all(|p| p.rect[0] >= 0.0 && p.rect[3] <= h + 0.5 && p.rect[2] <= w + 0.5));
    // the picture keeps its 2:1 proportions inside the dragged box (200 x 60 -> 120 x 60)
    let r = pics[1].rect;
    assert!(((r[2] - r[0]) / (r[3] - r[1]) - 2.0).abs() < 0.05, "{r:?}");
    assert!(s.add_text_at(0, [0.0; 4], "  ", &TextFormat::default()).is_err());
}

#[test]
fn types_chinese_in_added_and_existing_text() {
    let (_dir, _path, mut s) = open();
    let before = s.revision();
    // typed on the page: the bundled font draws it, and one undo takes the whole thing back
    s.add_text_at(0, [100.0, 500.0, 100.0, 500.0], "你好，世界 Hello", &TextFormat::default()).unwrap();
    assert!(s.can_undo());
    let it = s.page_items(0, true).unwrap();
    let t = it.items.iter().find(|i| i.kind == "addedText").expect("added text");
    assert_eq!(t.text, "你好，世界 Hello");
    // retyped into other Chinese, and again (the font is loaded once)
    s.item_set_text(0, "addedText", 0, "中文输入测试", &TextFormat::default()).unwrap();
    assert_eq!(s.page_items(0, true).unwrap().items.iter().find(|i| i.kind == "addedText").unwrap().text, "中文输入测试");
    // existing text of the page
    let n = s.page_items(0, true).unwrap().items.iter().filter(|i| i.kind == "text").count();
    assert!(n > 0);
    s.item_set_text(0, "text", 0, "已修改的文字", &TextFormat::default()).unwrap();
    assert!(s.page_items(0, true).unwrap().items.iter().any(|i| i.kind == "text" && i.text.contains("已修改")));
    // it survives saving and reopening
    let out = _dir.path().join("zh.pdf");
    s.save_as(out.to_str().unwrap()).unwrap();
    let re = EditSession::open(99, out.to_str().unwrap()).unwrap();
    assert!(re.page_items(0, true).unwrap().items.iter().any(|i| i.text.contains("中文输入测试")));
    // undo walks back over each change, hidden font loading included
    s.undo();
    s.undo();
    s.undo();
    assert_eq!(s.revision(), before);
    assert!(!s.can_undo());
    s.redo();
    assert!(s.page_items(0, true).unwrap().items.iter().any(|i| i.text == "你好，世界 Hello"));
}
