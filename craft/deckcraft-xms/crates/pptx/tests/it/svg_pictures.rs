//! SVG-only pictures (xms port): `a:blip` with no `r:embed`, the SVG named by `asvg:svgBlip` in the
//! extension list (what PowerPoint writes for icons). Read support lives in craft-drawingml's `blip_fill`.

use std::io::{Cursor, Read, Write};

use deckcraft_geom::Xfrm;
use deckcraft_model::style::{Fill, PictureFill};
use deckcraft_model::{Shape, ShapeId, defaults};

const SVG: &[u8] = br##"<svg viewBox="0 0 10 10" xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10" fill="#f00"/></svg>"##;

#[test]
fn an_svg_only_blip_is_read_as_a_picture() {
    let mut p = defaults::new_presentation(None);
    let media = p.add_media("icon.svg", "image/svg+xml", SVG.to_vec()).expect("media");
    let id = ShapeId(p.alloc_id().expect("ids"));
    let first = p.slides[0].id;
    p.slide_mut(first).expect("slide").shapes.push(Shape {
        id,
        name: "Icon".into(),
        xfrm: Some(Xfrm::new(10.0, 10.0, 100.0, 100.0)),
        fill: Some(Fill::Picture(PictureFill { media, ..Default::default() })),
        ..Default::default()
    });
    let bytes = deckcraft_pptx::export(&p).expect("export");

    // Rewrite `<a:blip r:embed="X"/>` into the PowerPoint SVG-only shape.
    let mut zin = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip");
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut rewritten = false;
    for i in 0..zin.len() {
        let mut f = zin.by_index(i).expect("entry");
        let name = f.name().to_string();
        let mut data = Vec::new();
        f.read_to_end(&mut data).expect("read");
        if name == "ppt/slides/slide1.xml" {
            let xml = String::from_utf8(data).expect("utf8");
            let at = xml.find("<a:blip r:embed=\"").expect("blip");
            let rest = &xml[at + 17..];
            let end = rest.find('"').unwrap();
            let rid = &rest[..end];
            let close = rest.find("/>").unwrap();
            let tail = &rest[close + 2..];
            let new = format!(
                "{}<a:blip><a:extLst><a:ext uri=\"{{96DAC541-7B7A-43D3-8B79-37D633B846F1}}\"><asvg:svgBlip xmlns:asvg=\"http://schemas.microsoft.com/office/drawing/2016/SVG/main\" r:embed=\"{rid}\"/></a:ext></a:extLst></a:blip>{tail}",
                &xml[..at]
            );
            data = new.into_bytes();
            rewritten = true;
        }
        out.start_file(name, zip::write::SimpleFileOptions::default()).expect("start");
        out.write_all(&data).expect("write");
    }
    assert!(rewritten);
    let bytes = out.finish().expect("finish").into_inner();

    let back = deckcraft_pptx::import(&bytes).expect("import");
    let s = back.slides[0].shapes.iter().find(|s| s.name == "Icon").expect("shape kept");
    let Some(Fill::Picture(pf)) = &s.fill else { panic!("{:?}", s.fill) };
    let m = back.media(pf.media).expect("media kept");
    assert_eq!(m.data.as_slice(), SVG);
}
