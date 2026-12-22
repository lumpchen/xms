//! Pie and doughnut drawing (xms port): a doughnut is a real ring (its hole stays empty), a slice has
//! its own outline where the file gives one, `a:noFill` slices stay empty, slices can be pulled out
//! (`c:explosion`), and the first slice starts at `c:firstSliceAng`.
//!
//! Kept apart from `chart.rs` so syncing with upstream only touches the one call site there.

use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_pie(ctx: &mut RenderContext, rctx: &Ctx, c: &Chart, m: Affine, area: Rect, size: (f64, f64), base: f64, text_col: Rgba) {
    // The plot area's box (where the file places it) with its outline and shadow.
    let area = super::frame::plot_area(ctx, rctx, m, size, c, area);
    let ring_combo = ring_combo(c);
    // A series' kind: in a pie drawn with a doughnut each series keeps its own.
    let kind_of = |s: &deckcraft_model::chart::Series| if ring_combo { s.kind.unwrap_or(ChartType::Pie) } else { c.kind };
    // The doughnut series are concentric rings, the first one innermost (as in PowerPoint).
    let rings = c.series.iter().filter(|s| kind_of(s) == ChartType::Doughnut).count();
    if c.kind == ChartType::Pie && !ring_combo {
        if let Some(s) = c.series.first() {
            draw_series(ctx, rctx, (c, s, ChartType::Pie, (0, 1)), m, area, base, text_col);
        }
        return;
    }
    // A pie and a doughnut together share one centre and radius, drawn in order.
    let mut ring = 0;
    for s in &c.series {
        let kind = kind_of(s);
        draw_series(ctx, rctx, (c, s, kind, (ring, rings)), m, area, base, text_col);
        if kind == ChartType::Doughnut {
            ring += 1;
        }
    }
}

/// A pie and a doughnut in one plot area: the craft reader calls such a chart a combo.
pub(super) fn ring_combo(c: &Chart) -> bool {
    let round = |k: ChartType| matches!(k, ChartType::Pie | ChartType::Doughnut);
    c.kind == ChartType::Combo && !c.series.is_empty() && c.series.iter().all(|s| s.kind.is_some_and(round))
}

/// One pie or doughnut series (`kind`) of chart `c`; `ring` is its place among the doughnut rings.
#[allow(clippy::too_many_arguments)]
fn draw_series(
    ctx: &mut RenderContext,
    rctx: &Ctx,
    (c, s, kind, ring): (&Chart, &deckcraft_model::chart::Series, ChartType, (usize, usize)),
    m: Affine,
    area: Rect,
    base: f64,
    text_col: Rgba,
) {
    let vals: Vec<f64> = s.values.iter().map(|v| v.unwrap_or(0.0).max(0.0)).collect();
    let total: f64 = vals.iter().sum();
    if total <= 0.0 {
        return;
    }
    // Only a pie's slices are pulled out.
    let explosion = |i: usize| -> f64 {
        if kind != ChartType::Pie {
            return 0.0;
        }
        s.pie.point_explosions.iter().find(|(k, _)| *k == i).map(|(_, e)| *e).unwrap_or(s.pie.explosion).clamp(0.0, 400.0) / 100.0
    };
    let max_ex = (0..vals.len()).map(explosion).fold(0.0, f64::max);
    // A plot area the file places is the pie's box; without one the pie keeps a margin. Leave room
    // for the pulled-out slices, as PowerPoint does.
    let fit = if c.frame.plot_layout.is_some() { 1.0 } else { 0.95 };
    let pie_r = (area.width().min(area.height()) / 2.0) * fit / (1.0 + max_ex);
    let cen = area.center();
    // A doughnut is a ring of slices with the hole left empty (so whatever is behind the chart shows
    // through it); a pie's slices meet at the centre. With several doughnut series each takes its
    // own band between the hole and the outer edge.
    let (r, inner) = if kind == ChartType::Doughnut {
        let hole = pie_r * c.hole_size.clamp(0.1, 0.9);
        let band = (pie_r - hole) / ring.1.max(1) as f64;
        (hole + band * (ring.0 + 1) as f64, hole + band * ring.0 as f64)
    } else {
        (pie_r, 0.0)
    };
    // A slice's outline: its own `a:ln`, else the series', where the file gives one (`a:noFill`
    // draws none); otherwise none, as in PowerPoint.
    let outline = |i: usize| -> Option<(Rgba, f64)> {
        let line = s.pie.point_lines.iter().find(|(k, _)| *k == i).map(|(_, l)| l).or(s.line.as_ref());
        match line {
            None => None,
            Some(l) => match l.fill.as_ref() {
                Some(Fill::Solid { color: cc }) => Some((rctx.color(cc, None), l.width.unwrap_or(0.75).clamp(0.0, 20.0))).filter(|(_, w)| *w > 0.0),
                _ => None,
            },
        }
    };
    let percents = s.pie.labels.percent.then(|| percent_labels(c, s, &vals));
    let mut a0 = -std::f64::consts::FRAC_PI_2 + c.first_slice_angle.rem_euclid(360.0).to_radians();
    for (i, v) in vals.iter().enumerate() {
        let sweep = v / total * std::f64::consts::TAU;
        let mid = a0 + sweep / 2.0;
        // The slice's own centre: moved out along its middle by the explosion.
        let off = explosion(i) * r;
        let sc = Point::new(cen.x + off * mid.cos(), cen.y + off * mid.sin());
        let mut p = BezPath::new();
        let arc = kurbo::Arc::new(sc, (r, r), a0, sweep, 0.0);
        if inner > 0.0 {
            p.move_to(Point::new(sc.x + inner * a0.cos(), sc.y + inner * a0.sin()));
            p.line_to(Point::new(sc.x + r * a0.cos(), sc.y + r * a0.sin()));
            p.extend(arc.append_iter(0.1));
            let back = kurbo::Arc::new(sc, (inner, inner), a0 + sweep, -sweep, 0.0);
            p.line_to(Point::new(sc.x + inner * (a0 + sweep).cos(), sc.y + inner * (a0 + sweep).sin()));
            p.extend(back.append_iter(0.1));
        } else {
            p.move_to(sc);
            p.line_to(Point::new(sc.x + r * a0.cos(), sc.y + r * a0.sin()));
            p.extend(arc.append_iter(0.1));
        }
        p.close_path();
        ctx.set_transform(m);
        // `a:noFill` leaves the slice empty (a ring with a gap in it), as in PowerPoint.
        // The slice's own fill, else its series' (which then takes the palette's place for every point).
        let own = s.point_fills.iter().find(|(k, _)| *k == i).map(|(_, f)| f).or(s.fill.as_ref());
        // The series' shadow, cast by each slice: its fill when it has one, else its edge.
        if *v > 0.0
            && let Some(sh) = s.pie.effects.as_ref().and_then(|e| e.outer_shadow.as_ref())
        {
            let sc = rctx.color(&sh.color, None);
            let k = crate::scale_of(m);
            let dir = sh.dir.to_radians();
            let d = kurbo::Vec2::new(dir.cos(), dir.sin()) * sh.dist;
            ctx.set_transform(Affine::IDENTITY);
            ctx.push_layer(None, None, Some((sc.a as f32) / 255.0), None, Some(crate::geometry::blur(sh.blur / 3.0 * k)));
            ctx.set_transform(m * Affine::translate(d));
            ctx.set_paint(color(sc.with_alpha(255), 1.0));
            if matches!(own, Some(Fill::None)) {
                ctx.set_stroke(kurbo::Stroke::new(1.0));
                ctx.stroke_path(&p);
            } else {
                ctx.fill_path(&p);
            }
            ctx.pop_layer();
            ctx.set_transform(m);
        }
        if !s.pie.empty_points.contains(&i) && !matches!(own, Some(Fill::None)) {
            match own {
                Some(Fill::Solid { color: cc }) => {
                    ctx.set_paint(color(rctx.color(cc, None), 1.0));
                    ctx.fill_path(&p);
                }
                Some(Fill::Gradient(g)) => {
                    let pres = deckcraft_model::Presentation::default();
                    let fill = Fill::Gradient(g.clone());
                    crate::paint::fill_path(ctx, rctx, &fill, None, &p, p.bounding_box(), m, deckcraft_geom::preset::FillMode::Norm, 1.0, &pres);
                }
                Some(Fill::Pattern(pt)) => {
                    crate::pattern::fill(ctx, &pt.preset, rctx.color(&pt.fg, None), rctx.color(&pt.bg, None), 1.0, &p, m);
                }
                Some(Fill::Picture(pf)) => {
                    // xms port: a picture stretched over the slice's box and cut to the slice
                    // (xms `31143d4c`, "Chart picture fills").
                    ctx.push_clip_layer(&p);
                    crate::paint::picture(ctx, rctx.pres, pf, p.bounding_box(), m, None);
                    ctx.pop_layer();
                }
                _ => {
                    ctx.set_paint(color(pie_slice_color(rctx, c, Some(s), i), 1.0));
                    ctx.fill_path(&p);
                }
            }
        }
        if let Some((oc, ow)) = outline(i) {
            // A picture fill leaves its own transform set.
            ctx.set_transform(m);
            ctx.set_paint(color(oc, 1.0));
            ctx.set_stroke(kurbo::Stroke::new(ow));
            ctx.stroke_path(&p);
        }
        if c.series_data_labels(s) {
            let lf = &s.pie.labels;
            // `c:dLblPos`: the middle of the slice, its outer end (the default of `bestFit`, where
            // the label fits) or outside it. A ring's labels sit in the ring.
            let lr = if inner > 0.0 {
                (r + inner) / 2.0
            } else {
                match lf.position.as_deref() {
                    Some("ctr") => r * 0.5,
                    Some("inEnd" | "bestFit") => r * 0.85,
                    Some("outEnd") => r * 1.1,
                    _ => r * 0.65,
                }
            };
            let lp = Point::new(sc.x + lr * mid.cos(), sc.y + lr * mid.sin());
            let text = label_text(c, s, i, *v, percents.as_deref());
            // A label of several lines needs more height than one.
            let size = lf.size.unwrap_or(base);
            let lh = (size * 0.7 * text.lines().count().max(1) as f64).max(10.0);
            // On the slices themselves: white, unless the chart's text or the label has a colour.
            let own = lf.point_colors.iter().find(|(k, _)| *k == i).map(|(_, cc)| cc).or(lf.color.as_ref());
            let col = match own {
                Some(cc) => rctx.color(cc, None),
                None if c.text_color.is_some() => text_col,
                None => Rgba::WHITE,
            };
            label(
                ctx,
                rctx,
                m,
                &text,
                Rect::new(lp.x - 30.0, lp.y - lh, lp.x + 30.0, lp.y + lh),
                LabelStyle { size, align: Align::Center, anchor: Anchor::Middle, col, bold: lf.bold.unwrap_or(false) },
            );
        }
        a0 += sweep;
    }
}

/// The text of data label `i`: the category's name, the value and the percent, whichever the file
/// shows, joined by its separator (a new line unless it names one).
fn label_text(c: &Chart, s: &deckcraft_model::chart::Series, i: usize, v: f64, percents: Option<&[String]>) -> String {
    let f = &s.pie.labels;
    let mut parts: Vec<String> = vec![];
    if f.category
        && let Some(name) = c.categories.get(i)
    {
        parts.push(name.clone());
    }
    if f.value || (!f.percent && !f.category) {
        parts.push(c.data_label(s, v));
    }
    if f.percent
        && let Some(p) = percents.and_then(|p| p.get(i))
    {
        parts.push(p.clone());
    }
    parts.join(f.separator.as_deref().unwrap_or("\n"))
}

/// Each point's share of the series as percents that add up to 100 (PowerPoint rounds by the
/// largest remainder), with the decimals the labels' number format asks for.
fn percent_labels(c: &Chart, s: &deckcraft_model::chart::Series, vals: &[f64]) -> Vec<String> {
    let total: f64 = vals.iter().sum();
    let code = s.pie.labels.number_format.as_deref().filter(|k| k.contains('%')).unwrap_or("0%");
    let fmt = |x: f64| deckcraft_model::numfmt::format(code, x, c.lang.as_deref());
    if total <= 0.0 || !total.is_finite() {
        return vals.iter().map(|_| fmt(0.0)).collect();
    }
    let decimals = code.split('%').next().and_then(|h| h.split_once('.')).map_or(0, |(_, d)| d.chars().filter(|k| *k == '0').count().min(3));
    let unit = 10f64.powi(decimals as i32 + 2);
    let exact: Vec<f64> = vals.iter().map(|v| v / total * unit).collect();
    let mut share: Vec<f64> = exact.iter().map(|x| x.floor()).collect();
    let mut missing = (unit - share.iter().sum::<f64>()).round().max(0.0) as usize;
    // The biggest remainders take the leftover units; a tie goes to the later point.
    let mut order: Vec<usize> = (0..share.len()).collect();
    order.sort_by(|a, b| {
        let rem = |i: usize| ((exact[i] - share[i]) * 1e9).round() as i64;
        rem(*b).cmp(&rem(*a)).then(b.cmp(a))
    });
    for i in order {
        if missing == 0 {
            break;
        }
        share[i] += 1.0;
        missing -= 1;
    }
    share.iter().map(|x| fmt(x / unit)).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn percent_labels_add_up_to_one_hundred() {
        let c = super::Chart::sample(super::ChartType::Pie);
        let s = deckcraft_model::chart::Series::default();
        assert_eq!(super::percent_labels(&c, &s, &[8.2, 3.2, 1.4, 1.2]), ["58%", "23%", "10%", "9%"]);
    }

    use deckcraft_geom::Xfrm;
    use deckcraft_model::chart::{Chart, ChartType};
    use deckcraft_model::{Presentation, Shape, ShapeId, ShapeKind};

    use crate::{RenderOpts, render_slide};

    fn draw(f: impl FnOnce(&mut Chart)) -> crate::Image {
        let mut c = Chart::sample(ChartType::Doughnut);
        c.title = None;
        c.legend = None;
        c.data_labels = false;
        f(&mut c);
        let sh = Shape { id: ShapeId(9), xfrm: Some(Xfrm::new(0.0, 0.0, 400.0, 400.0)), kind: ShapeKind::Chart(Box::new(c)), ..Default::default() };
        let mut p = Presentation::default();
        std::sync::Arc::make_mut(&mut p.slides[0]).shapes = vec![sh];
        render_slide(&p, 0, &RenderOpts { scale: 1.0, ..Default::default() })
    }

    fn coloured(img: &crate::Image, (x, y): (u32, u32)) -> bool {
        let p = img.pixel(x, y);
        let (mx, mn) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
        mx - mn > 40
    }

    fn solid(r: u8, g: u8, b: u8) -> deckcraft_model::style::Fill {
        deckcraft_model::style::Fill::solid(deckcraft_model::style::ColorRef::rgb(deckcraft_color::Rgba::rgb(r, g, b)))
    }

    fn one_slice(fill: deckcraft_model::style::Fill, kind: Option<ChartType>) -> deckcraft_model::chart::Series {
        deckcraft_model::chart::Series { values: vec![Some(1.0)], fill: Some(fill), kind, ..Default::default() }
    }

    #[test]
    fn doughnut_series_are_concentric_rings_the_first_innermost() {
        let img = draw(|c| {
            c.categories = vec!["A".into()];
            c.series = vec![one_slice(solid(255, 0, 0), None), one_slice(solid(0, 0, 255), None)];
        });
        // 400 px chart: the pie is 182 px in radius, the hole 91 px, each ring 45 px wide.
        assert_eq!(img.pixel(200 + 114, 200)[..3], [255, 0, 0], "the first series is the inner ring");
        assert_eq!(img.pixel(200 + 160, 200)[..3], [0, 0, 255], "the second is the outer one");
    }

    #[test]
    fn a_pie_with_a_doughnut_draws_both_on_one_centre() {
        let img = draw(|c| {
            c.kind = ChartType::Combo;
            c.categories = vec!["A".into()];
            c.series = vec![one_slice(solid(255, 0, 0), Some(ChartType::Pie)), one_slice(solid(0, 0, 255), Some(ChartType::Doughnut))];
        });
        assert_eq!(img.pixel(200 + 20, 200 + 20)[..3], [255, 0, 0], "the pie fills the centre");
        assert_eq!(img.pixel(200 + 160, 200)[..3], [0, 0, 255], "the doughnut's ring is over its edge");
    }

    #[test]
    fn a_doughnut_is_a_ring_with_an_empty_hole() {
        let img = draw(|_| {});
        assert!(!coloured(&img, (200, 200)), "the hole shows what is behind the chart: {:?}", img.pixel(200, 200));
        assert!(coloured(&img, (200, 200 - 150)) || coloured(&img, (200 + 150, 200)), "the ring itself is drawn");
    }

    #[test]
    fn an_empty_slice_is_left_unpainted() {
        let full = draw(|_| {});
        let gap = draw(|c| c.series[0].pie.empty_points = (0..c.series[0].values.len()).collect());
        let ink = |img: &crate::Image| (0..400u32).flat_map(|x| (0..400u32).map(move |y| (x, y))).filter(|p| coloured(img, *p)).count();
        assert!(ink(&full) > 2000);
        assert_eq!(ink(&gap), 0, "every slice empty draws no fill");
    }

    #[test]
    fn exploded_slices_shrink_the_pie_to_make_room() {
        let plain = draw(|_| {});
        let pulled = draw(|c| c.series[0].pie.explosion = 50.0);
        let extent = |img: &crate::Image| {
            let xs: Vec<u32> = (0..400u32).filter(|&x| (0..400u32).any(|y| coloured(img, (x, y)))).collect();
            xs.last().unwrap() - xs.first().unwrap()
        };
        assert!(extent(&pulled) <= extent(&plain), "pulled out slices stay inside the same area");
    }
}
