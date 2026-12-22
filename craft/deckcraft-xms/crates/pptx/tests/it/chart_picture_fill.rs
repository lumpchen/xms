//! A pie slice filled with a picture (`c:dPt` → `a:blipFill`, the image a relationship of the chart
//! part) is read with its image, and an unchanged chart keeps it through a save.

use std::io::{Cursor, Read, Write};
use std::sync::Arc;

use deckcraft_geom::Xfrm;
use deckcraft_model::chart::{Chart, ChartType};
use deckcraft_model::style::{ColorRef, Fill};
use deckcraft_model::{LayoutType, Shape, ShapeId, ShapeKind, defaults};

const IMAGE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

fn png() -> Vec<u8> {
    let mut out = Cursor::new(vec![]);
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(4, 4, image::Rgb([200, 30, 30])))
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

fn entries(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip");
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).expect("entry");
            let mut d = vec![];
            f.read_to_end(&mut d).expect("read");
            (f.name().to_string(), d)
        })
        .collect()
}

fn pack(entries: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        out.start_file(name, zip::write::SimpleFileOptions::default()).expect("start");
        out.write_all(&data).expect("write");
    }
    out.finish().expect("finish").into_inner()
}

/// A deck with a pie whose first slice is filled with a picture, as PowerPoint stores it.
fn deck_with_picture_slice() -> Vec<u8> {
    let mut p = defaults::new_presentation(None);
    p.slides.clear();
    let layout = defaults::layout_of_kind(&p, LayoutType::Blank).unwrap_or_default();
    let mut slide = defaults::new_slide(&mut p, layout).expect("slide");
    let mut chart = Chart::sample(ChartType::Pie);
    chart.series.truncate(1);
    chart.series[0].point_fills = vec![(0, Fill::solid(ColorRef::rgb(deckcraft_color::Rgba::rgb(1, 2, 3))))];
    slide.shapes.push(Shape {
        id: ShapeId(p.alloc_id().expect("id")),
        name: "Pie".into(),
        xfrm: Some(Xfrm::new(40.0, 40.0, 400.0, 300.0)),
        kind: ShapeKind::Chart(Box::new(chart)),
        ..Default::default()
    });
    p.slides.push(Arc::new(slide));
    let mut parts = entries(&deckcraft_pptx::export(&p).expect("export"));
    for (name, data) in &mut parts {
        if name == "ppt/charts/chart1.xml" {
            let xml = String::from_utf8(std::mem::take(data)).expect("utf8");
            let from = xml.find("<c:dPt>").expect("a data point");
            let a = from + xml[from..].find("<a:solidFill>").expect("its fill");
            let b = a + xml[a..].find("</a:solidFill>").expect("fill end") + "</a:solidFill>".len();
            let blip = r#"<a:blipFill><a:blip r:embed="rId9"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>"#;
            *data = format!("{}{blip}{}", &xml[..a], &xml[b..]).into_bytes();
        }
    }
    let rel = format!(r#"<Relationship Id="rId9" Type="{IMAGE_REL}" Target="../media/slice.png"/>"#);
    match parts.iter_mut().find(|(n, _)| n == "ppt/charts/_rels/chart1.xml.rels") {
        Some((_, data)) => {
            let xml = String::from_utf8(std::mem::take(data)).expect("utf8");
            *data = xml.replace("</Relationships>", &format!("{rel}</Relationships>")).into_bytes();
        }
        None => {
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rel}</Relationships>"#
            );
            parts.push(("ppt/charts/_rels/chart1.xml.rels".into(), xml.into_bytes()));
        }
    }
    parts.push(("ppt/media/slice.png".into(), png()));
    pack(parts)
}

#[test]
fn a_picture_filled_slice_is_read_and_survives_a_save() {
    let bytes = deck_with_picture_slice();
    let p = deckcraft_pptx::import(&bytes).expect("import");
    let ShapeKind::Chart(c) = &p.slides[0].shapes[0].kind else { panic!("not a chart") };
    let Some((0, Fill::Picture(pf))) = c.series[0].point_fills.first() else { panic!("{:?}", c.series[0].point_fills) };
    assert_eq!(p.media(pf.media).expect("the slice's image").data.as_slice(), png().as_slice());

    // Unchanged, the chart is written back whole, with the picture and its relationship.
    let saved = entries(&deckcraft_pptx::export(&p).expect("export"));
    let chart = saved.iter().find(|(n, _)| n == "ppt/charts/chart1.xml").map(|(_, d)| String::from_utf8_lossy(d).into_owned()).expect("chart part");
    assert!(chart.contains("a:blipFill") && chart.contains("rId9"), "{chart}");
    assert!(saved.iter().any(|(n, d)| n.starts_with("ppt/media/") && d.as_slice() == png().as_slice()), "the image is still in the package");
}
